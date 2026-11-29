# Guia Técnico de Continuidade e Contribuição — VI-Legacy (RX 580 / Xeon / Ryzen 5 / 16 GB RAM)

Este documento consolida a arquitetura atual do **VI-Legacy**, as otimizações já integradas e validadas em hardware real de entrada/intermediário, os gargalos medidos por subsistema e o roteiro técnico priorizado (`P0` a `P5`) para colaboradores e desenvolvedores.

---

## 1. Ambiente de Referência e Regras do Repositório

### Hardware de Referência Validado
- **GPU:** AMD Radeon RX 580 2048SP (`8 GiB` GDDR5, orçamento WDDM `~7,4 GiB`, driver `31.0.21924.61`).
  - **Características Polaris / GCN4:** Shader Model **6.5** máximo no Windows 10, `Wave64`, **sem** Mesh Shaders nativos (`mesh_emul.rs` obrigatório), **sem** heaps bindless SM 6.6, **sem** `SV_Barycentrics` nativo (`triangle.rs` obrigatório), **sem** `ConservativeRaster`, **sem** atômicas tipadas de 64 bits em SM 6.5, e suporte nativo em hardware a **`TiledResourcesTier = 2`**.
- **CPU & Memória:** Intel Xeon E5-2666 v3 (10C/20T Haswell-EP; instruções `CLZERO`, `CLWB`, `MONITORX`, `MWAITX` e `SSE4A` emuladas em `crates/victory-loader/src/console_insn.rs`), **16 GB de RAM** (~15,85 GiB utilizáveis + arquivo de paginação em SSD), Windows 10 22H2.
  - *Mesma classe de orçamento de kits Xeon X99 e PCs com Ryzen 5 3600 / 5500 ou Core i5-10400F + 16 GB DDR4.*

### Regras Obrigatórias (`docs/asset-policy.md`)
1. **Zero material proprietário no repositório:** nunca incluir nomes literais internos de shaders ou pacotes do título, dumps binários, strings extraídas do executável ou capturas de tela dentro do repositório.
2. Para identificar shaders específicos no código, utilize **hashes BLAKE3 de container de 16 caracteres** (`s.hash`) ou **FNV-1a de 64 bits `(tamanho, hash, prefixo)`** sobre `s.container` (veja `crates/victory-gpu/src/ambient.rs` e `crates/victory-gpu/src/pipeline/make.rs`).
3. Mantenha todos os diretórios de jogo, cache, dados e logs **fora do repositório** (`victory.toml` ou variáveis `VICTORY_*`).
4. Antes de qualquer commit/PR, valide:
   ```powershell
   cargo build -p victory --profile diag
   if ($LASTEXITCODE -eq 0) { cargo test -p victory-gpu -p victory-hle -p victory-loader -p victory-shader --profile diag --lib -- --test-threads=1 }
   if ($LASTEXITCODE -eq 0) { cargo xtask policy }
   ```

---

## 2. O Que Já Está Integrado no VI-Legacy

1. **Emulação SM 6.5 de Mesh Shaders + Baricêntricas Exatas:**
   - `crates/victory-shader/src/emit/mesh_emul.rs` & `crates/victory-gpu/src/mesh_emul.rs`: pré-passe `cs_6_5` gravando vértices/primitivas/índices em UAVs internos + `vs_6_5` passthrough indexado, com cache atômico `v3` em disco (`VICTORY_MESH_EMUL=1`, `VICTORY_MESH_PROGRAM_CACHE=1`).
   - `crates/victory-shader/src/emit/triangle.rs`: Geometry Shader `gs_6_5` gerado sob demanda para placas sem `SV_Barycentrics`, fornecendo pesos baricêntricos exatos e cópias flat de cantos com ordenação `OSG1` compatível com o validador DXIL 1.6 e fallback automático quando os 32 registradores de entrada do PS já estão ocupados (`without_triangle_inputs`).
   - Emulação opcional de atômicas de imagem de 64 bits no SM 6.5 via `R32G32_UINT` (`VICTORY_SM65_IMAGE_ATOMIC64=1` em `crates/victory-shader/src/emit/lower.rs`).

