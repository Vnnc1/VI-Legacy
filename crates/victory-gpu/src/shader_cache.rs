//! Translated shaders kept on disk (decision 0003): under the configured
//! cache folder, keyed by the container's content, translator schema and
//! host translation settings. Entries go through
//! `victory-pipeline`'s content-addressed cache, which writes them
//! atomically; an entry that does not read back is translated again.
//!
//! The entry is our own encoding of [`HostShader`]: a field added to it
//! must be added to `encode` and `decode` too (entries of older builds
//! are ignored anyway).

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use victory_pipeline::{Cache, Converter};
pub use victory_shader::emit::HostShader;
use victory_shader::emit::{StaticSampler, UserData};
use victory_shader::resource::RootIndexedView;
use victory_shader::{HwStage, RootType};

#[cfg(windows)]
pub(crate) mod mesh;

static CACHE: OnceLock<Cache> = OnceLock::new();
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);

/// Keeps translated shaders in `dir` from now on.
pub fn use_shader_cache(dir: PathBuf) {
    match Cache::open(dir) {
        Ok(cache) => {
            let _ = CACHE.set(cache);
        }
        Err(e) => tracing::warn!(error = %e, "no shader cache"),
    }
}

/// Shaders found in the cache and translated since the start.
pub(crate) fn counts() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}

/// Schema identifier of the shader translator and `VSH2` cache encoding.
/// Keeping a versioned schema instead of hashing the whole executable lets
/// `victory translate --warm-cache` and `victory run` (across `release` and
/// `diag` builds) share pre-compiled shaders on disk without orphaning cache
/// entries on unrelated runtime edits. Bump this constant whenever shader
/// translation semantics change.
const TRANSLATOR_SCHEMA: &[u8] = b"victory-shader-schema-v7";

///Shadercache statistics `(hits, misses)` since process start.
pub fn cache_counts() -> (u64, u64) {
    counts()
}

/// Probes host limits (`view_heap_limit`, `host_shader_model`, `host_max_wave`)
/// and locks in the shader cache's build key on the calling thread before
/// worker threads begin translating shaders.
pub fn prepare_shader_cache() {
    let _ = build();
}

/// What identifies this translator configuration: [`TRANSLATOR_SCHEMA`] plus
/// every target/translation switch (`loop_limit`, `view_heap_limit`,
/// `host_shader_model`, `host_max_wave`, `group_sync`, wave/f16 switches and
/// `shader_opt`).
fn build() -> &'static [u8; 32] {
    static BUILD: OnceLock<[u8; 32]> = OnceLock::new();
    BUILD.get_or_init(|| {
        let limit = victory_shader::emit::loop_limit();
        if limit != victory_shader::emit::DEFAULT_LOOP_LIMIT {
            tracing::warn!(
                limit,
                "VICTORY_SHADER_LOOP_LIMIT: translated loops stop sooner"
            );
        }
        crate::descriptor::host::probe_view_limit();
        let mut bytes = TRANSLATOR_SCHEMA.to_vec();
        bytes.push(0);
        bytes.extend_from_slice(&limit.to_le_bytes());
        bytes.extend_from_slice(&victory_shader::emit::view_heap_limit().to_le_bytes());
        bytes.extend_from_slice(&victory_shader::emit::host_shader_model().to_le_bytes());
        bytes.extend_from_slice(&victory_shader::emit::host_max_wave().to_le_bytes());
        bytes.push(victory_shader::emit::group_sync());
        for name in [
            "VICTORY_WAVE_WIDE",
            "VICTORY_WAVE_DEEP_SKIPS",
            "VICTORY_WAVE_OWN_BITS",
            "VICTORY_F16_NEAREST",
            "VICTORY_HALF_SUM_NEAR",
            "VICTORY_SM65_BARYCENTRICS",
            "VICTORY_CACHE_SALT",
        ] {
            bytes.extend_from_slice(name.as_bytes());
            bytes.push(b'=');
            if let Some(value) = std::env::var_os(name) {
                bytes.extend_from_slice(value.as_encoded_bytes());
            }
            bytes.push(0);
        }
        bytes.extend_from_slice(&victory_shader::emit::shader_opt().to_le_bytes());
        if victory_shader::emit::host_shader_model() < 0x66 {
            bytes.extend_from_slice(b":sm65-bary-v2");
        } else {
            // At SM 6.6 these follow the device, not the shader model (an
            // RX 580 under the Agility SDK has neither barycentrics nor more
            // than waves of 64). SM 6.5 keys stay as they were.
            // v2: no `WaveSize` a wave64-only host cannot run.
            bytes.extend_from_slice(b":sm66-caps-v2");
            bytes.push(u8::from(victory_shader::emit::host_barycentrics()));
            bytes.push(u8::from(victory_shader::emit::host_wave64_only()));
        }
        // Pixel shaders with triangle inputs (exact barycentrics from a
        // geometry stage, `victory_shader::emit::triangle_inputs_gs`) on a
        // host without barycentrics; `VICTORY_TRIANGLE_INPUTS=0` keeps the
        // old approximated translations and their keys.
        if !victory_shader::emit::host_barycentrics()
            && std::env::var_os("VICTORY_TRIANGLE_INPUTS").is_none_or(|v| v != "0")
        {
            bytes.extend_from_slice(b":triangle-inputs-v1");
        }
        *blake3::hash(&bytes).as_bytes()
    })
}

