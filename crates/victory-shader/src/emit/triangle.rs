//! Triangle inputs for a rasterizer without native barycentrics (the RX 580:
//! `BarycentricsSupported = FALSE`, at SM 6.5 and at SM 6.6 alike). A
//! geometry stage between the vertex and the pixel shader supplies the
//! weights as ordinary interpolants (1,0,0 / 0,1,0 / 0,0,1 at the three
//! corners) and flat copies of only the corner values a pixel shader reads,
//! so the console's computed barycentrics come out exact, where they were
//! approximated before (`Lower::approximate_barycentrics`).
//!
//! The pixel shader asks for those as inputs named [`WEIGHTS`] and
//! [`CORNER`]; [`triangle_inputs_gs`] builds the geometry stage from the
//! vertex shader's outputs and those inputs when a pipeline is made.
//!
//! After ITzNomadic/VIctory and DanShag/deVIant (`emit/triangle.rs`,
//! GPL-3.0-or-later).

use super::bitcode::{Attr, Term, V};
use super::container::SigElement;
use super::shader::{Geometry, Shader};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};

const WEIGHTS: &str = "VICTORYWEIGHTS";
const CORNER: &str = "VICTORYCORNER";
const REGISTERS: u32 = 32;

/// Why a pixel shader's triangle inputs were refused: they do not fit its
/// input registers (`super::emit` then translates it without them).
pub(super) const NO_ROOM: &str = "triangle inputs exceed the pixel shader's signature";

thread_local! {
    static ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Set while a program is translated once more without triangle inputs.
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `emit` with triangle inputs turned off on this thread (the
/// approximated barycentrics of a host without them): for a pixel shader
/// whose triangle inputs do not fit ([`NO_ROOM`]).
pub(super) fn without_triangle_inputs<R>(emit: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            OFF.set(self.0);
        }
    }
    let _restore = Restore(OFF.replace(true));
    emit()
}

/// Emit a pixel shader with additional ordinary triangle inputs instead of
/// using the rasterizer's optional barycentric operations.
pub fn with_triangle_inputs<R>(emit: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ENABLED.set(self.0);
        }
    }
    let _restore = Restore(ENABLED.replace(true));
    emit()
}

/// Whether a pixel shader being translated takes its barycentrics as
/// triangle inputs: inside [`with_triangle_inputs`], or on a host without
/// barycentrics unless `VICTORY_TRIANGLE_INPUTS=0` (which keeps the old
/// approximation).
pub(super) fn enabled() -> bool {
    static AUTO: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if OFF.get() {
        return false;
    }
    ENABLED.get()
        || (!super::host_barycentrics()
            && *AUTO.get_or_init(|| std::env::var_os("VICTORY_TRIANGLE_INPUTS").is_none_or(|v| v != "0")))
}

/// Whether a pixel shader's input signature asks for triangle inputs (and so
/// for the geometry stage of [`triangle_inputs_gs`]).
pub fn needs_triangle_inputs(ps_dxil: &[u8]) -> bool {
    sig(ps_dxil, FourCC::ISG1).is_ok_and(|ps| ps.iter().any(generated))
}

fn extra_input(
    inputs: &mut Vec<SigElement>,
    name: &str,
    index: u32,
    interp: u8,
    comp: u8,
    cols: u8,
) -> Result<usize, &'static str> {
    if let Some(id) = inputs
        .iter()
        .position(|e| e.name == name && e.index == index)
    {
        return Ok(id);
    }
    let first = inputs
        .iter()
        .filter(|e| e.name != WEIGHTS && e.name != CORNER)
        .filter_map(|e| e.row)
        .max()
        .map_or(0, |row| row + 1);
    let (row, col) = (first..REGISTERS)
        .find_map(|row| {
            let mut used = 0u8;
            for e in inputs.iter().filter(|e| e.row == Some(row)) {
                if e.interp != interp {
                    return None;
                }
                used |= ((1 << e.cols) - 1) << e.col;
            }
            (0..=4 - cols)
                .find(|&col| used & (((1 << cols) - 1) << col) == 0)
                .map(|col| (row, col))
        })
        .ok_or(NO_ROOM)?;
    let id = inputs.len();
    inputs.push(SigElement {
        name: name.into(),
        index,
        kind: 0,
        comp,
        interp,
        row: Some(row),
        col,
        cols,
        usage: 0,
        half: false,
    });
    Ok(id)
}