2. **Estabilidade Anti-TDR e Proteção para 16 GB de RAM / 8 GB de VRAM:**
   - `crates/victory-gpu/src/descriptor/host.rs`: rastreamento de classe por slot (`KIND_*`) para emitir descritores nulos tipados (`null_by_kind`) sem sobrescrever buffers/UAVs com SRDs de textura 2D, adiando limpezas visíveis por shader enquanto há listas em voo (`flush_deferred_nulls`).
   - `crates/victory-gpu/src/host.rs` & `resource.rs`: aposentadoria por fence (`retire`) para blocos de scratch, trava de **82% na memória compartilhada WDDM (`NON_LOCAL`)**, coleta emergencial (`KLBF_EMERGENCY_RECLAIM=1`), controle `VICTORY_WINDOW_IDLE_MS` e disjuntor limpo após 32 falhas seguidas de `E_OUTOFMEMORY` (`VICTORY_OOM_ABORT=1`).
   - `crates/victory-gpu/src/port.rs`, `placement.rs`, `plaincopy.rs`, `shadow.rs`, `inplace.rs`: heap 32-bit de constantes zero-copy via `OpenExistingHeapFromFileMapping` (`VICTORY_PORT_CONSTANTS=1`), reserva dedicada em VRAM para buffers grandes (`VICTORY_CARD_BUFFERS_MIN_KB=64`) e rastreamento aprimorado de vistas/escritas em seções.

3. **Texturas, Materiais sRGB + Normais 12-bit e Compositor HDR:**
   - `crates/victory-gpu/src/host/display.rs` & `compositor.hlsl`: promoção de alvos graváveis `R9G9B9E5` para `RGBA16_FLOAT`, auto-exposição adaptativa na GPU + curva ACES, decodificação sRGB real + normal maps octaedrais de 2×12 bits (`VICTORY_MATERIAL_LIGHT=coverage`) e iluminação hemisférica integrada à cena HDR.
   - `crates/victory-gpu/src/draw.rs` & `resource.rs`: promoção prioritária deduplicada de texturas de materiais para todos os draws opacos do G-buffer (`VICTORY_ALL_SURFACE_TEXTURES=1`, `VICTORY_WORLD_TEXTURES=1`), orçamento completo para bake de pele de personagens (`VICTORY_BAKE_TEXTURES_MS=1200`) e teto seletivo de dimensão para `BC1/BC3/BC7` (`VICTORY_BC_MAX_SIDE=1024`) vs. mapas auxiliares `BC4/BC5` (`VICTORY_BC_MAX_SIDE_AUX=512`).

### Baseline Medida na RX 580 8 GB + Xeon E5-2666 v3 + 16 GB RAM
- **Cobertura SM 6.5:** `25.005` shaders em cache, `13.475` PSOs VS+PS, `2.728` PSOs Compute e `1.028+` PSOs de malha emulados ao vivo com `0` recusas de Geometry Shader.
- **Desempenho atual na abertura / mundo 3D:** mediana de **`311–376 ms` (`2,66–3,21 FPS`)** com **picos de `121–139 ms` (`7,2–8,2 FPS`)** e **`0` TDRs**.
- **Onde está o tempo de quadro hoje:**
  - **GPU (`on_gpu`):** apenas **`43–76 ms`** nos trechos estabilizados (a RX 580 sozinha já tem margem para **13 a 23 FPS**!).
  - **CPU `copying back` (retorno de escritas de shaders GPU → título):** **`150–210 ms/quadro`** — **gargalo nº 1 de FPS**.
  - **CPU `preparing: copies` (sincronização título → GPU):** **`80–140 ms/quadro`** — **gargalo nº 2 de FPS e consumo de RAM**.

---

## 3. Roteiro Aberto Priorizado (`P0` a `P5`) para Colaboradores

### P0 — Reduzir `copying back` na CPU (`150–210 ms` → meta `< 40 ms`) em Xeon e Ryzen 5
- **Onde atuar:** `crates/victory-gpu/src/host.rs` (`relay_hand_back` / `hand_back`) e `crates/victory-gpu/src/shadow.rs`.
- **O que fazer:**
  1. Paralelizar o merge de peças alteradas em um pool dedicado de 4 threads (comparação alinhada em blocos de 32 bytes / dwords com bitmap por página de 4 KiB em vez de varredura sequencial em thread única).
  2. Executar `Step::Fill` e cópias internas elegíveis diretamente na fila da GPU sem forçar `settle` síncrono dos voos em andamento.