/// Translates `container` and stores it in the configured shader cache if not
/// already present, returning `(shader, was_hit)`.
pub fn warm(container: &[u8]) -> Result<(HostShader, bool), String> {
    let before = HITS.load(Ordering::Relaxed);
    let shader = host_shader(container)?;
    let hit = HITS.load(Ordering::Relaxed) > before;
    Ok((shader, hit))
}

struct Store<'a> {
    shader: &'a HostShader,
    ran: AtomicBool,
}

impl Converter for Store<'_> {
    fn id(&self) -> &'static str {
        "shader.dxil"
    }
    fn version(&self) -> u32 {
        1
    }
    fn convert(&self, _input: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.ran.store(true, Ordering::Relaxed);
        Ok(encode(self.shader))
    }
}

/// Writes an already-translated [`HostShader`] for `container` into the
/// runtime shader cache under the exact same key [`host_shader`] reads.
/// Returns `Ok(true)` if the entry was already cached, `Ok(false)` if written.
pub fn store_host_shader(container: &[u8], shader: &HostShader) -> Result<bool, String> {
    let Some(cache) = CACHE.get() else {
        return Err("no shader cache configured".into());
    };
    let input = [&build()[..], container].concat();
    let converter = Store {
        shader,
        ran: AtomicBool::new(false),
    };
    cache
        .get_or_convert(&converter, &input)
        .map_err(|e| format!("{e:#}"))?;
    let hit = !converter.ran.load(Ordering::Relaxed);
    if hit {
        HITS.fetch_add(1, Ordering::Relaxed);
    } else {
        MISSES.fetch_add(1, Ordering::Relaxed);
    }
    Ok(hit)
}

/// The translation of a console shader container, from the cache when
/// there is one.
pub(crate) fn host_shader(container: &[u8]) -> Result<HostShader, String> {
    let hash = blake3::hash(container).to_hex();
    if victory_shader::emit::gcn_compiler_refuses(&hash[..16]) {
        return Err("a program the host's GCN compiler crashes on (VICTORY_GCN_SKIP=0 tries it)".into());
    }
    let translate = |c: &[u8]| {
        let shader = victory_shader::emit::translate(c).map_err(|e| e.to_string());
        if victory_shader::emit::sm65_barycentric_approximations() > 0 {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                tracing::warn!(
                    "SM 6.5 without SV_Barycentrics: computed barycentrics approximated, those \
                     pixel shaders do not interpolate as the console's \
                     (VICTORY_SM65_BARYCENTRICS=1 keeps them exact)"
                );
            });
        }
        shader
    };
    match CACHE.get() {
        Some(cache) => cached(cache, build(), container, translate),
        None => translate(container),
    }
}

/// The cache entry's converter: the build and the container in, the
/// encoded translation out. `ran` tells a miss from a hit.
struct Translate<F> {
    translate: F,
    ran: AtomicBool,
}

impl<F: Fn(&[u8]) -> Result<HostShader, String> + Send + Sync> Converter for Translate<F> {
    fn id(&self) -> &'static str {
        "shader.dxil"
    }
    fn version(&self) -> u32 {
        // The build fingerprint in the input does the versioning.
        1
    }
    fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.ran.store(true, Ordering::Relaxed);
        let shader = (self.translate)(&input[32..]).map_err(anyhow::Error::msg)?;
        Ok(encode(&shader))
    }
}

