//! Software mesh-shader emulation for SM 6.5 GPUs without native mesh-shader
//! hardware (such as AMD Radeon RX 580 / Polaris).
//!
//! Lowers a console `HwStage::Ms` container into a pair of standard SM 6.5
//! shaders:
//! 1. A Compute Shader (`cs_6_5`) with the mesh shader's exact `[numthreads]`
//!    and resource bindings, writing per-vertex attributes, per-primitive
//!    attributes and non-culled triangle indices into internal root UAV buffers
//!    (`SLOT_MESH_CTRL`, `SLOT_MESH_VTX`, `SLOT_MESH_IDX`).
//! 2. A Passthrough Vertex Shader (`vs_6_5`) that decodes `SV_VertexID` (fed by
//!    an `R32_UINT` index buffer via `ExecuteIndirect`), reads the exported
//!    scalars from `SLOT_MESH_VTX`, and feeds the original Pixel Shader
//!    register-for-register.

use super::bitcode::{Attr, Bin, Cast, Term};
use super::container::SigElement;
use super::shader::{SLOT_MESH_VTX, Shader};
use super::{HostShader, StaticSampler, lower};
use crate::dxbc::{Container, FourCC};
use crate::native::{HwStage, StageIo};
use crate::{ShaderError, io, resource, structure};

/// Emulated mesh-shader pair: the compute pre-pass and passthrough vertex stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmulatedMesh {
    pub compute: HostShader,
    pub vertex: HostShader,
}

/// Lowers `container` (a console mesh-shader DXIL container) into an
/// [`EmulatedMesh`] compute + passthrough-vertex pair linked against `ps_dxil`
/// (the translated host pixel shader container, when the pipeline has one).
pub fn emulate_mesh(container: &[u8], ps_dxil: Option<&[u8]>) -> Result<EmulatedMesh, ShaderError> {
    let c = Container::parse(container)?;
    let dxil = c
        .part(FourCC::DXIL)
        .ok_or(ShaderError::Malformed("no DXIL part"))?;
    let native = crate::native_programs(dxil.data)?
        .into_iter()
        .find(|p| p.stage == HwStage::Ms)
        .ok_or(ShaderError::Unsupported {
            offset: 0,
            what: "a container without a mesh program",
        })?;
    let StageIo::Ms(ms) = &native.io else {
        return Err(ShaderError::Unsupported {
            offset: 0,
            what: "a mesh program without mesh stage metadata",
        });
    };
    let p = crate::spill::build(&native)?;
    let st = structure::structure(&p);
    let res = resource::track(&p, &native.layout, native.stage, st.as_ref().ok())?;
    let io_raised = io::raise(&p, &native)?;
    let st = st?;

    let sig = |fourcc| -> Result<Vec<SigElement>, ShaderError> {
        match c.part(fourcc) {
            Some(part) => super::signature(part.data),
            None => Ok(Vec::new()),
        }
    };
    let mut outputs = sig(FourCC::OSG1)?;
    for e in &mut outputs {
        e.interp = match (e.kind, e.comp) {
            (3, _) => 4,
            (0 | 6 | 7, 9) => 2,
            (0, _) => 1,
            _ => 0,
        };
    }
    let mut prims = sig(FourCC::PSG1)?;
    prims.retain(|e| !matches!(e.kind, 10 | 30));
    for e in &mut prims {
        e.interp = 1;
    }
    let psv = c.part(FourCC::PSV0).map(|part| part.data);
    let threads = psv
        .filter(|d| crate::dxbc::u32_at(d, 0).is_ok_and(|n| n >= 48))
        .and_then(|d| crate::dxbc::u32_at(d, 4 + 36).ok());
    let mesh_stride = threads.map_or(ms.threads, |t| {
        t.max(ms.max_vertices).max(ms.max_primitives)
    });

    lower::take_needs();
    let l = lower::lower_for(&lower::Parts {
        native: &native,
        p: &p,
        st: &st,
        io: &io_raised,
        res: &res,
        inputs: Vec::new(),
        outputs,
        prims,
        mesh_stride,
    }, true)?;

    let compute = HostShader {
        stage: HwStage::Cs,
        dxil: l.dxil,
        user_data: l.user_data,
        static_samplers: l
            .samplers
            .iter()
            .enumerate()
            .map(|(n, &w)| {
                let mut s = StaticSampler::from_words(w);
                if l.cmp_samplers >> n & 1 != 0 {
                    s.filter |= 0x80;
                }
                s
            })
            .collect(),
        samplers: l.samplers,
        root_cbvs: l.root_cbvs,
        root_srvs: l.root_srvs,
        root_uavs: l.root_uavs,
        heap_tables: l.heap_tables,
        root_indexed_views: res.root_indexed_views.clone(),
    };

    let ps_inputs = match ps_dxil {
        Some(bytes) => {
            let ps_c = Container::parse(bytes)?;
            match ps_c.part(FourCC::ISG1) {
                Some(part) => Some(super::signature(part.data)?),
                None => Some(Vec::new()),
            }
        }
        None => None,
    };

    let written_verts = ms.max_vertices.min(ms.threads).min(256);
    let vertex = build_passthrough_vs(&l.used_outputs, &l.used_prims, ps_inputs.as_deref(), written_verts)?;

    Ok(EmulatedMesh { compute, vertex })
}

