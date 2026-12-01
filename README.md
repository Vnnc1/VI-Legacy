# VI-Legacy

![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)
![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D6)
![Graphics](https://img.shields.io/badge/Direct3D%2012-Shader%20Model%206.5%2B-ED1C24)
![Target](https://img.shields.io/badge/hardware-RX%20580%20%7C%20Xeon%20%7C%20Ryzen%205%205500%20%7C%2016GB%20RAM-success)
![Language](https://img.shields.io/badge/language-Rust-DEA584)

> 🇺🇸 **English** | [🇧🇷 **Português abaixo**](#portugues)

**VI-Legacy** is an open-source Windows compatibility and shader-translation layer built to run **an Xbox Series X|S title** natively on **older GPUs (Shader Model 6.5, no Mesh Shaders, no Ray Tracing)** and **budget / 2017–2022 mainstream PCs** — led by hardware like the **AMD Radeon RX 580 8 GB**, **Intel Xeon X99 kits**, **AMD Ryzen 5 5500 / 3600**, **GTX 1060 / 1660**, and **16 GB RAM** systems.

While most efforts target modern high-end GPUs (Shader Model 6.6+, hardware Mesh Shaders, 16 GB VRAM, and 32–64 GB RAM), **VI-Legacy** has a clear community-driven mission: **push accessible, legacy hardware as far as engineering allows** by replacing next-gen hardware requirements with compute/geometry emulation, zero-copy memory bridges, and strict VRAM/RAM residency guardrails.

> **Strict Clean-Room & Asset Policy ([docs/asset-policy.md](docs/asset-policy.md)):**
> **Nothing from any game is stored, accepted, or distributed in this repository** — zero assets, executables, shader dumps, proprietary strings, or screenshots. Everything runs locally from the user's own legally obtained files and is automatically enforced by `cargo xtask policy`.

---

## Why VI-Legacy Exists

Native Xbox Series X|S titles assume a unified RDNA 2 APU with **16 GB / 10 GB shared memory**, **mandatory Mesh Shaders**, **hardware Ray Tracing**, **SM 6.6 bindless descriptor heaps**, **native `SV_Barycentrics`**, and **AMD Zen 2 CPU instructions (`CLZERO`, `MONITORX`, `MWAITX`, `SSE4A`)**.

On a popular 2017–2022 budget PC (e.g., **RX 580 + Xeon E5 v3/v4 kit or Ryzen 5 5500 + 16 GB RAM**), the title hits six hard hardware walls out of the box. Here is how **VI-Legacy** breaks through each one:

| Console Requirement | Legacy PC Limitation (Polaris / Pascal / Xeon / 16 GB) | How **VI-Legacy** Solves It |
| :--- | :--- | :--- |
| **Mesh Shaders (`ms_6_6`)** | Missing on RX 400/500, RX 5000 (RDNA 1), and GTX 1000/1600 | 2-stage software emulation (`cs_6_5` compute pre-pass + `vs_6_5` indexed vertex passthrough) backed by an atomic disk cache (`crates/victory-shader/src/emit/mesh_emul.rs`) |
| **`SV_Barycentrics`** | `BarycentricsSupported = FALSE` on RX 580 / Polaris | Generated Geometry Shader stage (`gs_6_5`, `emit/triangle.rs`) delivering exact perspective/linear weights and flat corner values (**zero approximations** on supported pipelines) |
| **SM 6.6 Bindless (`ResourceDescriptorHeap`)** | Polaris on Windows 10 caps at **Shader Model 6.5** | Automatic root-signature and heap-access lowering into SM 6.5 descriptor tables + deterministic static-sampler ordering (`sampler_order.rs`) |
| **64-bit Image Atomics & `RGB9E5` RTVs** | No 64-bit typed UAV atomics on SM 6.5; `R9G9B9E5` refused as RTV | `R32G32_UINT` read-modify-write fallback (`VICTORY_SM65_IMAGE_ATOMIC64=1`) + transparent promotion of writable `RGB9E5` render targets to `RGBA16_FLOAT` |
| **Zen 2 Instructions (`CLZERO`, `SSE4A`, `MWAITX`)** | Missing on **Intel Xeon Haswell/Broadwell-EP** and older Intel CPUs | Seamless trap-and-emulate + binary patching for `CLZERO`, `CLWB`, `MONITORX`, `MWAITX`, `INSERTQ`, and `EXTRQ` (`crates/victory-loader/src/console_insn.rs`) |
| **8 GB VRAM + 16 GB System RAM** | VRAM spillover & commit spikes freeze Windows (`dwm.exe`) | 82% WDDM Shared GPU (`NON_LOCAL`) cap, zero-copy 32-bit constant heaps (`port.rs`), split `BC1..BC7` / `BC4..BC5` mip caps, flight-safe `retire`, and an anti-freeze OOM circuit breaker (`VICTORY_OOM_ABORT=1`) |

---

## Current Status on Real Legacy Hardware (November 2026)

### Reference Low-Spec Test Rig
- **GPU:** AMD Radeon RX 580 2048SP **8 GB GDDR5** (Polaris / GCN4 — Shader Model **6.5**, Wave64, **no** Mesh Shaders, **no** Ray Tracing, **no** `SV_Barycentrics`)
- **CPU:** Intel **Xeon E5-2666 v3** (X99 Haswell-EP, 10C/20T) *(targeting the same budget class as Xeon kits, Ryzen 5 3600 / 5500, and Core i5-10400F builds)*
- **Memory & OS:** **16 GB RAM** (~15.85 GiB usable + SSD pagefile) · **Windows 10 22H2 (build 19045)**

| Execution Stage | Status on RX 580 8 GB + Xeon + 16 GB RAM |
| :--- | :--- |
| **Boot, initial setup, menus, and localized UI/subtitles** | ✅ Working at **30 FPS** |
| **Intro videos & audio decoding (Opus / XMA2)** | ✅ Working |
| **Account selector & persistent local saves** | ✅ Working |
| **Offline SM 6.5 DXIL translation & validation (`26,599` containers)** | ✅ **`25,005` cached shaders**, **`13,475` VS+PS PSOs**, and **`2,728` Compute PSOs** accepted by the AMD driver |
| **Live Emulated Mesh Shaders + Exact Barycentrics** | ✅ **`1,028+` live emulated Mesh PSOs** built in-scene with zero GS signature refusals (`0` barycentric approximations) |
| **Live 3D World & Opening Cutscenes** | 🟡 **Rendering live on RX 580** (`~2.7–3.2 FPS` sustained median, **peaks of `7.2–8.2 FPS`**, **`0` GPU TDRs / `0` crashes** across continuous test runs) — native deferred lighting, sparse mips, and CPU copy-back optimization in active development |

---

## Core Engineering Pillars

1. **SM 6.5 Software Mesh Shader Emulation (`crates/victory-shader/src/emit/mesh_emul.rs` & `crates/victory-gpu/src/mesh_emul.rs`):**
   - Lowers console `HwStage::Ms` shaders into a `cs_6_5` compute pre-pass writing exported vertex/primitive attributes and non-culled triangle indices into internal root UAVs (`SLOT_MESH_CTRL`, `SLOT_MESH_VTX`, `SLOT_MESH_IDX`), consumed by an indexed `vs_6_5` passthrough stage and cached atomically on disk (`VICTORY_MESH_PROGRAM_CACHE=1`).
2. **Exact Barycentrics via Geometry Shader (`crates/victory-shader/src/emit/triangle.rs`):**
   - Eliminates faceted/"flat" shading on faces, vehicles, and curved surfaces on GPUs without `SV_Barycentrics`, dynamically relocating system-value rows (`SV_Position`) and sorting `OSG1` registers to satisfy DXIL Validator 1.6 (with automatic fallback when all 32 PS input rows are full).
3. **GCN4 / RDNA 1 Anti-TDR Descriptor Safety (`crates/victory-gpu/src/descriptor/host.rs` & `host.rs`):**
   - Tracks descriptor classes per view-heap slot (`KIND_*`: Buffer SRV/UAV, CBV, 1D/2D/3D Texture SRV/UAV) so nulling a released slot always writes a matching typed null descriptor (`null_by_kind`), deferring shader-visible null writes while GPU submissions are in flight (`flush_deferred_nulls`) and retiring scratch buffers behind submission fences (`retire`).
4. **Spatial HDR Compositor, True sRGB + 12-bit Octahedral Normals (`crates/victory-gpu/src/host/display.rs` & `ambient.rs`):**
   - GPU log-average auto-exposure + ACES Filmic tonemapping, accurate sRGB material decoding + per-pixel 2×12-bit octahedral normal maps (`VICTORY_MATERIAL_LIGHT=coverage`), universal G-buffer material texture promotion (`VICTORY_ALL_SURFACE_TEXTURES=1`), and non-RT reflection clamping (`KLBF_EYES_FIX=1`).
5. **16 GB RAM & 8 GB VRAM Survival Kit (`port.rs`, `shadow.rs`, `resource.rs`, `inplace.rs`):**
   - Zero-copy 32-bit constant buffer heap via `OpenExistingHeapFromFileMapping` (`VICTORY_PORT_CONSTANTS=1`), dedicated VRAM reservation for critical buffers (`VICTORY_CARD_BUFFERS_MIN_KB=64`), split mip caps for color/albedo (`1024`) vs. `BC4/BC5` normal/mask maps (`512`), and emergency commit reclamation (`KLBF_EMERGENCY_RECLAIM=1`).

---

## Quick Start & Building from Source

### Minimum Requirements for Testing & Development
- **OS:** Windows 10 (22H2+) or Windows 11 x64
- **GPU:** Direct3D 12 GPU with **Shader Model 6.5+** and **6 GB–8 GB+ VRAM** (e.g., Radeon RX 580 8 GB, RX 570 8 GB, RX 5500 XT / 5700 XT, GeForce GTX 1060 6 GB / 1070 / 1660 / RTX 20+ series)
- **CPU:** x86-64 with **AVX2** (e.g., Intel Xeon E5 v3/v4, 4th-gen+ Core i5/i7, AMD Ryzen 1000–5000 series such as **Ryzen 5 5500**)
- **RAM:** **16 GB RAM** *(on 16 GB hosts, configure a **20–32 GB Windows pagefile on an SSD** in System Properties → Virtual Memory to prevent Windows commit error `1455`)*
- **Toolchain:** Rust (`rust-toolchain.toml` — `x86_64-pc-windows-msvc`), Visual Studio 2022 C++ Build Tools, Windows SDK, and Microsoft's [DirectX Shader Compiler (DXC)](https://github.com/microsoft/DirectXShaderCompiler/releases) (`dxil.dll` + `dxc.exe`).
  - *Tip:* If `dxil.dll` or `dxc.exe` is not found automatically in your Windows SDK path, point `VICTORY_DXIL` to `dxil.dll` and `VICTORY_PC_DXC` to `dxc.exe`. For newer D3D12 runtime features on Windows 10, an optional `--features agility` Cargo feature is also available.

### Build Steps
```powershell
# 1. Copy the example config and point it at YOUR directories (always OUTSIDE the repo!)
copy victory.example.toml victory.toml

# 2. Verify configuration, unit tests, and clean-room repository policy
cargo run -p victory -- config
cargo test --workspace
cargo xtask policy

# 3. Build the release binary (or --profile diag --features diagnostics for profiling)
cargo build --release --locked -p victory

# 4. (Recommended on first run) Pre-warm the SM 6.5 shader & PSO cache offline
.\target\release\victory.exe translate --validate --pipelines --warm-cache
```

### Recommended Preset for 8 GB VRAM + 16 GB RAM (`RX 580 / Xeon / Ryzen 5 5500`)

For the supported title build, select a Series S profile directly:

```powershell
.\target\release\victory.exe run "D:\victory-data\game\<title_executable>" --execute --preset low
```

`low` targets a 480p scene, `balanced` targets 540p and `potato` targets 360p. All three request 720p output. Existing environment settings override the profile defaults. Omit `--execute` to verify the build and prepare the image before starting the title.

Add `--compact-textures` to target a maximum of 512 px on the longest side of sampled 2D block-compressed materials with suitable mip chains. Smaller configured caps still apply. This selects existing mip levels when building the PC resource and keeps the scene resolution of the selected preset. The source archives stay intact.

Add `--preload-assets` to spend more time preparing a scene during loading. On first launch the runtime reads the opening blocks of five asset archives. Later launches use a per-build history of successful DirectStorage reads. During play a background reader follows familiar sequences, or reads ahead along a sequential stream. During light frames the renderer can prepare shader pipelines and stage material textures already mapped by the title. Extra work yields under memory pressure. This option can be combined with `--compact-textures`.

To warm the Windows file cache before starting the game, run `victory run "path\game.exe" --preset low --preload-assets`. It reports bytes and blocks read per archive. Add `--execute` when ready to play. GPU texture uploads and pipeline creation take place during execution.

The older 540p configuration below is also available as a manual launcher. Create it outside the repository and adjust its paths:

```bat
@echo off
setlocal EnableExtensions

set "VICTORY_CONFIG=D:\victory-data\victory.toml"
rem Optional if not in Windows SDK PATH:
rem set "VICTORY_DXIL=D:\victory-data\dxc\dxil.dll"
rem set "VICTORY_PC_DXC=D:\victory-data\dxc\dxc.exe"
set "VICTORY_DISPLAY_MODE=1280x720"
set "VICTORY_COMPOSE_HEIGHT=720"
set "VICTORY_SCENE_HEIGHT=540"
set "VICTORY_LOG=info"

rem --- SM 6.5 Emulation, Geometry, Exposure & Materials ---
set "VICTORY_MESH_EMUL=1"
set "VICTORY_MESH_PROGRAM_CACHE=1"
set "VICTORY_SM65_IMAGE_ATOMIC64=1"
set "VICTORY_AUTO_EXPOSURE=1"
set "VICTORY_SHARPEN=0.65"
set "VICTORY_PAD_SMALL_DSV=1"
set "VICTORY_AMBIENT_SKY=1"
set "VICTORY_AMBIENT_REFLECT=1"
set "VICTORY_OPAQUE_LIGHT=0"
set "VICTORY_MATERIAL_LIGHT=coverage"
set "VICTORY_SPATIAL_SCENE_AUTO=0"
set "KLBF_EYES_FIX=1"

rem --- Textures, Streaming & 8 GB VRAM / 16 GB RAM Guardrails ---
set "VICTORY_SURFACE_TEXTURES=1"
set "VICTORY_PED_TEXTURES=1"
set "VICTORY_WORLD_TEXTURES=1"
set "VICTORY_ALL_SURFACE_TEXTURES=1"
set "VICTORY_TEXTURE_DROP_MIPS=1"
set "VICTORY_BC_MAX_SIDE=1024"
set "VICTORY_BC_MAX_SIDE_AUX=512"
set "VICTORY_TEXTURE_STAGE_MB=160"
set "VICTORY_TEXTURE_STAGE_MS=90"
set "VICTORY_TEXTURE_CATCHUP=1"
set "VICTORY_BAKE_TEXTURES_MS=1200"
set "VICTORY_EARLY_TEXTURES_MS=20"
set "VICTORY_RELEASE_SLOT_REFS=1"
set "KLBF_EMERGENCY_RECLAIM=1"
set "VICTORY_OOM_ABORT=1"

rem --- CPU / Buffer / Pipeline Optimizations ---
set "VICTORY_PIPELINE_WORKERS=4"
set "VICTORY_PORT_CONSTANTS=1"
set "VICTORY_PLACEMENT_HEAPS=1"
set "VICTORY_COPY_PLAIN=1"
set "VICTORY_WRITE_PLAIN=1"
set "VICTORY_WIDE_REFRESH=1"
set "VICTORY_REFRESH_COALESCE=1"
set "VICTORY_CARD_HASH_GROUP=1"
set "VICTORY_CARD_REHASH_RUNS=1"
set "VICTORY_JOIN_COPIES=1"
set "VICTORY_CARD_BUFFERS_MIN_KB=64"
set "VICTORY_LIBRARY_STORE_LATER=1"
set "KLBF_RAW_VIEW_FIX=1"
set "KLBF_SAMPLER_ORDER=1"
set "KLBF_PIPELINE_NOBLOCK=1"

"D:\victory-data\victory.exe" run "D:\victory-data\game\<title_executable>" --execute --console series-s
```

### Controls (Keyboard Fallback when No XInput Controller is Connected)
| Keys | Controller Mapping |
| :--- | :--- |
| `W A S D` / `I J K L` | Left / Right Stick |
| Arrow Keys | D-Pad |
| `Enter`, `Backspace`, `X`, `Y` | A, B, X, Y |
| `Q` / `E`, `Z` / `C` | LB / RB, LT / RT |
| `F` / `H` · `Esc` / `Tab` | L3 / R3 · Menu / View |

---

## Help Wanted! Open Community Roadmap

**VI-Legacy** is built openly so developers and low-spec hardware enthusiasts can collaborate directly. Check our technical deep-dive in [docs/proximos-passos-rx580.md](docs/proximos-passos-rx580.md) and jump into any of these high-impact tracks:

1. **`TiledResourcesTier = 2` On-Demand Sparse Textures (Huge Win for 4 GB / 6 GB / 8 GB GPUs):**
   - Older GPUs like the **RX 580** and **GTX 1060** natively support `TiledResourcesTier = 2`! Backing streamed 2D textures with `CreateReservedResource` + 64 KiB `UpdateTileMappings` only for resident mip levels will save **2–3 GB of VRAM**, unlocking sharper close-up textures without exceeding 6–8 GB budgets.
2. **CPU Copy-Back Parallelism & Fence-Safe Section Aliasing (Xeon & Ryzen 5 5500 Speedup):**
   - On stabilized frames, the RX 580 GPU itself already spends only **`43–76 ms` (`13–23 FPS` potential!)**, while single-threaded CPU `copying back` (`150–210 ms`) and `preparing: copies` (`80–140 ms`) dominate frame times. Adding multi-threaded 32-byte block merging and fence-retained section aliasing in `crates/victory-gpu/src/inplace.rs` is our biggest immediate FPS unlock!
3. **Native Deferred HDR Lighting & `Placed` 2D/3D UAV Mirrors:**
   - Mirror `View::Placed(true, ...)` unordered texture views in `crates/victory-gpu/src/descriptor/host.rs`, unlock the remaining compute shaders (`descriptor-as-data` / `lane-mask`), and expand screen-space 64×36 radiance bounce in `crates/victory-gpu/src/ambient.rs`.
4. **Legacy GPU & 16 GB RAM Hardware Matrix Testing:**
   - Own an **RX 570 / 580 / 590**, **RX 5500 XT / 5600 XT / 5700 XT**, **GTX 1060 / 1070 / 1650 / 1660**, **Intel Arc**, **Xeon X79/X99 kit**, or **Ryzen 5 2600 / 3600 / 5500**? Test presets, tune memory budgets, and open Issues/PRs with telemetry (`FPS`, `VRAM`, `RAM`, `DRED` breadcrumbs — never attach proprietary game data or screenshots to the repo).

### Contributing Guidelines (Pull Requests)
1. Install the repository pre-commit hook: `cargo xtask install-hooks`
2. **Rule #1 (non-negotiable):** never include literal internal game shader/file names, binaries, dumps, or screenshots in code or commits (always use 16-char BLAKE3 container hashes or 64-bit FNV-1a tuples).
3. Verify before opening a PR:
   ```powershell
   cargo test --workspace
   cargo xtask policy
   ```

---

## Credits & License (GPL-3.0-or-later)

**VI-Legacy** is free software distributed under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)) and stands on the shoulders of open-source community work:

- **[Marvisak/VIctory](https://github.com/Marvisak/VIctory)** — original Xbox Series X|S HLE runtime, x86-64 loader, GFX10→DXIL compiler, and Direct3D 12 backend.
- **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)** — 3D world rendering foundations, async relay, VRAM residency, and DXIL optimizer passes.
- **[DanShag/deVIant](https://github.com/DanShag/deVIant)** & **[ITzNomadic/VIctory](https://github.com/ITzNomadic/VIctory)** — portable Geometry Shader barycentrics, RDNA 1 / WDDM `NON_LOCAL` 16 GB RAM guardrails, and OOM circuit breaker.
- **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**, **`klbf-lab`**, **`rodrion-vi`** & **`cool_fox`** — stand-in GI research, zero-copy constant heaps, AMD Polaris/GCN4 SRD fixes, deterministic sampler ordering, and VRAM buffer reservations.

---

<a id="portugues"></a>

## 🇧🇷 Português — VI-Legacy

O **VI-Legacy** é uma camada open-source de compatibilidade e tradução de shaders em Windows criada para executar **um título Xbox Series X|S** nativamente em **placas de vídeo antigas (Shader Model 6.5, sem Mesh Shaders e sem Ray Tracing)** e **PCs acessíveis da geração 2017–2022** — como **Radeon RX 580 8 GB**, **kits Xeon X99**, **Ryzen 5 5500 / 3600**, **GTX 1060 / 1660** e sistemas com **16 GB de RAM**.

> **Política Estrita de Arquivos ([docs/asset-policy.md](docs/asset-policy.md)):**
> **Nenhum arquivo, asset, executável, dump de shader, string interna ou captura de jogo é armazenado, aceito ou distribuído neste repositório.** Tudo roda localmente a partir da cópia legal do próprio usuário e é verificado por `cargo xtask policy`.

### O Que o VI-Legacy Já Faz em Hardware Antigo
- **Emulação de Mesh Shaders em SM 6.5 (`cs_6_5` + `vs_6_5`):** executa pipelines de Mesh Shader em GPUs Polaris, Pascal, Turing e RDNA 1 sem suporte de hardware (`crates/victory-shader/src/emit/mesh_emul.rs`), com cache persistente em disco.
- **Baricêntricas Exatas sem `SV_Barycentrics` (`gs_6_5`):** estágio de Geometry Shader gerado (`crates/victory-shader/src/emit/triangle.rs`) entregando interpolação exata e valores flat por vértice (**zero aproximações**).
- **Fallbacks SM 6.5 & Emulação de CPU para Kits Xeon:** rebaixamento automático de heaps bindless SM 6.6 para tabelas SM 6.5, emulação de atômicas de imagem de 64 bits (`VICTORY_SM65_IMAGE_ATOMIC64=1`), promoção `RGB9E5` → `RGBA16_FLOAT`, e emulação das instruções Zen 2 (`CLZERO`, `CLWB`, `MONITORX`, `MWAITX`, `SSE4A`) em `crates/victory-loader/src/console_insn.rs`.
- **Proteções para 8 GB de VRAM e 16 GB de RAM:** heap 32-bit zero-copy (`OpenExistingHeapFromFileMapping`), tetos separados de mips (`1024` cor / `512` `BC4/BC5` auxiliares), promoção prioritária universal de texturas do G-buffer, descritores nulos tipados seguros em voo (`flush_deferred_nulls`), limite de 82% na GPU compartilhada WDDM (`NON_LOCAL`) e disjuntor anti-congelamento (`VICTORY_OOM_ABORT=1`).

### Status Medido na Radeon RX 580 8 GB + Xeon E5-2666 v3 + 16 GB RAM (Windows 10)
- **Boot, menus, vídeos, áudio e saves locais:** funcionando a **30 FPS**.
- **Cobertura SM 6.5:** **`25.005` shaders em cache**, **`13.475` PSOs VS+PS**, **`2.728` PSOs Compute** e **`1.028+` PSOs de malha emulados ao vivo** aceitos na RX 580 com **`0` aproximações baricêntricas**.
- **Mundo 3D e cutscenes em tempo real:** renderizando ao vivo a **`~2,7–3,2 FPS` de mediana (picos de `7,2–8,2 FPS`)**, com **`0` TDRs e `0` crashes** nas baterias contínuas.

### Como Ajudar no Projeto
Para iniciar no perfil de 480p com saída em 720p, use `victory run "caminho\jogo.exe" --execute --preset low`. O perfil seleciona Series S e respeita as variáveis já definidas no seu ambiente. Para 540p, use `--preset balanced`. Os comandos de compilação e o exemplo de configuração manual estão na seção em inglês. O diagnóstico de cópias está no [roteiro técnico](docs/proximos-passos-rx580.md).

Acrescente `--compact-textures` para usar até 512 px no maior lado dos materiais 2D comprimidos que tenham níveis de detalhe compatíveis. O port usa os níveis menores já presentes na textura e preserva limites configurados abaixo de 512 px. A opção atua na cópia para PC durante o carregamento.

Use `victory run "caminho\jogo.exe" --execute --preset low --preload-assets` para antecipar leituras de cenário, animações, texturas e shaders. O console mostra o progresso por pacote. O primeiro carregamento aprende os blocos pedidos pelo jogo e os seguintes aproveitam esse histórico. As telas de pouca atividade gráfica dão mais tempo à preparação de pipelines e aos materiais cujos dados já chegaram. Durante o jogo, a leitura antecipada continua em segundo plano. Em quadros rápidos o port também pode preparar pequenos lotes de texturas. A opção respeita a margem de memória e aceita `--compact-textures`.

Para aquecer o cache de arquivos do Windows antes da partida, use `victory run "caminho\jogo.exe" --preset low --preload-assets`. O relatório mostra os bytes e blocos lidos por pacote. Acrescente `--execute` para jogar. O envio de texturas à GPU e a criação de pipelines acontecem durante a execução.

Contribuições em **Rust, Direct3D 12, DXIL/HLSL** e testes em placas de 4 GB / 6 GB / 8 GB + kits Xeon / Ryzen 5 5500 com 16 GB de RAM são muito bem-vindos! Sempre rode `cargo test --workspace` e `cargo xtask policy` antes de abrir um Pull Request.