fn cached(
    cache: &Cache,
    build: &[u8; 32],
    container: &[u8],
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    let input = [&build[..], container].concat();
    let converter = Translate {
        translate,
        ran: AtomicBool::new(false),
    };
    for _ in 0..2 {
        let path = cache
            .get_or_convert(&converter, &input)
            .map_err(|e| format!("{e:#}"))?;
        if let Some(shader) = std::fs::read(&path).ok().and_then(|b| decode(&b)) {
            let (counter, what) = if converter.ran.load(Ordering::Relaxed) {
                (&MISSES, "translated and cached")
            } else {
                (&HITS, "from the cache")
            };
            counter.fetch_add(1, Ordering::Relaxed);
            tracing::debug!(path = %path.display(), "shader {what}");
            return Ok(shader);
        }
        tracing::debug!(path = %path.display(), "unreadable shader cache entry; translating again");
        let _ = std::fs::remove_file(&path);
    }
    MISSES.fetch_add(1, Ordering::Relaxed);
    (converter.translate)(container)
}

const MAGIC: &[u8; 4] = b"VSH2";
const STAGES: [HwStage; 8] = [
    HwStage::Ls,
    HwStage::Hs,
    HwStage::Es,
    HwStage::Gs,
    HwStage::Vs,
    HwStage::Ps,
    HwStage::Ms,
    HwStage::Cs,
];

fn root_code(r: RootType) -> u32 {
    match r {
        RootType::Constants => 0,
        RootType::Descriptor => 1,
        RootType::Table => 2,
        RootType::ImmediateSampler => 3,
        RootType::ResourceHeap => 4,
        RootType::SamplerHeap => 5,
        RootType::Other(x) => 6 + x,
    }
}

fn root_type(code: u32) -> RootType {
    match code {
        0 => RootType::Constants,
        1 => RootType::Descriptor,
        2 => RootType::Table,
        3 => RootType::ImmediateSampler,
        4 => RootType::ResourceHeap,
        5 => RootType::SamplerHeap,
        x => RootType::Other(x - 6),
    }
}

/// Little-endian words and length-prefixed lists.
fn encode(s: &HostShader) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let word = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    let stage = STAGES.iter().position(|&x| x == s.stage).unwrap_or(0) as u32;
    word(&mut out, stage);
    word(&mut out, s.dxil.len() as u32);
    out.extend(&s.dxil);
    word(&mut out, s.user_data.len() as u32);
    for u in &s.user_data {
        for v in [u.index, u32::from(u.slot), root_code(u.root), u.dword] {
            word(&mut out, v);
        }
    }
    word(&mut out, s.samplers.len() as u32);
    for sampler in &s.samplers {
        for &v in sampler {
            word(&mut out, v);
        }
    }
    word(&mut out, s.static_samplers.len() as u32);
    for t in &s.static_samplers {
        let [u, v, w] = t.address;
        let words = [
            t.filter,
            u,
            v,
            w,
            t.mip_lod_bias.to_bits(),
            t.max_anisotropy,
            t.comparison,
            t.border,
            t.min_lod.to_bits(),
            t.max_lod.to_bits(),
        ];
        for v in words {
            word(&mut out, v);
        }
    }
    for slots in [&s.root_cbvs, &s.root_srvs, &s.root_uavs] {
        word(&mut out, slots.len() as u32);
        out.extend(slots);
    }
    word(&mut out, s.heap_tables.len() as u32);
    for &(space, kind) in &s.heap_tables {
        word(&mut out, space);
        word(&mut out, u32::from(kind));
    }
    word(&mut out, s.root_indexed_views.len() as u32);
    for view in &s.root_indexed_views {
        for value in [
            u32::from(view.table_slot),
            u32::from(view.constant_slot),
            view.constant_dword,
            view.byte_offset,
            u32::from(view.shift),
        ] {
            word(&mut out, value);
        }
    }
    out
}