#[derive(Clone, Copy)]
struct ScalarSource {
    is_prim: bool,
    scalar_off: u32,
}

fn vs_interp(kind: u8, comp: u8) -> u8 {
    match (kind, comp) {
        (3, _) => 4,
        (0 | 6 | 7, 9) => 2,
        (0, _) => 1,
        _ => 0,
    }
}

fn build_passthrough_vs(
    ms_outputs: &[SigElement],
    ms_prims: &[SigElement],
    ps_inputs: Option<&[SigElement]>,
    written_verts: u32,
) -> Result<HostShader, ShaderError> {
    let mut vtx_offsets = Vec::with_capacity(ms_outputs.len());
    let mut vtx_stride = 0u32;
    for o in ms_outputs {
        vtx_offsets.push(vtx_stride);
        vtx_stride += u32::from(o.cols);
    }
    let mut prim_offsets = Vec::with_capacity(ms_prims.len());
    let mut prim_stride = 0u32;
    for p in ms_prims {
        prim_offsets.push(prim_stride);
        prim_stride += u32::from(p.cols);
    }
    let has_prims = prim_stride > 0;

    let find_scalar = |kind: u8, name: &str, index: u32, col: u8| -> Option<ScalarSource> {
        for (id, o) in ms_outputs.iter().enumerate() {
            let matches_sem = if kind == 0 {
                o.kind == 0 && o.index == index && o.name.eq_ignore_ascii_case(name)
            } else {
                o.kind == kind && o.index == index
            };
            if matches_sem && col >= o.col && col < o.col + o.cols {
                let rel = col - o.col;
                if o.usage & (1 << rel) != 0 || o.kind == 3 {
                    return Some(ScalarSource {
                        is_prim: false,
                        scalar_off: vtx_offsets[id] + u32::from(rel),
                    });
                }
                return None;
            }
        }
        for (id, p) in ms_prims.iter().enumerate() {
            let matches_sem = if kind == 0 {
                p.kind == 0 && p.index == index && p.name.eq_ignore_ascii_case(name)
            } else {
                p.kind == kind && p.index == index
            };
            if matches_sem && col >= p.col && col < p.col + p.cols {
                let rel = col - p.col;
                if p.usage & (1 << rel) != 0 {
                    return Some(ScalarSource {
                        is_prim: true,
                        scalar_off: prim_offsets[id] + u32::from(rel),
                    });
                }
                return None;
            }
        }
        None
    };

    let mut vs_outputs: Vec<SigElement> = Vec::new();
    let mut sources: Vec<Vec<Option<ScalarSource>>> = Vec::new();

    match ps_inputs {
        Some(ps_ins) => {
            // Match every stage-linked PS input element in order and register.
            for pi in ps_ins {
                // PS-generated system values and triangle-GS inputs are produced
                // downstream of VS, not exported by the mesh compute pre-pass.
                if matches!(pi.kind, 10 | 13 | 14 | 15 | 28)
                    || super::triangle::generated(pi)
                    || pi.row.is_none()
                {
                    continue;
                }
                let mut elem_srcs = Vec::with_capacity(usize::from(pi.cols));
                for c in 0..pi.cols {
                    elem_srcs.push(find_scalar(pi.kind, &pi.name, pi.index, pi.col + c));
                }
                vs_outputs.push(SigElement {
                    name: pi.name.clone(),
                    index: pi.index,
                    kind: pi.kind,
                    comp: pi.comp,
                    interp: vs_interp(pi.kind, pi.comp),
                    row: pi.row,
                    col: pi.col,
                    cols: pi.cols,
                    usage: (1u8 << pi.cols) - 1,
                    half: false,
                });
                sources.push(elem_srcs);
            }
            let used_row = |r: u32, outs: &[SigElement]| {
                outs.iter()
                    .chain(ps_ins.iter())
                    .any(|e| e.row == Some(r))
            };
            let mut next_row = 0u32;
            // Ensure rasterizer system-value outputs (`SV_Position`, clip/cull,
            // render-target/viewport array index) are always exported on rows
            // disjoint from both VS user outputs and PS triangle inputs.
            for (is_prim, list, offs) in [
                (false, ms_outputs, &vtx_offsets),
                (true, ms_prims, &prim_offsets),
            ] {
                for (id, o) in list.iter().enumerate() {
                    if !matches!(o.kind, 3..=7) {
                        continue;
                    }
                    let already = vs_outputs
                        .iter()
                        .any(|v| v.kind == o.kind && v.index == o.index);
                    if already {
                        continue;
                    }
                    while next_row < 32 && used_row(next_row, &vs_outputs) {
                        next_row += 1;
                    }
                    let row = next_row;
                    next_row += 1;
                    let mut elem_srcs = Vec::with_capacity(usize::from(o.cols));
                    for c in 0..o.cols {
                        let written = o.usage & (1 << c) != 0 || o.kind == 3;
                        elem_srcs.push(written.then_some(ScalarSource {
                            is_prim,
                            scalar_off: offs[id] + u32::from(c),
                        }));
                    }
                    vs_outputs.push(SigElement {
                        name: o.name.clone(),
                        index: o.index,
                        kind: o.kind,
                        comp: o.comp,
                        interp: vs_interp(o.kind, o.comp),
                        row: Some(row),
                        col: 0,
                        cols: o.cols,
                        usage: (1u8 << o.cols) - 1,
                        half: false,
                    });
                    sources.push(elem_srcs);
                }
            }
        }
        None => {
            // Depth-only / PS-less pipeline (or standalone test): export all MS
            // vertex outputs, followed by MS primitive outputs in non-clashing rows.
            for (id, o) in ms_outputs.iter().enumerate() {
                if o.row.is_none() {
                    continue;
                }
                let mut elem_srcs = Vec::with_capacity(usize::from(o.cols));
                for c in 0..o.cols {
                    let written = o.usage & (1 << c) != 0 || o.kind == 3;
                    elem_srcs.push(written.then_some(ScalarSource {
                        is_prim: false,
                        scalar_off: vtx_offsets[id] + u32::from(c),
                    }));
                }
                vs_outputs.push(SigElement {
                    interp: vs_interp(o.kind, o.comp),
                    usage: (1u8 << o.cols) - 1,
                    half: false,
                    ..o.clone()
                });
                sources.push(elem_srcs);
            }
            let row_shift = vs_outputs
                .iter()
                .filter_map(|e| e.row)
                .map(|r| r + 1)
                .max()
                .unwrap_or(0);
            for (id, p) in ms_prims.iter().enumerate() {
                let Some(r) = p.row else { continue };
                let mut elem_srcs = Vec::with_capacity(usize::from(p.cols));
                for c in 0..p.cols {
                    let written = p.usage & (1 << c) != 0;
                    elem_srcs.push(written.then_some(ScalarSource {
                        is_prim: true,
                        scalar_off: prim_offsets[id] + u32::from(c),
                    }));
                }
                vs_outputs.push(SigElement {
                    row: Some(row_shift + r),
                    interp: vs_interp(p.kind, p.comp),
                    usage: (1u8 << p.cols) - 1,
                    half: false,
                    ..p.clone()
                });
                sources.push(elem_srcs);
            }
        }
    }

    if !vs_outputs.iter().any(|e| e.kind == 3) {
        return Err(ShaderError::Unsupported {
            offset: 0,
            what: "a mesh shader without SV_Position",
        });
    }
    let mut paired: Vec<(SigElement, Vec<Option<ScalarSource>>)> =
        vs_outputs.into_iter().zip(sources).collect();
    paired.sort_by_key(|(o, _)| (o.row.unwrap_or(u32::MAX), o.col));
    let (vs_outputs, sources): (Vec<_>, Vec<_>) = paired.into_iter().unzip();

    let mut vs = Shader::new(false);
    vs.inputs = vec![SigElement {
        name: "SV_VertexID".into(),
        index: 0,
        kind: 1,
        comp: 5,
        interp: 0,
        row: Some(0),
        col: 0,
        cols: 1,
        usage: 1,
        half: false,
    }];
    vs.outputs = vs_outputs;

    let b = vs.entry;
    let vtx_h = vs.root_srv_handle(SLOT_MESH_VTX);
    let iu = vs.m.undef(vs.t.i32);
    let load_args = [vs.m.i32(0), vs.m.i32(0), vs.m.i8(0), iu];
    let vid = vs.op(b, "loadInput.i32", Attr::ReadNone, vs.t.i32, 4, &load_args);

    let (vtx_base, prim_base) = if has_prims {
        let mff = vs.m.i32(0xFF);
        let k8 = vs.m.i32(8);
        let k16 = vs.m.i32(16);
        let k7 = vs.m.i32(7);
        let v_idx = vs.m.bin(b, Bin::And, vid, mff);
        let p_tmp = vs.m.bin(b, Bin::LShr, vid, k8);
        let p_idx = vs.m.bin(b, Bin::And, p_tmp, mff);
        let unit = vs.m.bin(b, Bin::LShr, vid, k16);
        let group_base = vs.m.bin(b, Bin::Shl, unit, k7);
        let v_stride_c = vs.m.i32(vtx_stride);
        let v_rel = vs.m.bin(b, Bin::Mul, v_idx, v_stride_c);
        let vtx_base = vs.m.bin(b, Bin::Add, group_base, v_rel);

        let p_region_c = vs.m.i32(written_verts * vtx_stride);
        let p_region = vs.m.bin(b, Bin::Add, group_base, p_region_c);
        let p_stride_c = vs.m.i32(prim_stride);
        let p_rel = vs.m.bin(b, Bin::Mul, p_idx, p_stride_c);
        let prim_base = vs.m.bin(b, Bin::Add, p_region, p_rel);
        (vtx_base, Some(prim_base))
    } else {
        (vid, None)
    };

    let mask1 = vs.m.i8(1);
    let align4 = vs.m.i32(4);
    let two = vs.m.i32(2);
    let zero_f = vs.m.f32(0);
    let zero_i = vs.m.i32(0);

    for (out_id, elem_srcs) in sources.iter().enumerate() {
        let float = vs.outputs[out_id].comp == 9;
        for (col, src) in elem_srcs.iter().enumerate() {
            let val = match src {
                Some(s) => {
                    let base = if s.is_prim {
                        prim_base.expect("has_prims")
                    } else {
                        vtx_base
                    };
                    let off_c = vs.m.i32(s.scalar_off);
                    let dword_idx = vs.m.bin(b, Bin::Add, base, off_c);
                    let byte_off = vs.m.bin(b, Bin::Shl, dword_idx, two);
                    let r = vs.op(
                        b,
                        "rawBufferLoad.f32",
                        Attr::ReadOnly,
                        vs.t.res_ret,
                        139,
                        &[vtx_h, byte_off, iu, mask1, align4],
                    );
                    let f = vs.m.extract(b, r, 0);
                    if float {
                        f
                    } else {
                        vs.m.cast(b, Cast::Bitcast, f, vs.t.i32)
                    }
                }
                None => {
                    if float {
                        zero_f
                    } else {
                        zero_i
                    }
                }
            };
            let args = [vs.m.i32(out_id as u32), vs.m.i32(0), vs.m.i8(col as u8), val];
            let op_name = if float {
                "storeOutput.f32"
            } else {
                "storeOutput.i32"
            };
            vs.op(b, op_name, Attr::NoUnwind, vs.t.void, 5, &args);
        }
    }
    vs.m.terminate(b, Term::Ret);
    let dxil = vs.finish();

    Ok(HostShader {
        stage: HwStage::Vs,
        dxil,
        user_data: Vec::new(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        root_srvs: vec![SLOT_MESH_VTX],
        root_uavs: Vec::new(),
        heap_tables: Vec::new(),
        root_indexed_views: Vec::new(),
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn elem(name: &str, index: u32, kind: u8, comp: u8, row: u32, cols: u8) -> SigElement {
        SigElement {
            name: name.into(),
            index,
            kind,
            comp,
            interp: 0,
            row: Some(row),
            col: 0,
            cols,
            usage: (1u8 << cols) - 1,
            half: false,
        }
    }

    #[test]
    fn passthrough_vs_links_vertex_and_primitive_outputs_under_sm65() {
        super::super::shader::with_test_shader_model(0x65, || {
            let ms_outputs = vec![
                elem("SV_Position", 0, 3, 9, 0, 4),
                elem("TEXCOORD", 0, 0, 9, 1, 2),
            ];
            // Note row 0 in PSG1 intentionally collides with row 0 in OSG1, as DXC emits!
            let ms_prims = vec![elem("BLENDINDICES", 0, 0, 5, 0, 1)];

            // PS omits SV_Position and places TEXCOORD0 at row 0, BLENDINDICES0 at row 1.
            let mut ps = Shader::new(true);
            ps.inputs = vec![
                SigElement {
                    interp: 2,
                    ..elem("TEXCOORD", 0, 0, 9, 0, 2)
                },
                SigElement {
                    interp: 1,
                    ..elem("BLENDINDICES", 0, 0, 5, 1, 1)
                },
            ];
            ps.outputs = vec![elem("SV_Target", 0, 16, 9, 0, 4)];
            let b = ps.entry;
            for col in 0..4 {
                let z = ps.m.f32(1.0f32.to_bits());
                let args = [ps.m.i32(0), ps.m.i32(0), ps.m.i8(col), z];
                ps.op(b, "storeOutput.f32", Attr::NoUnwind, ps.t.void, 5, &args);
            }
            ps.m.terminate(b, Term::Ret);
            let ps_dxil = ps.finish();

            let ps_c = Container::parse(&ps_dxil).unwrap();
            let ps_ins = super::super::signature(ps_c.part(FourCC::ISG1).unwrap().data).unwrap();
            let vs = build_passthrough_vs(&ms_outputs, &ms_prims, Some(&ps_ins), 64).unwrap();
            assert_eq!(vs.root_srvs, vec![SLOT_MESH_VTX]);

            if let Ok(mut v) = super::super::validator::Validator::load(
                super::super::validator::Validator::default_path().as_deref(),
            ) {
                v.validate(&mut ps_dxil.clone()).expect("valid ps_6_5");
                v.validate(&mut vs.dxil.clone()).expect("valid vs_6_5");
            }
        });
    }

    #[test]
    fn passthrough_vs_with_triangle_inputs_builds_valid_gs() {
        super::super::shader::with_test_shader_model(0x65, || {
            let ms_outputs = vec![
                elem("SV_Position", 0, 3, 9, 0, 4),
                elem("TEXCOORD", 0, 0, 9, 1, 4),
                elem("TEXCOORD", 1, 0, 9, 2, 4),
            ];
            let ms_prims = vec![elem("BLENDINDICES", 0, 0, 5, 0, 1)];

            let mut ps = Shader::new(true);
            ps.inputs = vec![
                SigElement {
                    interp: 1,
                    ..elem("TEXCOORD", 0, 0, 9, 0, 4)
                },
                SigElement {
                    interp: 1,
                    ..elem("BLENDINDICES", 0, 0, 5, 1, 1)
                },
            ];
            let w_id = super::super::triangle::weights(&mut ps.inputs, 2).unwrap();
            let c_id = super::super::triangle::corner(&mut ps.inputs, 0, 0, 1).unwrap();
            assert!(w_id >= 2 && c_id > w_id);
            ps.outputs = vec![elem("SV_Target", 0, 16, 9, 0, 4)];
            let b = ps.entry;
            let iu = ps.m.undef(ps.t.i32);
            let t_f32 = ps.t.f32;
            let t_void = ps.t.void;
            let w_args = [ps.m.i32(w_id as u32), ps.m.i32(0), ps.m.i8(0), iu];
            let w0 = ps.op(b, "loadInput.f32", Attr::ReadNone, t_f32, 4, &w_args);
            let c_args = [ps.m.i32(c_id as u32), ps.m.i32(0), ps.m.i8(0), iu];
            let c0 = ps.op(b, "loadInput.f32", Attr::ReadNone, t_f32, 4, &c_args);
            for (col, val) in [w0, c0, w0, c0].into_iter().enumerate() {
                let args = [ps.m.i32(0), ps.m.i32(0), ps.m.i8(col as u8), val];
                ps.op(b, "storeOutput.f32", Attr::NoUnwind, t_void, 5, &args);
            }
            ps.m.terminate(b, Term::Ret);
            let ps_dxil = ps.finish();

            let ps_c = Container::parse(&ps_dxil).unwrap();
            let ps_ins = super::super::signature(ps_c.part(FourCC::ISG1).unwrap().data).unwrap();
            let vs = build_passthrough_vs(&ms_outputs, &ms_prims, Some(&ps_ins), 64).unwrap();
            let gs_dxil = super::super::triangle::triangle_inputs_gs(&vs.dxil, &ps_dxil)
                .expect("triangle_inputs_gs succeeds on emulated mesh VS+PS")
                .expect("PS requests triangle inputs");

            if let Ok(mut v) = super::super::validator::Validator::load(
                super::super::validator::Validator::default_path().as_deref(),
            ) {
                v.validate(&mut ps_dxil.clone()).expect("valid ps_6_5");
                v.validate(&mut vs.dxil.clone()).expect("valid vs_6_5");
                v.validate(&mut gs_dxil.clone()).expect("valid gs_6_5");
            }
        });
    }
}