### P1 — Expandir Aliasing Zero-Copy por Fence e Reduzir Janelas Sombra em 16 GB de RAM
- **Onde atuar:** `crates/victory-gpu/src/inplace.rs`, `crates/victory-gpu/src/shadow.rs` e `crates/victory-gpu/src/watch.rs`.
- **O que fazer:**
  1. Finalizar a retenção por fence das vistas mapeadas em `inplace.rs` (com teto em MB) quando o título remapeia páginas físicas, eliminando cópias intermediárias de CPU.
  2. Compartilhar locks de guarda de escrita (`RwLock`) entre page faults do título e refreshes de submissão, reduzindo contenção em CPUs de 6 a 10 núcleos.
  3. Permitir leitura direta de constant buffers já residentes no heap 32-bit zero-copy (`port.rs`) no caminho de tabelas SM 6.5.

### P2 — Texturas Esparsas 2D Sob Demanda (`TiledResourcesTier = 2`) para GPUs de 4 GB / 6 GB / 8 GB
- **Onde atuar:** `crates/victory-gpu/src/resource.rs`, `crates/victory-gpu/src/texture.rs` e `crates/victory-gpu/src/descriptor/host.rs`.
- **Por que importa:** A RX 580 (Polaris) e GPUs Pascal/Turing suportam `TiledResourcesTier >= 2` nativamente!
- **O que fazer:** Criar texturas colocadas elegíveis (`>= 1 MiB`) via `CreateReservedResource` e mapear blocos de 64 KiB (`UpdateTileMappings`) apenas para os níveis mip efetivamente residentes na memória do título, economizando **2,2 a 3,0 GB de VRAM** e permitindo texturas mais nítidas sem estourar 6–8 GB.

### P3 — Cadeia Completa de Iluminação HDR Nativa & Descritores `Placed` UAV
- **Onde atuar:** `crates/victory-gpu/src/descriptor/host.rs`, `crates/victory-gpu/src/ambient.rs` e `crates/victory-shader/src/emit/lower.rs`.
- **O que fazer:**
  1. Espelhar `View::Placed(true, resource, desc)` para texturas UAV 2D/3D (`ALLOW_UNORDERED_ACCESS`) para eliminar `placed unordered texture view not mirrored dimension=3` nos passes intermediários de iluminação/pós-processo.
  2. Suportar os últimos compute shaders pendentes (`ceb5eb68cd99cb07`: leitura de endereço/formato de descritor como dado; `926c46bab3b86bd6`: máscara de lanes lida fora do bloco).
  3. Evoluir `ambient.rs` com amostragem da radiância visível em células 64×36 + harmônicos esféricos de 1ª ordem para iluminação indireta fiel em interiores e cenas noturnas sem Ray Tracing.

### P4 — Descritores Estruturados Desalinhados e Polimento D3D12
- **Onde atuar:** `crates/victory-gpu/src/descriptor/host.rs` e `crates/victory-gpu/src/draw.rs`.
- **O que fazer:**
  1. Copiar ou realinhar CBVs cujo endereço não seja múltiplo de 256 bytes (`constant buffer not 256-byte aligned`).
  2. Tratar views estruturadas cujo `offset` no buffer sombra não seja múltiplo exato de `StructureByteStride` (`stride = 12` / `32`).
  3. Desvincular DSV residual quando um passe pós-upscale `1920x1080` não usa teste/escrita de profundidade nem stencil (evitando `D3D12 id=728/615`).

### P5 — Perfis de Hardware e Controles para a Comunidade
- Criar presets prontos e testados pela comunidade para:
  - **8 GB Polaris / Pascal** (RX 570/580/590, GTX 1070/1660)
  - **6 GB / 4 GB Modo Ultra-Leve** (GTX 1060 6 GB, GTX 1650, RX 5500 XT 4 GB/8 GB)
  - **8 GB RDNA 1** (RX 5600 XT / 5700 / 5700 XT)
  - **CPUs de 6 núcleos / Kits Xeon + 16 GB RAM** (Ryzen 5 3600 / 5500, i5-10400F, Xeon E5-2640/2666/2670/2680 v3/v4)
