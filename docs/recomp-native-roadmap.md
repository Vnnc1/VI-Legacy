# `recomp-native` — Multi-AI Architecture & Handoff Guide (Low-Spec PC Port)

> 🇺🇸 **English** | [🇧🇷 **Português abaixo**](#portugues)

This brief is the shared handoff document for **branch `recomp-native`** across AI coding agents (Claude, Codex, Gemini) and human contributors. Keep it concise, factual, and updated after each milestone while strictly obeying [`docs/asset-policy.md`](asset-policy.md) (never commit game strings, shader names, dumps, or screenshots — only BLAKE3/FNV-1a hashes, RVAs, and short byte-pattern verification signatures).

---

## 1. Strategic Goal of `recomp-native`

The title's CPU code is **already native Windows x86-64** (`victory-loader`). On our reference low-spec rig (**Radeon RX 580 8 GB + Xeon E5-2666 v3 + 16 GB RAM**), the GPU itself spends **`45–65 ms/frame` (`15–22 FPS`)**, while **`~250 ms/frame`** is lost in blind unified-memory synchronization (`copying back` + `preparing: copies`).

Instead of emulating a console blindly with 40+ manual env vars, **`recomp-native`** transitions **VI-Legacy** into a **Low-Spec Native PC Recomp / Engine-Hooked Layer** targeting **20–30 FPS on 8 GB VRAM + 16 GB RAM PCs**:
1. **Single-flag Low-Spec Presets (`--preset potato|low|balanced`)** patching internal render scale (`360p` / `480p` / `540p`) + native 1-pass TAA upscaler (`kind 6`).
2. **Eliminate Blind GPU→CPU Readbacks (`copying back` `180 ms` → `< 10 ms`)** via static per-descriptor UAV write proofs + runtime readback mapping & engine readback hooks.
3. **Eliminate Blind CPU→GPU Page Scans (`preparing: copies` `95 ms` → `< 15 ms`)** via direct `XMem` / buffer-creation hooks and fence-retained section aliasing.
4. **Offline `build-pc` Pre-Baker (Planned)** to pre-compile simplified SM 6.5 shaders and pre-transcode `BCPack` textures to low-spec PC `BC1/BC7` caches.

---

## 2. Mapped Build Identity & Verified RVAs (`crates/victory-game/src/lib.rs`)

- **`SERIES_BUILD_BLAKE3`:** `b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93`
- **Verified Hook / Patch Sites (`SERIES_BUILD.offsets`):**
  - `0x007E_93F0` (`upscaler_picker_rva`, len `62`): Upscaler selector (`6` = native 1-pass TAA + color grading + exposure; `7` = 11-pass FSR). Patched in `apps/victory/src/run/render_scale.rs` and idempotently in `crates/victory-loader/src/upscaler.rs`.
  - `0x028F_1E78` (`series_s_render_scale_rva`, inside `0x028F_1E70..0x028F_1E9D`): Writes `[rcx + 0x90] = <f32>` internal scene scale relative to `1080p` (`0.3333` = `360p`, `0.4000` = `432p`, `0.4444` = `480p`, `0.5000` = `540p`, `0.6667` = `720p`). Neighboring quality preset initializer spans `0x028F_1EA0..0x028F_3D1C` (`7,804` bytes — candidate for LOD / shadow / crowd CVar mapping!).
  - `0x0221_5AB8` (`watchdog_loop_rva`): 30s hang watchdog exit branch (`crates/victory-loader/src/watchdog.rs`).
  - `0x04FB_0BD7` / `0x04FB_0C00` (`wait_monitor_rva` / `wait_mwait_rva`): Zen 2 `monitorx`/`mwaitx` spin-wait hints (`apps/victory/src/run/wait_hints.rs`).

---

## 3. What Is Already Implemented on `recomp-native` (Phase 1)

- **Native CLI Quality Presets (`--preset potato|low|balanced` or `VICTORY_PRESET`):**
  - Implemented in `crates/victory-game/src/preset.rs` + `apps/victory/src/preset.rs` + `apps/victory/src/run/render_scale.rs`.
  - Automatically selects `--console series-s`, patches native 1-pass TAA (`VICTORY_UPSCALER=6`, `VICTORY_SPATIAL_SCENE_PS=off`), sets internal scene height (`360p` / `480p` / `540p`), enables SM 6.5 mesh emulation + Xeon portable waits + `VICTORY_INDIRECT_WINDOW=1` + `VICTORY_EXACT_UAV_WRITES=1` + 8 GB VRAM / 16 GB RAM caps.
  - One-command launch: `victory.exe run <title.exe> --execute --preset potato` (or `--preset low`).
- **Static Per-Descriptor UAV Write Pruning (`VICTORY_EXACT_UAV_WRITES=1`, default ON):**
  - `crates/victory-shader/src/resource.rs` (`written_uavs` / `WrittenUavs`) + `crates/victory-gpu/src/pipeline.rs` + `crates/victory-gpu/src/draw.rs`.
  - Previously, if a shader wrote to *any* single UAV, `STORES` marked *every* UAV in all bound descriptor tables for snapshot + PCIe readback + CPU diffing (including read-only 174 MB world buffers). Now only `(slot, table_offset_dwords)` and root UAVs proven to receive stores/atomics call `Shadow::gpu_writes` (conservatively falling back to `None` on dynamic/bindless/pointer-escaped stores). Does **not** invalidate existing VSH2 disk shader caches.
- **Readback Telemetry & Size Cap (`VICTORY_READBACK_MAP=1` & `VICTORY_READBACK_MAX_KB=<kb>`):**
  - `crates/victory-gpu/src/copystat/readback.rs` ranks the heaviest GPU-to-CPU readback and blocking ranges per frame (`VICTORY_READBACK_MAP=1` in `--profile diag --features diagnostics`).
  - `crates/victory-gpu/src/shadow.rs` (`VICTORY_READBACK_MAX_KB`) lets tests cap CPU readback to small CPU-consumed feedback/query buffers while leaving multi-megabyte GPU→GPU producer-consumer UAVs on the card.

---

## 4. Prioritized Next Steps for Any AI / Contributor on `recomp-native`

### Next Step 1 (P0 — Biggest FPS Unlock): Run `VICTORY_READBACK_MAP=1` & Whitelist True CPU Readbacks
1. Run 60–90s of scene rendering with `--profile diag --features diagnostics --preset low` and `VICTORY_READBACK_MAP=1`.
2. Match the busiest `RelayFetch` buffers against `TextureReadback` destinations and overlapping source or destination dependencies in the same run. Direct CPU loads from title code require a separate trace before any copy can be omitted: add `VICTORY_READBACK_TOUCH=1` (`crates/victory-gpu/src/copystat/touch.rs`), which guards landed pages and logs the first toucher per copy as `module+offset` (title RVA for the unlisted image). The counters and their units are described in the [RX 580 guide](proximos-passos-rx580.md#como-identificar-os-buffers-de-retorno).
3. Keep GPU→GPU UAVs resident in `DEFAULT` VRAM without CPU `copying back` unless CPU page-guard (`watch.rs`) or `WaitOnAddress` touches them! Target: drop `copying back` from `150+ ms` to `< 10 ms`.
4. **Measured 2026-11-29** (`--preset low`, 90 s scene, details in the [RX 580 guide](proximos-passos-rx580.md#resultado-da-medição-de-2911---preset-low-90-s-de-cena-rx-580)): ~28 MB/frame of relay fetches, and the ten heaviest copies had zero first touches by title code. Group A (~14 MB/frame) is read by nobody. Group B (~11 MB/frame) is re-read only by the runtime: `Shadow::update_free` refreshes push the merged bytes back to the card, and `card_merge_relay` / `merge_under_writes` re-read them for the next merge.
5. **Next:** (a) keep merge-landed pages out of the next refresh when the title has not written them since the merge (group B); (b) on-demand readback for group A: leave the copy on the card, guard its title pages, and fetch on the first title touch before letting the access run.
6. **(a) implemented, opt-in** (`VICTORY_RELAY_LANDED_CLEAN=1`, `Shadow::card_merge_relay_run` + `watch::landed`): a copy's relay pieces merge under one hold of its lock; whole pages left identical in title memory and on the CPU side are written together and asked about once under the journal lock, then count as copied for that copy only. Measured on the same scene and binary: CPU→GPU copies 67.9 → 60.1 MB/frame and 345 → 293 ms/frame. The byte cut repeats across runs; the time gain is within run-to-run noise (~35 ms). Keep it opt-in until more comparable runs and a visual check.

### Visual audit of the opening cutscene (2026-11-29)
A clean 15-minute run was recorded and checked against its log; see [analise-cutscene-rx580.md](analise-cutscene-rx580.md). The worst findings:
- A ~42 s submission stall, then a device loss, when the cutscene ends.
- Texture corruption from bindless textures the title fills after upload: 39k re-uploads, and the rechecks stop at 400 frames.
- Missing textures from the bindless budget, which runs out at ~2 min.
- Exploded clothing geometry. The suspects are the 3 compute shaders that do not translate.
- Flat lighting: GI probes are off, and RT draws are dropped.
- Device methods `0x1c8`/`0x218` are unimplemented.
- Texture fixes, both opt-in and measured on 2026-11-29:
  - `VICTORY_HEAP_GUARD=1` guards bindless texture memory, so late title writes re-upload the texture. Stale-texture rechecks drop from 39,001 to 2,171.
  - `VICTORY_RAM_GATE=local` stops the RAM reserve from refusing VRAM textures while local VRAM is under 85% of budget. Texture refusals drop from 131,989 to 0, with no extra paging.
  - Faces looked clean with both switches on. A repeatable close-up scene is still needed before either becomes a default.

### Next Step 2 (P1 — Low-Spec Engine LOD, Shadow & Crowd Hooks in `0x028F_1EA0..0x028F_3D1C`)
1. Analyze the quality preset initializer function `0x028F_1EA0..0x028F_3D1C` on the local executable (never committing disassembly or strings to git — only verified RVA + byte-signature + numeric float/int overrides in `victory-game`).
2. Identify float/int fields controlling **LOD distance bias**, **shadow cascade resolution/count**, **pedestrian/vehicle density**, and **volumetric/post quality**, wiring them into `QualityPreset::Potato` and `QualityPreset::Low` to cut draw count (`~5,000` → `< 2,200` draws/frame).

### Next Step 3 (P1 — Fix Wave64 Occlusion Pyramid Reduction in `victory-shader`)
1. `VICTORY_OCCLUSION_OFF=1` skips shaders `422b8982321f5205` and `82849f7a614208eb` (`crates/victory-gpu/src/pipeline.rs`) because cross-lane depth reduction produces overly near values in some frames, over-culling visible meshes.
2. Fix the exact wave64 min/max reduction lowering in `victory-shader` so hardware occlusion culling stays ON accurately — reducing GPU overdraw by 30–50% in dense scenes!

### Next Step 4 (P2 — Offline `victory build-pc` Cache & `TiledResourcesTier = 2`)
1. Add `victory build-pc --preset low` subcommand to pre-translate all SM 6.5 shaders + emulated mesh pairs into a single warm cache and optionally pre-transcode `BCPack` mip tails.
2. Implement `CreateReservedResource` + `UpdateTileMappings` (`TiledResourcesTier = 2` on RX 580 / Pascal) in `crates/victory-gpu/src/resource.rs` to save 2–3 GB VRAM.

---

<a id="portugues"></a>

## 🇧🇷 Português — Resumo de Continuidade (`recomp-native`)

- **O que já está pronto nesta branch:**
  1. **Presets nativos de 1 comando (`--preset potato`, `--preset low`, `--preset balanced`)**: configuram automaticamente `--console series-s`, upscaler TAA nativo de 1 passe (`kind 6`), escala interna reduzida (`360p` no `potato`, `480p` no `low`, `540p` no `balanced` → saída `720p`) e todas as otimizações SM 6.5 / Xeon / 16 GB RAM sem precisar de `.cmd` gigante.
  2. **Poda estática exata de UAVs (`VICTORY_EXACT_UAV_WRITES=1`)**: `victory-shader` agora prova quais slots exatos de tabela UAV realmente sofrem escrita (`store`/`atomic`), evitando snapshot e `copying back` de buffers enormes apenas lidos.
  3. **Mapeador e filtro de readback (`VICTORY_READBACK_MAP=1` e `VICTORY_READBACK_MAX_KB`)**: prontos para identificar e cortar o tráfego GPU→CPU desnecessário.
- **Próximos passos imediatos para continuar (qualquer IA):**
  1. Rodar `VICTORY_READBACK_MAP=1` com `--preset low` para relacionar as buscas na VRAM aos pedidos explícitos e às dependências observadas. Verificar separadamente os acessos diretos da CPU antes de eliminar qualquer cópia.
  2. Mapear os multiplicadores de **LOD, sombras e densidade** na função `0x028F_1EA0..0x028F_3D1C` para reduzir a contagem de draws na RX 580.
  3. Corrigir a redução wave64 da pirâmide de oclusão (`422b8982321f5205`, `82849f7a614208eb`) para ganhar culling grátis sem sumir geometria.