/// The input holding the weights of vertices 1 and 2 (the console's i and
/// j) interpolated in `mode`.
pub(super) fn weights(inputs: &mut Vec<SigElement>, mode: u8) -> Result<usize, &'static str> {
    extra_input(inputs, WEIGHTS, u32::from(mode), mode, 9, 2)
}

/// The input holding channel `col` of input `id` at triangle vertex
/// `vertex` (1 or 2; vertex 0 is the provoking vertex, a flat read).
pub(super) fn corner(
    inputs: &mut Vec<SigElement>,
    id: usize,
    col: u8,
    vertex: u8,
) -> Result<usize, &'static str> {
    let e = &inputs[id];
    let row = e
        .row
        .ok_or("a corner value without a pixel input register")?;
    if e.kind != 0 || !matches!(e.comp, 4 | 5 | 9) {
        return Err("a corner value of a system input or unsupported type");
    }
    let channel = row * 4 + u32::from(e.col + col);
    let index = channel * 2 + u32::from(vertex - 1);
    extra_input(inputs, CORNER, index, 1, e.comp, 1)
}

fn sig(dxil: &[u8], part: FourCC) -> Result<Vec<SigElement>, ShaderError> {
    let c = Container::parse(dxil)?;
    c.part(part)
        .map_or_else(|| Ok(Vec::new()), |p| super::signature(p.data))
}

/// The geometry stage for a VS and a PS emitted with triangle inputs; `None`
/// for an ordinary PS, which needs no additional stage.
pub fn triangle_inputs_gs(vs: &[u8], ps: &[u8]) -> Result<Option<Vec<u8>>, ShaderError> {
    let ps = sig(ps, FourCC::ISG1)?;
    if !ps.iter().any(generated) {
        return Ok(None);
    }
    let mut inputs = sig(vs, FourCC::OSG1)?;
    if let Some(psv) = Container::parse(vs)?.part(FourCC::PSV0) {
        super::vertex_output_interpolation(psv.data, &mut inputs)?;
    }
    build(inputs, &ps).map(Some)
}

/// Whether `e` is one of the inputs this module adds to a pixel shader.
pub(super) fn generated(e: &SigElement) -> bool {
    e.name == WEIGHTS || e.name == CORNER
}

#[derive(Clone, Copy)]
enum Source {
    Vertex(usize),
    Weights,
    Corner { input: usize, col: u8, vertex: u32 },
    Primitive,
}

