//! The compute and vertex programs of a software mesh pipeline must come from
//! the same translation. Keep both in one atomic entry, separate from native DXIL.

use super::{CACHE, build, decode, encode};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use victory_pipeline::{CacheKey, Converter};
use victory_shader::HwStage;
use victory_shader::emit::EmulatedMesh;

struct Pair<'a> {
    mesh: &'a [u8],
    pixel: Option<&'a [u8]>,
    made: OnceLock<Result<EmulatedMesh, String>>,
}

impl Pair<'_> {
    fn emit(&self) -> Result<EmulatedMesh, String> {
        victory_shader::emit::emulate_mesh(self.mesh, self.pixel).map_err(|e| e.to_string())
    }
}

impl Converter for Pair<'_> {
    fn id(&self) -> &'static str {
        "shader.mesh.compute-vertex"
    }

    // Bump when the emulated scratch layout, linkage, or lowering changes.
    fn version(&self) -> u32 {
        2
    }

    fn convert(&self, _: &[u8]) -> anyhow::Result<Vec<u8>> {
        let pair = self
            .made
            .get_or_init(|| self.emit())
            .as_ref()
            .map_err(|e| anyhow::Error::msg(e.clone()))?;
        Ok(pack(pair))
    }
}

fn pack(pair: &EmulatedMesh) -> Vec<u8> {
    let compute = encode(&pair.compute);
    let mut bytes = Vec::from((compute.len() as u64).to_le_bytes());
    bytes.extend(compute);
    bytes.extend(encode(&pair.vertex));
    let digest = blake3::hash(&bytes);
    bytes.extend_from_slice(digest.as_bytes());
    bytes
}

fn unpack(bytes: &[u8]) -> Option<EmulatedMesh> {
    let (payload, digest) = bytes.split_at_checked(bytes.len().checked_sub(32)?)?;
    if blake3::hash(payload).as_bytes() != digest {
        return None;
    }
    let (length, stages) = payload.split_at_checked(8)?;
    let compute_len = usize::try_from(u64::from_le_bytes(length.try_into().ok()?)).ok()?;
    let (cs, vs) = stages.split_at_checked(compute_len)?;
    let pair = EmulatedMesh {
        compute: decode(cs)?,
        vertex: decode(vs)?,
    };
    (pair.compute.stage == HwStage::Cs && pair.vertex.stage == HwStage::Vs).then_some(pair)
}

fn input(build: &[u8; 32], mesh: &[u8], pixel: Option<&[u8]>) -> Vec<u8> {
    let mut key = Vec::with_capacity(96);
    key.extend_from_slice(build);
    key.extend_from_slice(blake3::hash(mesh).as_bytes());
    if let Some(pixel) = pixel {
        key.extend_from_slice(blake3::hash(pixel).as_bytes());
    }
    key
}

pub(crate) fn programs(mesh: &[u8], pixel: Option<&[u8]>) -> Result<EmulatedMesh, String> {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    static HITS: AtomicU64 = AtomicU64::new(0);
    static STORES: AtomicU64 = AtomicU64::new(0);
    let pair = Pair {
        mesh,
        pixel,
        made: OnceLock::new(),
    };
    let Some(cache) = CACHE.get().filter(|_| {
        *ENABLED.get_or_init(|| {
            std::env::var_os("VICTORY_MESH_PROGRAM_CACHE").is_some_and(|v| v == "1")
        })
    }) else {
        return pair.emit();
    };
    let input = input(build(), mesh, pixel);
    let path = cache.path_for(&CacheKey::new(&pair, &input));
    if let Ok(bytes) = std::fs::read(&path) {
        if let Some(value) = unpack(&bytes) {
            let hits = HITS.fetch_add(1, Ordering::Relaxed) + 1;
            if hits == 1 || hits.is_multiple_of(64) {
                tracing::info!(hits, "mesh program pairs loaded from disk");
            }
            return Ok(value);
        }
        let _ = std::fs::remove_file(&path);
    }
    let result = cache.get_or_convert(&pair, &input);
    if let Some(value) = pair.made.into_inner() {
        if result.is_ok() {
            let stored = STORES.fetch_add(1, Ordering::Relaxed) + 1;
            if stored == 1 || stored.is_multiple_of(64) {
                tracing::info!(stored, "mesh program pairs written to disk");
            }
        } else if value.is_ok() {
            static WARN: std::sync::Once = std::sync::Once::new();
            WARN.call_once(|| tracing::warn!(?result, "mesh program cache write failed"));
        }
        return value;
    }
    // Another process can publish between our read and get_or_convert.
    if let Some(value) = result
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|bytes| unpack(&bytes))
    {
        return Ok(value);
    }
    victory_shader::emit::emulate_mesh(mesh, pixel).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_pair_preserves_bindings_and_rejects_partial_or_damaged_data() {
        let mut compute = super::super::tests::shader();
        compute.stage = HwStage::Cs;
        let mut vertex = compute.clone();
        vertex.stage = HwStage::Vs;
        vertex.dxil.push(1);
        let pair = EmulatedMesh { compute, vertex };
        let mut bytes = pack(&pair);
        assert_eq!(unpack(&bytes), Some(pair));
        assert!(unpack(&bytes[..bytes.len() - 1]).is_none());
        bytes[16] ^= 1;
        assert!(unpack(&bytes).is_none());
    }

    #[test]
    fn pair_key_tracks_shader_settings_and_the_linked_pixel_program() {
        let key = input(&[0; 32], b"mesh", Some(b"pixel"));
        assert_ne!(key, input(&[1; 32], b"mesh", Some(b"pixel")));
        assert_ne!(key, input(&[0; 32], b"other mesh", Some(b"pixel")));
        assert_ne!(key, input(&[0; 32], b"mesh", Some(b"other pixel")));
        assert_ne!(
            input(&[0; 32], b"mesh", None),
            input(&[0; 32], b"mesh", Some(b""))
        );
    }
}
