# VI-Legacy

![Licença](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)
![Plataforma](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D6)
![Gráficos](https://img.shields.io/badge/Direct3D%2012-Shader%20Model%206.5%2B-ED1C24)
![Alvo](https://img.shields.io/badge/hardware-RX%20580%20%7C%20Xeon%20%7C%20Ryzen%205%205500%20%7C%2016GB%20RAM-success)
![Linguagem](https://img.shields.io/badge/language-Rust-DEA584)

> 🇧🇷 **Português** | [🇺🇸 **English below**](#english)

Camada nativa de compatibilidade e tradução em Windows para executar **um título Xbox Series X|S** diretamente em **placas de vídeo antigas (Shader Model 6.5, sem Mesh Shaders e sem Ray Tracing)** e **PCs de entrada / intermediários da geração 2017–2022** — como **Radeon RX 580 8 GB**, **kits Xeon X99**, **Ryzen 5 5500 / 3600** e máquinas com **16 GB de RAM**.

Enquanto a maioria dos esforços foca em GPUs modernas de última geração (SM 6.6+, Mesh Shaders nativos, 16 GB de VRAM e 32–64 GB de RAM), o **VI-Legacy** nasce com uma missão clara e aberta à comunidade: **provar até onde conseguimos levar o hardware acessível que a maioria das pessoas realmente tem em casa**, substituindo recursos exclusivos de última geração por emulação em software/compute, geometria inteligente e gerenciamento agressivo de VRAM e RAM.

> **Aviso Legal e Política Estrita de Arquivos ([docs/asset-policy.md](docs/asset-policy.md)):**
> **Este repositório não contém, não aceita e não distribui nenhum arquivo, código, shader, textura, captura ou dado derivado de qualquer jogo.** Todo o processamento ocorre localmente na máquina do usuário a partir da sua própria cópia legalmente obtida. A política é auditada automaticamente por `cargo xtask policy`.

---

## Por que o VI-Legacy existe?

Títulos nativos de Xbox Series X|S assumem uma APU RDNA 2 unificada com **16 GB/10 GB compartilhados**, **Mesh Shaders obrigatórios**, **Ray Tracing de hardware**, **heaps bindless SM 6.6**, **`SV_Barycentrics` nativo** e instruções de CPU **AMD Zen 2 (`CLZERO`, `MONITORX`, `MWAITX`, `SSE4A`)**.

Em um PC popular de 2018–2022 (ex.: **RX 580 + Kit Xeon E5 v3/v4 ou Ryzen 5 5500 + 16 GB de RAM**), o jogo simplesmente não abriria por seis barreiras de hardware:

| Barreira do Console | Limite no Hardware Legacy (Polaris / Pascal / Xeon / 16 GB) | Como o **VI-Legacy** Resolve |
| :--- | :--- | :--- |
| **Mesh Shaders (`ms_6_6`)** | Inexistente em RX 400/500, RX 5000 (RDNA 1) e GTX 1000 | Emulação em 2 estágios (`cs_6_5` compute pre-pass + `vs_6_5` passthrough indexado) com cache persistente em disco (`crates/victory-shader/src/emit/mesh_emul.rs`) |
| **`SV_Barycentrics`** | `BarycentricsSupported = FALSE` na RX 580 / Polaris | Estágio de Geometry Shader gerado (`gs_6_5`, `emit/triangle.rs`) fornecendo pesos baricêntricos exatos e atributos flat por vértice (**zero aproximações** nos pipelines suportados) |
| **Bindless SM 6.6 (`ResourceDescriptorHeap`)** | Polaris no Windows 10 trava no **Shader Model 6.5** | Rebaixamento automático de root signatures e acessos ao heap para tabelas de descritores SM 6.5 + ordenação determinística de static samplers (`sampler_order.rs`) |
| **Atômicas 64-bit em Imagem & `RGB9E5` RTV** | Sem atômica tipada 64-bit no SM 6.5; `R9G9B9E5` recusado como RTV | Emulação em `R32G32_UINT` (`VICTORY_SM65_IMAGE_ATOMIC64=1`) e promoção transparente de alvos graváveis `RGB9E5` para `RGBA16_FLOAT` |
| **Instruções Zen 2 (`CLZERO`, `SSE4A`, `MWAITX`)** | Ausentes em **Intel Xeon Haswell/Broadwell-EP** e Core mais antigos | Decodificação e emulação transparente de `CLZERO`, `CLWB`, `MONITORX`, `MWAITX`, `INSERTQ` e `EXTRQ` (`crates/victory-loader/src/console_insn.rs`) |
| **8 GB VRAM + 16 GB RAM Física** | Estouro de VRAM/pagefile congela o Windows (`dwm.exe`) | Teto de 82% na GPU compartilhada WDDM (`NON_LOCAL`), heap zero-copy de constantes (`port.rs`), teto seletivo de mips `BC1..BC7`/`BC4..BC5`, `retire` seguro em voo e disjuntor anti-congelamento (`VICTORY_OOM_ABORT=1`) |

---

## Status Atual em Hardware Real (Novembro/2026)

### Máquina de Referência Legacy
- **GPU:** AMD Radeon RX 580 2048SP **8 GB GDDR5** (Polaris / GCN4 — Shader Model **6.5**, Wave64, **sem** Mesh Shaders, **sem** Ray Tracing, **sem** `SV_Barycentrics`)
- **CPU:** Intel **Xeon E5-2666 v3** (X99 Haswell-EP, 10C/20T) *(arquitetura alvo equivalente a kits Xeon e setups com Ryzen 5 3600 / 5500 e Core i5-10400F)*
- **Memória & SO:** **16 GB RAM** (~15,85 GiB utilizáveis + arquivo de paginação em SSD) · **Windows 10 22H2 (build 19045)**

| Etapa de Execução | Estado na RX 580 8 GB + Xeon + 16 GB RAM |
| :--- | :--- |
| **Boot, configuração inicial, menus e legendas PT-BR** | ✅ Funcional a **30 FPS** |
| **Vídeos de abertura e decodificação de áudio (Opus / XMA2)** | ✅ Funcional |
| **Seletor de perfil e salvamento local persistente** | ✅ Funcional |
| **Tradução offline + validação DXIL SM 6.5 (`26.599` containers)** | ✅ **`25.005` shaders em cache**, **`13.475` PSOs VS+PS** e **`2.728` PSOs Compute** aceitos pelo driver AMD |
| **Emulação de Mesh Shaders + Baricêntricas Exatas ao vivo** | ✅ **`1.028+` PSOs de malha emulados** em cena sem recusas de assinatura (`0` aproximações baricêntricas) |
| **Mundo 3D e abertura (cutscenes e transição em tempo real)** | 🟡 **Renderizando ao vivo na RX 580** (`~2,7–3,2 FPS` sustentados, **picos de `7,2–8,2 FPS`**, **`0` TDR / `0` crashes** em baterias contínuas) — iluminação nativa, streaming esparso e otimização de CPU em evolução ativa |

---

## Principais Frentes Técnicas Implementadas

1. **Emulador de Mesh Shaders em SM 6.5 (`crates/victory-shader/src/emit/mesh_emul.rs` & `crates/victory-gpu/src/mesh_emul.rs`):**
   - Converte shaders `HwStage::Ms` em um par `cs_6_5` + `vs_6_5` alimentado por buffers UAV internos (`SLOT_MESH_CTRL`, `SLOT_MESH_VTX`, `SLOT_MESH_IDX`) com cache atômico em disco (`VICTORY_MESH_PROGRAM_CACHE=1`).
2. **Baricêntricas Exatas via Geometry Shader (`crates/victory-shader/src/emit/triangle.rs`):**
   - Elimina o aspecto facetado ("chapado") em rostos, veículos e superfícies em placas sem `SV_Barycentrics`, realocando registradores do sistema (`SV_Position`) sem colidir com entradas geradas.
3. **Proteção Anti-TDR para Drivers GCN4 / RDNA 1 (`crates/victory-gpu/src/descriptor/host.rs` & `host.rs`):**
   - Cada slot do view heap preserva sua classe (`KIND_*`: Buffer SRV/UAV, CBV, Textura 1D/2D/3D SRV/UAV) ao ser anulado (`null_by_kind`), adiando limpezas visíveis por shader enquanto há command lists em voo (`flush_deferred_nulls`) e aposentando blocos de scratch via fence (`retire`).
4. **Compositor Espacial HDR, sRGB Real + Normais Octaedrais de 12 bits (`crates/victory-gpu/src/host/display.rs` & `ambient.rs`):**
   - Auto-exposição logarítmica na GPU com curva ACES Filmic, decodificação sRGB fiel + normal maps de 12 bits por pixel (`VICTORY_MATERIAL_LIGHT=coverage`), promoção universal de texturas de materiais do G-buffer (`VICTORY_ALL_SURFACE_TEXTURES=1`) e correção de reflexos sem RT (`KLBF_EYES_FIX=1`).
5. **Kit de Sobrevivência para 16 GB de RAM & 8 GB de VRAM (`port.rs`, `shadow.rs`, `resource.rs`, `inplace.rs`):**
   - Mapeamento zero-copy do heap 32-bit de constantes via `OpenExistingHeapFromFileMapping` (`VICTORY_PORT_CONSTANTS=1`), reserva dedicada em VRAM para buffers críticos (`VICTORY_CARD_BUFFERS_MIN_KB=64`), teto separado de mips para cor (`1024`) vs. mapas auxiliares `BC4/BC5` (`512`), e coleta emergencial sob pressão de commit (`KLBF_EMERGENCY_RECLAIM=1`).

---

## Como Compilar e Testar no Seu PC

### Requisitos Mínimos para Testar e Contribuir
- **SO:** Windows 10 (22H2+) ou Windows 11 x64
- **GPU:** Qualquer GPU Direct3D 12 com **Shader Model 6.5+** e **6 GB–8 GB+ de VRAM** (ex.: Radeon RX 580 8 GB, RX 570 8 GB, RX 5500 XT / 5700 XT, GeForce GTX 1060 6 GB / 1070 / 1660 / RTX série 20+)
- **CPU:** x86-64 com **AVX2** (ex.: Intel Xeon E5 v3/v4, Core i5 4ª ger.+, AMD Ryzen série 1000/2000/3000/5000 como **Ryzen 5 5500**)
- **RAM:** **16 GB de RAM** *(em sistemas de 16 GB, configure **20–32 GB de arquivo de paginação / Virtual Memory em um SSD** no Windows para evitar erro de commit `1455`)*
- **Ferramentas:** Rust (`rust-toolchain.toml` — `x86_64-pc-windows-msvc`), Visual Studio 2022 C++ Build Tools, Windows SDK e `dxil.dll` / `dxc.exe`

### Passo a Passo
```powershell
# 1. Copie o arquivo de exemplo e aponte para os SEUS diretórios (sempre FORA do repositório!)
copy victory.example.toml victory.toml

# 2. Valide a configuração, os testes unitários e a política limpa do repositório
cargo run -p victory -- config
cargo test --workspace
cargo xtask policy

# 3. Compile em modo release (ou diag para telemetria detalhada)
cargo build --release --locked -p victory

# 4. (Recomendado na 1ª vez) Aqueça o cache de shaders SM 6.5 offline
.\target\release\victory.exe translate --validate --pipelines --warm-cache
```

### Preset Recomendado para GPUs de 8 GB + 16 GB de RAM (RX 580 / Xeon / Ryzen 5 5500)

Crie um arquivo `.cmd` **fora do repositório** (ex.: na sua pasta de trabalho) ajustando os caminhos iniciais:

```bat
@echo off
setlocal EnableExtensions

set "VICTORY_CONFIG=D:\victory-data\victory.toml"
set "VICTORY_DISPLAY_MODE=1280x720"
set "VICTORY_COMPOSE_HEIGHT=720"
set "VICTORY_SCENE_HEIGHT=540"
set "VICTORY_LOG=info"

rem --- Emulacao SM 6.5, Geometria, Exposicao e Materiais ---
set "VICTORY_MESH_EMUL=1"
set "VICTORY_MESH_PROGRAM_CACHE=1"
set "VICTORY_SM65_IMAGE_ATOMIC64=1"
set "VICTORY_AUTO_EXPOSURE=1"
set "VICTORY_SHARPEN=0.65"
set "VICTORY_PAD_SMALL_DSV=1"
set "VICTORY_AMBIENT_SKY=1"
set "VICTORY_AMBIENT_REFLECT=1"
set "VICTORY_OPAQUE_LIGHT=1"
set "VICTORY_MATERIAL_LIGHT=coverage"
set "KLBF_EYES_FIX=1"

rem --- Texturas, Streaming e Protecao de 8 GB VRAM + 16 GB RAM ---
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

rem --- Otimizacoes de CPU / Buffers / PSOs ---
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

"D:\victory-data\victory.exe" run "D:\victory-data\game\<executavel_do_titulo>" --execute --console series-s
```

### Controles (Fallback de Teclado sem Controle XInput)
| Teclas | Ação Equivalente |
| :--- | :--- |
| `W A S D` / `I J K L` | Analógico esquerdo / direito |
| Setas | D-Pad |
| `Enter`, `Backspace`, `X`, `Y` | A, B, X, Y |
| `Q` / `E`, `Z` / `C` | LB / RB, LT / RT |
| `F` / `H` · `Esc` / `Tab` | L3 / R3 · Menu / View |

---

## Onde Precisamos da Sua Ajuda! (Roadmap Aberto à Comunidade)

O **VI-Legacy** foi criado para ser construído a várias mãos. Veja o guia técnico detalhado em [docs/proximos-passos-rx580.md](docs/proximos-passos-rx580.md) e escolha uma frente para colaborar:

1. **Texturas Esparsas Nativas (`TiledResourcesTier = 2`) para GPUs de 4 GB / 6 GB / 8 GB:**
   - Placas antigas como a **RX 580** e a **GTX 1060** suportam `TiledResourcesTier = 2` em hardware! Alocar tiles de 64 KiB apenas para os mips realmente mapeados pelo jogo (`CreateReservedResource` + `UpdateTileMappings`) economizará **2 a 3 GB de VRAM**, permitindo texturas ainda mais nítidas sem estourar o orçamento local.
2. **Aceleração de CPU para Kits Xeon e Ryzen 5 5500 (`copying back` & `preparing`):**
   - Hoje a própria RX 580 gasta apenas `~43–76 ms` de GPU nos melhores trechos (potencial de **13–23 FPS**!), mas o barramento CPU↔GPU (`copying back` de escritas de shaders e sincronização de janelas de 4 MiB) consome `150–250 ms`. Paralelizar o merge de retorno em múltiplas threads e expandir o aliasing zero-copy com retenção por fence em `crates/victory-gpu/src/inplace.rs` trará o maior salto imediato de FPS!
3. **Iluminação HDR Nativa & Descritores `Placed` UAV:**
   - Espelhar vistas `View::Placed(true, ...)` para texturas UAV 2D/3D em `crates/victory-gpu/src/descriptor/host.rs`, destravar os últimos compute shaders pendentes (`descriptor-as-data` / `lane-mask`) e evoluir a iluminação indireta adaptativa em `crates/victory-gpu/src/ambient.rs`.
4. **Testes e Perfis em Mais Placas Antigas e PCs de 16 GB:**
   - Tem uma **RX 570 / 580 / 590**, **RX 5500 XT / 5600 XT / 5700 XT**, **GTX 1060 / 1070 / 1650 / 1660**, **Intel Arc**, **Kit Xeon X79/X99** ou **Ryzen 5 2600 / 3600 / 5500**? Teste, ajuste variáveis de orçamento e abra Issues/PRs relatando métricas (`FPS`, `VRAM`, `RAM`, logs de `DRED` sem anexar dados proprietários)!

### Regras Rápidas para Contribuir (Pull Requests)
1. Instale o hook de pré-commit: `cargo xtask install-hooks`
2. **Regra nº 1 inegociável:** jamais inclua nomes internos literais de shaders/arquivos do jogo, binários, dumps ou capturas no código/commits (use hashes de container de 16 caracteres ou FNV-1a de 64 bits).
3. Antes de abrir um PR, rode:
   ```powershell
   cargo test --workspace
   cargo xtask policy
   ```

---

## Créditos e Licença (GPL-3.0-or-later)

O **VI-Legacy** é software livre distribuído sob a licença **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)) e só é possível graças ao trabalho aberto da comunidade:

- **[Marvisak/VIctory](https://github.com/Marvisak/VIctory)** — arquitetura original do runtime HLE Xbox Series X|S, loader x86-64, tradutor GFX10→DXIL e backend Direct3D 12.
- **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)** — fundações de renderização do mundo 3D, relay assíncrono, residência em VRAM e otimizador DXIL.
- **[DanShag/deVIant](https://github.com/DanShag/deVIant)** & **[ITzNomadic/VIctory](https://github.com/ITzNomadic/VIctory)** — expansão portátil de baricêntricas por Geometry Shader, proteções de estabilidade RDNA 1 / WDDM `NON_LOCAL` para 16 GB de RAM e disjuntor OOM.
- **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**, **`klbf-lab`**, **`rodrion-vi`** & **`cool_fox`** — adaptações de iluminação substituta, heaps zero-copy de constantes, correções de SRD AMD Polaris/GCN4, ordenação determinística de samplers e reservas de VRAM.

---

<a id="english"></a>

## English — VI-Legacy

**VI-Legacy** is an open-source Windows compatibility and shader-translation layer that runs **an Xbox Series X|S title** natively on **older GPUs (Shader Model 6.5, no Mesh Shaders, no Ray Tracing)** and **budget / 2017–2022 mainstream PCs** — targeting hardware such as the **AMD Radeon RX 580 8 GB**, **Intel Xeon X99 kits**, **AMD Ryzen 5 5500 / 3600**, **GTX 1060 / 1660**, and **16 GB RAM** systems.

> **Strict Clean-Room & Asset Policy ([docs/asset-policy.md](docs/asset-policy.md)):**
> **Nothing from any game is stored, accepted, or distributed in this repository** (no assets, executables, shader dumps, proprietary strings, or screenshots). Everything runs locally from the user's own legally obtained files and is enforced by `cargo xtask policy`.

### What Makes VI-Legacy Different?
- **Software Mesh Shader Emulation (`cs_6_5` + `vs_6_5`):** runs Xbox Series Mesh Shader pipelines on Polaris, Pascal, Turing, and RDNA 1 GPUs without hardware Mesh Shaders (`crates/victory-shader/src/emit/mesh_emul.rs`), backed by an atomic disk cache.
- **Exact Barycentrics without `SV_Barycentrics` (`gs_6_5`):** generates a lightweight Geometry Shader stage (`crates/victory-shader/src/emit/triangle.rs`) so GPUs with `BarycentricsSupported = FALSE` interpolate perspective/linear weights and flat corner values with **zero approximations**.
- **SM 6.5 Bindless & 64-bit Image Atomic Fallbacks:** lowers SM 6.6 heap indexing into SM 6.5 descriptor tables, preserves 48-bit Polaris GCN4 raw buffer SRDs, promotes writable `R9G9B9E5` targets to `RGBA16_FLOAT`, and emulates 64-bit `R32G32_UINT` image atomics (`VICTORY_SM65_IMAGE_ATOMIC64=1`).
- **Zen 2 CPU Instruction Emulation for Xeon / Older CPUs:** emulates `CLZERO`, `CLWB`, `MONITORX`, `MWAITX`, and `SSE4A` (`INSERTQ`/`EXTRQ`) in `crates/victory-loader/src/console_insn.rs` so Haswell/Broadwell Xeon kits and older Intel CPUs run unmodified console x86-64 code.
- **8 GB VRAM & 16 GB RAM Guardrails:** zero-copy 32-bit constant heaps (`OpenExistingHeapFromFileMapping`), selective BC mip caps (`1024` albedo / `512` `BC4/BC5` aux), universal G-buffer material texture promotion, flight-safe typed null descriptors (`flush_deferred_nulls`), WDDM Shared GPU (`NON_LOCAL < 82%`) caps, and an anti-freeze OOM circuit breaker (`VICTORY_OOM_ABORT=1`).

### Current Status on Radeon RX 580 8 GB + Xeon E5-2666 v3 + 16 GB RAM (Windows 10)
- **Boot, UI, audio, intro videos, profile & saves:** working at **30 FPS**.
- **Shader & PSO translation (`SM 6.5`):** **`25,005` cached shaders**, **`13,475` VS+PS PSOs**, **`2,728` Compute PSOs**, and **`1,028+` live emulated Mesh PSOs** accepted on RX 580 with **`0` barycentric approximations**.
- **Live 3D World & Opening Cutscenes:** rendering live at **`~2.7–3.2 FPS` median (peaks of `7.2–8.2 FPS`)** with **`0` GPU TDRs / `0` crashes** across continuous test runs.

### Call for Contributors — Join Us!
We actively welcome contributors with Rust, Direct3D 12, DXIL/HLSL, or low-spec PC optimization experience:
1. **`TiledResourcesTier = 2` On-Demand Sparse Mips** (supported natively by RX 580 / GTX 1060 — saves 2–3 GB VRAM).
2. **Multi-threaded CPU Copy-Back & Fence-Retained Section Aliasing** (`crates/victory-gpu/src/inplace.rs`, `shadow.rs`) to cut CPU frame overhead on Xeon and Ryzen 5 5500 CPUs and unlock **10–20+ FPS** (the RX 580 GPU time itself is already down to `43–76 ms` in many scenes!).
3. **Native Deferred Lighting, `Placed` 2D/3D UAV Mirrors & Adaptive Ambient GI** (`descriptor/host.rs`, `ambient.rs`).
4. **4 GB / 6 GB / 8 GB GPU & 16 GB RAM Hardware Testing** (Polaris, RDNA 1, Pascal, Turing, Arc, Xeon X99, Ryzen 5).

Run `cargo xtask install-hooks`, `cargo test --workspace`, and `cargo xtask policy` before submitting PRs. Licensed under **GPL-3.0-or-later** ([LICENSE](LICENSE)).
