//! Capture the exact inputs to one display dispatch, including the exposure
//! already measured on the GPU. Completed directories can be replayed offline.
use super::*;
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
};

pub(super) fn capture(
    host: &Host,
    frame: u64,
    scene: &Surface,
    ui: &Surface,
    group: &OpaqueSurfaces,
    compositor: &Compositor,
) {
    static OFFSETS: OnceLock<Vec<u64>> = OnceLock::new();
    static FIRST: OnceLock<u64> = OnceLock::new();
    let offsets = OFFSETS.get_or_init(|| {
        std::env::var("VICTORY_REPLAY_OFFSETS")
            .unwrap_or_default()
            .split(',')
            .filter_map(|v| v.trim().parse().ok())
            .take(12)
            .collect()
    });
    if offsets.is_empty()
        || !frame
            .checked_sub(*FIRST.get_or_init(|| frame))
            .is_some_and(|n| offsets.contains(&n))
    {
        return;
    }
    let (Some(root), Some(normal)) = (crate::capture::folder(), group.normal.as_ref()) else {
        return;
    };
    let path = root.join(format!("compositor-{frame}"));
    if let Err(e) = save(host, scene, ui, group, normal, compositor, &path) {
        tracing::warn!(%e, frame, "display input capture failed");
    }
}

fn save(
    host: &Host,
    scene: &Surface,
    ui: &Surface,
    group: &OpaqueSurfaces,
    normal: &crate::resource::HostTexture,
    compositor: &Compositor,
    path: &Path,
) -> std::io::Result<()> {
    fs::create_dir(path)?;
    let state = |t: &crate::resource::HostTexture| {
        D3D12_RESOURCE_STATES(t.state.load(Ordering::Relaxed) as i32)
    };
    let list = host.new_list().map_err(std::io::Error::other)?;
    let mut captures = Vec::new();
    let mut manifest = String::new();
    let copy = D3D12_RESOURCE_STATE_COPY_SOURCE;
    let common = D3D12_RESOURCE_STATE_COMMON;
    let mut constants = Vec::new();
    let exposure = host
        .read_back_buffer(16)
        .ok_or_else(|| std::io::Error::other("exposure readback"))?;
    // SAFETY: every input stays alive through queue completion and every state is restored.
    unsafe {
        for plane in [scene, ui] {
            let d = plane.image.texture.GetDesc();
            for v in plane.coordinates(d.Width, d.Height).into_iter().flatten() {
                constants.extend_from_slice(&v.to_le_bytes());
            }
        }
        let flags = 1 | (u32::from(use_reinhard()) << 1) | 4 | material_light();
        constants.extend_from_slice(&flags.to_le_bytes());
        constants.extend_from_slice(&sharpen_strength().to_le_bytes());
        for (name, tex, before, view) in [
            ("scene", &scene.image.texture, state(&scene.image), 10),
            ("ui", &ui.image.texture, state(&ui.image), 28),
            (
                "color",
                &group.color.texture,
                state(&group.color),
                if group.srgb && material_light() != 0 {
                    29
                } else {
                    28
                },
            ),
            ("depth", &group.depth.texture, state(&group.depth), 41),
            ("normal", &normal.texture, state(normal), 28),
            ("output", &compositor.output, common, 28),
        ] {
            let d = tex.GetDesc();
            let mut row = 0;
            host.device
                .GetCopyableFootprints(&d, 0, 1, 0, None, None, Some(&mut row), None);
            if before != copy {
                list.list.ResourceBarrier(&[transition(tex, before, copy)]);
            }
            let (buffer, fp) = crate::capture::read_back(&host.device, &list.list, tex)
                .ok_or_else(|| std::io::Error::other("texture readback"))?;
            if before != copy {
                list.list.ResourceBarrier(&[transition(tex, copy, before)]);
            }
            captures.push((
                name,
                buffer,
                fp.Footprint.RowPitch as usize,
                row as usize,
                d.Height as usize,
            ));
            manifest.push_str(&format!("{name} {} {} {view} {row}\n", d.Width, d.Height));
        }
        list.list
            .ResourceBarrier(&[transition(&compositor.exposure, common, copy)]);
        list.list
            .CopyBufferRegion(&exposure, 0, &compositor.exposure, 0, 16);
        list.list
            .ResourceBarrier(&[transition(&compositor.exposure, copy, common)]);
    }
    list.close();
    host.execute(&[&list]);
    for (name, buf, pitch, row, height) in captures {
        write_rows(&path.join(name), &buf, pitch, row, height)?;
    }
    write_rows(&path.join("exposure"), &exposure, 16, 16, 1)?;
    fs::write(path.join("layout"), constants)?;
    // Publish the manifest last; a partial capture cannot be opened as a frame.
    fs::write(path.join("planes.tsv"), manifest)
}

fn write_rows(
    path: &Path,
    buffer: &ID3D12Resource,
    pitch: usize,
    row: usize,
    height: usize,
) -> std::io::Result<()> {
    let mut output = BufWriter::new(fs::File::create(path)?);
    let mut result = Err(std::io::Error::other("unmapped display capture"));
    crate::capture::mapped(buffer, (height - 1) * pitch + row, |data| {
        result = data
            .chunks(pitch)
            .take(height)
            .try_for_each(|line| output.write_all(&line[..row]));
    });
    result?;
    output.flush()
}