fn decode(bytes: &[u8]) -> Option<HostShader> {
    struct Reader<'a>(&'a [u8]);
    impl<'a> Reader<'a> {
        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            let (head, rest) = self.0.split_at_checked(n)?;
            self.0 = rest;
            Some(head)
        }
        fn word(&mut self) -> Option<u32> {
            Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
        }
        fn list(&mut self) -> Option<Vec<u8>> {
            let n = self.word()? as usize;
            Some(self.take(n)?.to_vec())
        }
    }
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC {
        return None;
    }
    let stage = *STAGES.get(r.word()? as usize)?;
    let dxil = r.list()?;
    let n = r.word()? as usize;
    let mut user_data = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        user_data.push(UserData {
            index: r.word()?,
            slot: u8::try_from(r.word()?).ok()?,
            root: root_type(r.word()?),
            dword: r.word()?,
        });
    }
    let n = r.word()? as usize;
    let mut samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        samplers.push([r.word()?, r.word()?, r.word()?, r.word()?]);
    }
    let n = r.word()? as usize;
    let mut static_samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        static_samplers.push(StaticSampler {
            filter: r.word()?,
            address: [r.word()?, r.word()?, r.word()?],
            mip_lod_bias: f32::from_bits(r.word()?),
            max_anisotropy: r.word()?,
            comparison: r.word()?,
            border: r.word()?,
            min_lod: f32::from_bits(r.word()?),
            max_lod: f32::from_bits(r.word()?),
        });
    }
    let root_cbvs = r.list()?;
    let root_srvs = r.list()?;
    let root_uavs = r.list()?;
    let n = r.word()? as usize;
    let mut heap_tables = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        heap_tables.push((r.word()?, u8::try_from(r.word()?).ok()?));
    }
    let n = r.word()? as usize;
    let mut root_indexed_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        root_indexed_views.push(RootIndexedView {
            table_slot: u8::try_from(r.word()?).ok()?,
            constant_slot: u8::try_from(r.word()?).ok()?,
            constant_dword: r.word()?,
            byte_offset: r.word()?,
            shift: u8::try_from(r.word()?).ok().filter(|&s| s < 32)?,
        });
    }
    r.0.is_empty().then_some(HostShader {
        stage,
        dxil,
        user_data,
        samplers,
        static_samplers,
        root_cbvs,
        root_srvs,
        root_uavs,
        heap_tables,
        root_indexed_views,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn shader() -> HostShader {
        HostShader {
            stage: HwStage::Ps,
            dxil: b"DXBC and the rest".to_vec(),
            user_data: vec![UserData {
                index: 8,
                slot: 1,
                root: RootType::Table,
                dword: 0,
            }],
            samplers: vec![[0x400, 0xc0_0000, 0x18f0_0000, 0]],
            static_samplers: vec![StaticSampler::from_words([
                0x400,
                0xc0_0000,
                0x18f0_0000,
                0,
            ])],
            root_cbvs: vec![2],
            root_srvs: vec![0, 3],
            root_uavs: vec![1],
            heap_tables: vec![(2, 0), (3, 3)],
            root_indexed_views: vec![RootIndexedView {
                table_slot: 1,
                constant_slot: 2,
                constant_dword: 3,
                byte_offset: 32,
                shift: 5,
            }],
        }
    }

    #[test]
    fn translations_come_back_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path()).unwrap();
        let build = [7u8; 32];
        let container = b"a console container".as_slice();
        let runs = AtomicU64::new(0);
        let translate = |_: &[u8]| {
            runs.fetch_add(1, Ordering::Relaxed);
            Ok(shader())
        };
        assert_eq!(cached(&cache, &build, container, translate), Ok(shader()));
        assert_eq!(cached(&cache, &build, container, translate), Ok(shader()));
        assert_eq!(runs.load(Ordering::Relaxed), 1, "the second came from disk");

        // Another build translates again.
        assert_eq!(cached(&cache, &[8; 32], container, translate), Ok(shader()));
        assert_eq!(runs.load(Ordering::Relaxed), 2);

        // A damaged entry is a miss, translated and stored again.
        for e in walk(dir.path()) {
            std::fs::write(e, b"VSH2 broken").unwrap();
        }
        assert_eq!(cached(&cache, &build, container, translate), Ok(shader()));
        assert_eq!(runs.load(Ordering::Relaxed), 3);
        assert_eq!(cached(&cache, &build, container, translate), Ok(shader()));
        assert_eq!(runs.load(Ordering::Relaxed), 3);

        // Failures are not stored.
        let fail = |_: &[u8]| Err::<HostShader, _>("unsupported".to_owned());
        assert!(cached(&cache, &build, b"other", fail).is_err());
    }

    fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                files.extend(walk(&e.path()));
            } else {
                files.push(e.path());
            }
        }
        files
    }

    #[test]
    fn entries_round_trip_and_reject_damage() {
        let bytes = encode(&shader());
        assert_eq!(decode(&bytes), Some(shader()));
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode(&[bytes.as_slice(), &[0]].concat()), None);
        assert_eq!(decode(b"VSH0"), None);
    }

    #[test]
    fn store_converter_matches_runtime_cache_key() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path()).unwrap();
        let build = [9u8; 32];
        let container = b"prewarmed container".as_slice();
        let s = shader();
        let input = [&build[..], container].concat();
        let store = Store {
            shader: &s,
            ran: AtomicBool::new(false),
        };
        cache.get_or_convert(&store, &input).unwrap();
        assert!(store.ran.load(Ordering::Relaxed));
        let runs = AtomicU64::new(0);
        let got = cached(&cache, &build, container, |_| {
            runs.fetch_add(1, Ordering::Relaxed);
            Err("should not run".into())
        });
        assert_eq!(got, Ok(s));
        assert_eq!(runs.load(Ordering::Relaxed), 0);
    }
}
