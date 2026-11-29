# Technical Roadmap & Contributor Guide — VI-Legacy (RX 580 / Xeon / Ryzen 5 / 16 GB RAM)

> 🇺🇸 **English** | [🇧🇷 **Português abaixo**](#portugues)

This document details **VI-Legacy**'s current architecture on Shader Model 6.5 / legacy hardware, the optimizations already validated on a physical **Radeon RX 580 8 GB + Xeon E5-2666 v3 + 16 GB RAM** rig, measured frame-time bottlenecks, and our prioritized engineering roadmap (`P0`–`P5`) for contributors.

---

## 1. Reference Legacy Rig & Clean-Room Rules

### Validated Low-Spec Baseline
- **GPU:** AMD Radeon RX 580 2048SP (`8 GiB` GDDR5, WDDM local budget `~7.4 GiB`, driver `31.0.21924.61`).
  - **Polaris / GCN4 Hardware Profile:** Shader Model **6.5** cap on Windows 10, `Wave64`-only, **no** native Mesh Shaders (`mesh_emul.rs` required), **no** SM 6.6 bindless descriptor heaps, **no** native `SV_Barycentrics` (`triangle.rs` required), **no** `ConservativeRaster`, **no** 64-bit typed UAV atomics in SM 6.5, and native hardware support for **`TiledResourcesTier = 2`**.
- **CPU & System Memory:** Intel Xeon E5-2666 v3 (10C/20T Haswell-EP; Zen 2 instructions `CLZERO`, `CLWB`, `MONITORX`, `MWAITX`, and `SSE4A` emulated in `crates/victory-loader/src/console_insn.rs`), **16 GB RAM** (~15.85 GiB usable + SSD pagefile), Windows 10 22H2.
  - *Representative of 2017–2022 budget builds: X99 Xeon kits, Ryzen 5 2600 / 3600 / 5500, and Core i5-10400F + 16 GB DDR4.*

### Mandatory Clean-Room Policy ([asset-policy.md](asset-policy.md))
1. **Zero game-derived material in the repository:** never commit internal shader or archive names, binary dumps, executable strings, or game screenshots.
2. Identify specific shaders strictly via **16-character BLAKE3 container hashes** (`s.hash`) or **64-bit FNV-1a `(len, hash, prefix)`** tuples over `s.container` (see `crates/victory-gpu/src/ambient.rs` and `crates/victory-gpu/src/pipeline/make.rs`).
3. Keep all game, cache, save, and log directories **outside the repository** (`victory.toml` or `VICTORY_*` environment variables).
4. Run full checks before opening any PR:
   ```powershell
   cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
   cargo test --workspace --locked
   cargo xtask policy
   ```

---

## 2. What Is Already Integrated & Validated

1. **SM 6.5 Mesh Shader Emulation + Exact Barycentrics:**
   - `crates/victory-shader/src/emit/mesh_emul.rs` & `crates/victory-gpu/src/mesh_emul.rs`: lowers console `HwStage::Ms` shaders into a `cs_6_5` compute pre-pass writing vertices/primitives/indices to internal root UAVs + an indexed `vs_6_5` passthrough stage, backed by atomic disk cache `v3` (`VICTORY_MESH_EMUL=1`, `VICTORY_MESH_PROGRAM_CACHE=1`).
   - `crates/victory-shader/src/emit/triangle.rs`: on-demand `gs_6_5` Geometry Shader for GPUs without `SV_Barycentrics`, delivering exact perspective/linear weights and flat corner attributes with DXIL 1.6 `OSG1` register sorting and automatic fallback when all 32 PS input rows are full (`without_triangle_inputs`).
   - Optional 64-bit image atomic fallback on SM 6.5 via `R32G32_UINT` (`VICTORY_SM65_IMAGE_ATOMIC64=1` in `crates/victory-shader/src/emit/lower.rs`).

2. **Anti-TDR Descriptor Safety & 16 GB RAM / 8 GB VRAM Guardrails:**
   - `crates/victory-gpu/src/descriptor/host.rs`: per-slot descriptor kind tracking (`KIND_*`) so nulling a freed view always writes a matching typed null SRD (`null_by_kind`), deferring shader-visible null writes while GPU lists are in flight (`flush_deferred_nulls`).
   - `crates/victory-gpu/src/host.rs` & `resource.rs`: fence-gated scratch chunk retirement (`retire`), **82% WDDM Shared GPU (`NON_LOCAL`) cap**, emergency commit reclamation (`KLBF_EMERGENCY_RECLAIM=1`), configurable `VICTORY_WINDOW_IDLE_MS`, and an OOM circuit breaker after 32 consecutive `E_OUTOFMEMORY` failures (`VICTORY_OOM_ABORT=1`).
   - `crates/victory-gpu/src/port.rs`, `placement.rs`, `plaincopy.rs`, `shadow.rs`, `inplace.rs`: zero-copy 32-bit constant buffer heap via `OpenExistingHeapFromFileMapping` (`VICTORY_PORT_CONSTANTS=1`), dedicated VRAM buffer reservation (`VICTORY_CARD_BUFFERS_MIN_KB=64`), and section write/view tracking.

3. **True sRGB Materials, 12-bit Octahedral Normals & Spatial HDR Compositor:**
   - `crates/victory-gpu/src/host/display.rs` & `compositor.hlsl`: writable `R9G9B9E5` → `RGBA16_FLOAT` promotion, GPU log-average auto-exposure + ACES Filmic curve, sRGB material decoding + 2×12-bit octahedral normal maps (`VICTORY_MATERIAL_LIGHT=coverage`), and HDR-tinted hemisphere lighting.
   - `crates/victory-gpu/src/draw.rs` & `resource.rs`: deduplicated priority promotion of G-buffer material textures across all opaque draws (`VICTORY_ALL_SURFACE_TEXTURES=1`, `VICTORY_WORLD_TEXTURES=1`), extended atlas bake budget (`VICTORY_BAKE_TEXTURES_MS=1200`), and split mip side caps for color/albedo (`VICTORY_BC_MAX_SIDE=1024`) vs. `BC4/BC5` normal/mask maps (`VICTORY_BC_MAX_SIDE_AUX=512`).

### Measured Baseline on RX 580 8 GB + Xeon E5-2666 v3 + 16 GB RAM
- **SM 6.5 Coverage:** `25,005` cached shaders, `13,475` VS+PS PSOs, `2,728` Compute PSOs, and `1,028+` live emulated Mesh PSOs with `0` GS signature refusals.
- **Live 3D Scene Performance:** **`311–376 ms` median (`2.66–3.21 FPS`)**, **peaks of `121–139 ms` (`7.2–8.2 FPS`)**, and **`0` GPU TDRs**.
- **Where Frame Time Goes Today:**
  - **GPU (`on_gpu`):** only **`43–76 ms`** on stabilized frames (the RX 580 itself already has headroom for **13–23 FPS**!).
  - **CPU `copying back` (merging GPU shader writes back to title memory):** **`150–210 ms/frame`** — **#1 FPS bottleneck**.
  - **CPU `preparing: copies` (syncing title memory → GPU):** **`80–140 ms/frame`** — **#2 FPS & RAM bottleneck**.

---

## 3. Prioritized Contributor Roadmap (`P0` to `P5`)

### P0 — Parallelize CPU `copying back` (`150–210 ms` → target `< 40 ms`) on Xeon & Ryzen 5
- **Files:** `crates/victory-gpu/src/host.rs` (`relay_hand_back` / `hand_back`) and `crates/victory-gpu/src/shadow.rs`.
- **Action items:**
  1. Parallelize dirty-slice merging across a dedicated 4-thread worker pool using 32-byte / dword-aligned comparisons and a per-4 KiB page dirty bitmap instead of single-threaded byte scanning.
  2. Dispatch `Step::Fill` and eligible internal buffer copies directly on the GPU command queue without forcing synchronous `settle` of in-flight submissions.

### P1 — Fence-Retained Zero-Copy Aliasing & Shadow Window Reduction on 16 GB RAM
- **Files:** `crates/victory-gpu/src/inplace.rs`, `crates/victory-gpu/src/shadow.rs`, and `crates/victory-gpu/src/watch.rs`.
- **Action items:**
  1. Complete fence-retained mapped section views in `inplace.rs` (bounded by a MiB budget) when the title remaps physical pages, eliminating intermediate CPU shadow copies.
  2. Replace exclusive write-watch mutexes with shared `RwLock` coordination between title page faults and submission refreshes to cut lock contention on 6–10 core CPUs.
  3. Allow SM 6.5 descriptor tables to reference constant buffers directly inside the 32-bit zero-copy `port.rs` heap.

### P2 — On-Demand 2D Sparse Textures (`TiledResourcesTier = 2`) for 4 GB / 6 GB / 8 GB GPUs
- **Files:** `crates/victory-gpu/src/resource.rs`, `crates/victory-gpu/src/texture.rs`, and `crates/victory-gpu/src/descriptor/host.rs`.
- **Why it matters:** Polaris (`RX 470/480/570/580/590`) and Pascal/Turing (`GTX 1060/1660`) natively support `TiledResourcesTier >= 2`!
- **Action items:** Back eligible placed 2D textures (`>= 1 MiB`) with `CreateReservedResource` and map 64 KiB tiles (`UpdateTileMappings`) strictly for mip levels currently resident in title memory — saving **2.2–3.0 GB of VRAM** while preserving full close-up sharpness.

### P3 — Native Deferred HDR Lighting Chain & `Placed` UAV Mirrors
- **Files:** `crates/victory-gpu/src/descriptor/host.rs`, `crates/victory-gpu/src/ambient.rs`, and `crates/victory-shader/src/emit/lower.rs`.
- **Action items:**
  1. Mirror `View::Placed(true, resource, desc)` for 2D/3D `ALLOW_UNORDERED_ACCESS` textures to resolve `placed unordered texture view not mirrored dimension=3` in intermediate lighting/post passes.
  2. Support the remaining unlowered compute shaders (`ceb5eb68cd99cb07`: descriptor address/format read as plain data; `926c46bab3b86bd6`: cross-block lane-mask value).
  3. Upgrade `ambient.rs` with 64×36 screen-space visible radiance sampling + 1st-order spherical harmonics for richer indoor/night bounce lighting without hardware Ray Tracing.

### P4 — Unaligned CBV / Structured Buffer Views & D3D12 Polish
- **Files:** `crates/victory-gpu/src/descriptor/host.rs` and `crates/victory-gpu/src/draw.rs`.
- **Action items:**
  1. Stage or realign CBVs whose console address is not 256-byte aligned (`constant buffer not 256-byte aligned`).
  2. Handle structured buffer views whose shadow-buffer byte offset is not an exact multiple of `StructureByteStride` (`stride = 12` / `32`).
  3. Unbind stale 720p/540p DSVs when a post-upscale `1920x1080` pass disables depth test, depth write, and stencil (silencing `D3D12 id=728/615`).

### P5 — Community Hardware Presets & Low-Spec Matrix
- Curate and validate ready-to-run community presets for:
  - **8 GB Polaris / Pascal** (RX 570/580/590, GTX 1070/1660)
  - **4 GB / 6 GB Ultra-Low Mode** (GTX 1060 6 GB, GTX 1650, RX 5500 XT 4 GB)
  - **8 GB RDNA 1** (RX 5600 XT / 5700 / 5700 XT)
  - **Budget 6–10 Core CPUs + 16 GB RAM** (Ryzen 5 3600 / 5500, i5-10400F, Xeon E5 v3/v4 kits)

---

<a id="portugues"></a>

## 🇧🇷 Português — Guia Técnico de Continuidade e Contribuição

Este documento consolida a arquitetura atual do **VI-Legacy**, as otimizações já validadas em hardware real (**Radeon RX 580 8 GB + Xeon E5-2666 v3 + 16 GB de RAM**), os gargalos medidos de tempo de quadro e o roteiro técnico priorizado (`P0` a `P5`) para colaboradores.

### Resumo dos Gargalos Atuais na RX 580 + Xeon + 16 GB RAM
- **GPU (`on_gpu`):** apenas **`43–76 ms`** nos trechos estabilizados (margem real para **13 a 23 FPS** na RX 580!).
- **CPU `copying back` (`P0`):** **`150–210 ms/quadro`** no retorno de escritas da GPU para a memória do título em thread única — **gargalo nº 1 de FPS**.
- **CPU `preparing: copies` (`P1`):** **`80–140 ms/quadro`** na sincronização título → GPU — **gargalo nº 2 de FPS e RAM**.

### Como identificar os buffers de retorno

Uma amostra local de 29/11 registrou 2,7 FPS e 373,2 ms/quadro. O runtime buscou 35,4 MB/quadro na VRAM e mediu 185,4 ms/quadro nas buscas, incluindo a espera pela GPU. O contador geral de retorno marcou 215,9 ms/quadro. Essas medições se sobrepõem porque a thread de retorno trabalha em paralelo com a de submissão.

```powershell
cargo build --profile diag --features diagnostics --locked -p victory
$env:VICTORY_READBACK_MAP = "1"
.\target\diag\victory.exe run "D:\victory-data\game\<title_executable>" --execute --preset low
```

Procure por `readback map` no log. A cada intervalo, aparecem até oito faixas por operação em ordem de volume. Os endereços só têm significado na execução que gerou o log.

| Operação | O que os bytes representam |
| --- | --- |
| `RelayFetch` / `CardFetch` | Dados buscados para sincronizar um buffer de VRAM, pela thread de retorno ou pelo caminho síncrono. `id` identifica a cópia do buffer, `range` cobre o buffer inteiro e `landed_bytes/frame` conta os trechos escritos na memória do jogo. |
| `TextureReadback` | Cópia de textura para buffer solicitada pelo título e entregue após a conclusão da GPU. O volume conta os bytes úteis das linhas e a faixa inclui o espaçamento entre elas. |
| `WaitValue` | Leitura confirmada de 4 ou 8 bytes pelo runtime para avaliar uma espera da fila. Consultas repetidas contam a cada leitura. |
| `CopySource`, `UploadSource`, `TextureSource` | Parte da origem do primeiro comando bloqueado que coincide com escritas pendentes da GPU. O volume mede sobreposição. |
| `CopyDestination` | Parte do destino que precisa aguardar uma escrita anterior. Essa espera preserva a ordem das escritas. |

Para ver quem lê o que a GPU devolveu, ligue também `VICTORY_READBACK_TOUCH=1` (só em rodadas de medição). Depois de cada `RelayFetch` / `CardFetch` que altera a memória do jogo, as páginas de 4 KiB recebem `PAGE_GUARD`, e o primeiro acesso é registrado:

| Linha | Significado |
| --- | --- |
| `readback touch id=… armed_pages/frame title_touched_pages/frame runtime_touched_pages/frame lost_pages/frame` | Páginas armadas por cópia (`id` igual ao do `RelayFetch`), quantas o código do jogo tocou primeiro, quantas as cópias do próprio runtime (`plaincopy`) leram, e quantas perderam a guarda por outra proteção ou remapeamento. Depois de uma leitura do runtime a guarda é rearmada, para não esconder uma leitura posterior do jogo. |
| `readback toucher by=title\|runtime code=<módulo>+<offset> via=<chamadores>` | Instrução que tocou e até cinco chamadores. Na imagem do título o offset é a RVA, candidata a hook nativo. No runtime, resolva os offsets de `victory.exe` com o `victory.pdb` da mesma build. |

Uma cópia com páginas armadas, nenhum toque do título e poucas perdidas ao longo de 60–90 s é candidata a ficar só na VRAM. Leituras do kernel não geram toque, e o mapa aumenta o tempo de quadro.

#### Resultado da medição de 29/11 (`--preset low`, 90 s de cena, RX 580)

Rodada com mapa e trace ligados: 1,8 FPS (o trace custa FPS), 5.900 draws/quadro, sem TDR. As buscas na VRAM somaram cerca de 28 MB/quadro, em dez cópias que respondem por quase todo o volume. Nenhuma delas foi tocada pelo código do jogo em 18 intervalos. Os toques do jogo ficaram em cópias pequenas, fora dessa lista.

| Grupo | Cópias (tamanho do buffer) | Busca/quadro | O que acontece hoje |
| --- | --- | --- | --- |
| A — só GPU | 50 MiB, 25 MiB, 12 MiB, 1,2 MiB, 1 MiB | ~14 MB | Nem o jogo nem o runtime leem. De 1 a 9% das páginas perdem a guarda, então ainda pode existir leitura não vista. |
| B — ida e volta | 45 MiB, 5,2 MiB, 8 MiB, 1,5 MiB, 0,64 MiB | ~11 MB | O jogo não lê. O runtime relê o que acabou de receber: `Shadow::update` → `update_free` (refresh para a GPU, em `Batch::update_parts`), `Shadow::card_merge_relay` (merge seguinte) e `Shadow::merge_under_writes` (`stale_under_flights` no `submit`). |

O grupo B indica que o próprio merge do retorno suja as páginas no write-watch, e o refresh seguinte as lê de novo para enviá-las à GPU de onde vieram. Corrigir isso reduz `copying back` e `preparing: copies` ao mesmo tempo.

#### Correção do grupo B: `VICTORY_RELAY_LANDED_CLEAN=1` (opcional, desligada por padrão)

Depois do merge do retorno, as páginas inteiras de 64 KiB que ficaram iguais na memória do jogo e no lado da CPU da cópia são escritas juntas. Logo em seguida, ainda sob o lock da cópia e do journal, o runtime pergunta ao write-watch uma vez e marca essas páginas como já copiadas **só para essa cópia**. Cópias sobrepostas continuam vendo a escrita, e uma escrita do jogo depois disso continua sendo vista. Páginas parciais ou com bytes que o jogo escreveu fora da área da GPU seguem o refresh normal. A linha `relay landed clean per frame` mostra o volume e o custo.

Medição de 29/11 na mesma cena (4.400–4.700 draws, intervalos estáveis, mesmo binário):

| | FPS | ms/quadro | Cópias CPU→GPU | `copying back` |
| --- | --- | --- | --- | --- |
| Desligada | 2,9 | 345 | 76 ms / 67,9 MB | 237 ms |
| Ligada | 3,4 | 293 | 63 ms / 60,1 MB | 190 ms |

O corte de ~8 MB/quadro (10 MB/quadro de páginas tiradas do refresh) se repetiu em todas as rodadas. O ganho de tempo está dentro do ruído entre rodadas, que chega a ~35 ms: outra rodada desligada, de manhã, marcou 308 ms. Uma primeira versão, com uma pergunta ao kernel por pedaço de 64 KiB, gastava 11,7 ms/quadro e anulava o ganho. A versão atual faz uma pergunta por cópia. Antes de ligar por padrão, faltam mais rodadas comparáveis e uma checagem visual.

Uma rodada cobre uma cena. Uma cópia lida raramente, por exemplo ao salvar ou trocar de área, pode não aparecer. Por isso o corte não deve ser um "nunca buscar": o retorno passa a ser sob demanda. A cópia fica na VRAM, a página do jogo fica guardada, e um toque do jogo dispara a busca antes de liberar o acesso.

Compare endereços das dependências com os buffers mais buscados na mesma execução. O mapa observa os comandos que passam pelo runtime. Leituras diretas do código x86-64 do jogo ficam fora dessa observação, de modo que um buffer sem dependência registrada ainda pode precisar de sincronização. Compare FPS em rodadas separadas com o mapa desligado.

Na rodada de quatro minutos de 29/11 com o perfil `low` e o mapa ativo, os três últimos relatórios da cena 3D marcaram 3,2, 3,1 e 3,0 FPS, com cerca de 4.600 desenhos por quadro. No relatório de 3,1 FPS, o runtime buscou em média 12,03 MB/quadro em um buffer de 50 MiB e 8,67 MB/quadro em outro de 45 MiB. As quatro faixas de `TextureReadback` registraram juntas 96 bytes/quadro. Esses dois buffers são os primeiros candidatos a rastrear até seus consumidores na engine. A rodada usou uma cópia local dos saves e terminou pelo limite de tempo do lançador.

### Prioridades Abertas (`P0` a `P5`)
- **P0 (`host.rs`, `shadow.rs`):** paralelizar o merge de `copying back` em 4 threads com blocos de 32 bytes e despachar `Step::Fill` sem `settle` síncrono.
- **P1 (`inplace.rs`, `watch.rs`, `port.rs`):** retenção por fence das vistas mapeadas em remapeamentos físicos, `RwLock` nas guardas de escrita e constantes diretas via heap 32-bit zero-copy no SM 6.5.
- **P2 (`resource.rs`, `texture.rs`):** texturas esparsas 2D sob demanda (`TiledResourcesTier = 2` via `CreateReservedResource` + `UpdateTileMappings`) para economizar **2,2 a 3,0 GB de VRAM** em placas de 4 GB / 6 GB / 8 GB.
- **P3 (`descriptor/host.rs`, `ambient.rs`, `lower.rs`):** espelhamento de `View::Placed` UAV 2D/3D, suporte aos últimos compute shaders pendentes (`ceb5eb68cd99cb07`, `926c46bab3b86bd6`) e bounce indireto 64×36 em `ambient.rs`.
- **P4 (`descriptor/host.rs`, `draw.rs`):** realinhamento de CBVs fora de 256 bytes, views estruturadas desalinhadas e desvínculo de DSV residual pós-upscale.
- **P5:** presets validados pela comunidade para GPUs de 4 GB / 6 GB / 8 GB + kits Xeon e Ryzen 5 5500 com 16 GB de RAM.

> **Lembrete antes de abrir um PR:** nunca inclua nomes internos de shaders/arquivos, binários ou screenshots do jogo (`docs/asset-policy.md`), e valide sempre com `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --workspace --locked` e `cargo xtask policy`.