fn build(mut inputs: Vec<SigElement>, ps: &[SigElement]) -> Result<Vec<u8>, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    if inputs.iter().any(|e| e.row.is_none())
        || !inputs
            .iter()
            .any(|e| e.kind == 3 && e.comp == 9 && e.cols == 4)
    {
        return Err(unsupported(
            "triangle inputs without a packed vertex signature and position",
        ));
    }
    for e in &mut inputs {
        e.usage = (1 << e.cols) - 1;
    }
    let mut outputs = Vec::with_capacity(inputs.len() + 4);
    let mut sources = Vec::with_capacity(inputs.len() + 4);
    let mut relocatable_sys = Vec::new();
    for (idx, v) in inputs.iter().enumerate() {
        if v.kind == 0 {
            if generated(v) {
                continue;
            }
            let read_by_ps = ps.iter().any(|p| {
                p.kind == 0
                    && !generated(p)
                    && p.name.eq_ignore_ascii_case(&v.name)
                    && p.index == v.index
            });
            if !read_by_ps {
                continue;
            }
            outputs.push(v.clone());
            sources.push(Source::Vertex(idx));
        } else {
            let in_ps = ps
                .iter()
                .find(|p| p.kind == v.kind && p.index == v.index && p.row.is_some());
            let mut out = v.clone();
            if let Some(p) = in_ps {
                out.row = p.row;
                out.col = p.col;
            } else {
                relocatable_sys.push((outputs.len(), v.row));
                out.row = None;
            }
            outputs.push(out);
            sources.push(Source::Vertex(idx));
        }
    }
    for e in ps {
        let (source, interp) = match e.name.as_str() {
            WEIGHTS if (2..=7).contains(&e.index) && e.comp == 9 && e.cols == 2 => {
                (Source::Weights, e.index as u8)
            }
            CORNER if e.cols == 1 => {
                let (row, col) = (e.index / 8, (e.index / 2 % 4) as u8);
                let base = ps
                    .iter()
                    .find(|p| {
                        p.kind == 0
                            && p.name != WEIGHTS
                            && p.name != CORNER
                            && p.row == Some(row)
                            && (p.col..p.col + p.cols).contains(&col)
                    })
                    .ok_or_else(|| unsupported("a triangle corner with no source pixel input"))?;
                let col = col - base.col;
                let input = inputs
                    .iter()
                    .position(|v| {
                        v.name.eq_ignore_ascii_case(&base.name)
                            && v.index == base.index
                            && v.kind == 0
                            && v.comp == e.comp
                            && col < v.cols
                    })
                    .ok_or_else(|| {
                        unsupported("a triangle corner with no matching vertex output")
                    })?;
                (
                    Source::Corner {
                        input,
                        col,
                        vertex: e.index % 2 + 1,
                    },
                    1,
                )
            }
            WEIGHTS | CORNER => return Err(unsupported("an invalid triangle input")),
            _ if e.kind == 10 => (Source::Primitive, 1),
            _ => continue,
        };
        if e.row.is_none()
            || outputs.iter().any(|o| {
                o.row == e.row
                    && (o.interp != interp || (o.col < e.col + e.cols && e.col < o.col + o.cols))
            })
        {
            return Err(unsupported(
                "a triangle input overlaps a geometry output register",
            ));
        }
        outputs.push(SigElement {
            interp,
            usage: (1 << e.cols) - 1,
            ..e.clone()
        });
        sources.push(source);
    }
    for (out_idx, preferred_row) in relocatable_sys {
        let row_free = |r: u32, outs: &[SigElement]| outs.iter().all(|o| o.row != Some(r));
        let chosen = preferred_row
            .filter(|&r| r < REGISTERS && row_free(r, &outputs))
            .or_else(|| (0..REGISTERS).find(|&r| row_free(r, &outputs)))
            .ok_or_else(|| unsupported("a triangle input overlaps a geometry output register"))?;
        outputs[out_idx].row = Some(chosen);
    }
    let mut paired: Vec<(SigElement, Source)> = outputs.into_iter().zip(sources).collect();
    paired.sort_by_key(|(o, _)| (o.row.unwrap_or(u32::MAX), o.col));
    let (outputs, sources): (Vec<_>, Vec<_>) = paired.into_iter().unzip();
    let mut s = Shader::new(false);
    s.geometry = Some(Geometry { max_vertices: 3 });
    s.inputs = inputs;
    s.outputs = outputs;
    let b = s.entry;
    let mut corners: Vec<Option<V>> = vec![None; sources.len()];
    for (id, source) in sources.iter().enumerate() {
        corners[id] = match *source {
            Source::Corner { input, col, vertex } => {
                Some(super::rect::load(&mut s, input, col, vertex))
            }
            Source::Primitive => {
                Some(s.op(b, "primitiveID.i32", Attr::ReadNone, s.t.i32, 108, &[]))
            }
            _ => None,
        };
    }
    let stream = s.m.i8(0);
    for vertex in 0..3 {
        for (id, source) in sources.iter().enumerate() {
            let op = if s.outputs[id].comp == 9 {
                "storeOutput.f32"
            } else {
                "storeOutput.i32"
            };
            for col in 0..s.outputs[id].cols {
                let value = match *source {
                    Source::Vertex(input) => super::rect::load(&mut s, input, col, vertex),
                    Source::Weights => s.m.f32(if vertex == u32::from(col) + 1 {
                        1.0f32.to_bits()
                    } else {
                        0
                    }),
                    _ => corners[id].unwrap(),
                };
                let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), value];
                s.op(b, op, Attr::NoUnwind, s.t.void, 5, &args);
            }
        }
        s.op(b, "emitStream", Attr::NoUnwind, s.t.void, 97, &[stream]);
    }
    s.m.terminate(b, Term::Ret);
    Ok(s.finish())
}
