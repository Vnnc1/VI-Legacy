# Guia de Continuidade e Próximos Passos — RX 580 8 GB + Xeon (28/11/2026)

Este documento consolida o estado técnico atual da branch `amd-rx580` no `VItoriaBr`, as otimizações já integradas e validadas em hardware real, os gargalos exatos medidos nos logs de diagnóstico e o roteiro priorizado (`P0` a `P6`) para que outra IA ou desenvolvedor possa continuar imediatamente sem retrabalho.

---

## 1. Ambiente, Regras Rígidas e Comandos Essenciais

### Hardware Alvo
- **GPU:** AMD Radeon RX 580 2048SP (`8 GiB` GDDR5, orçamento WDDM `7402 MiB`, driver `31.0.21924.61`).
  - **Limites de hardware (Polaris / GCN4):** Shader Model **6.5** máximo, `Wave64`, **sem** mesh shaders nativos (`mesh_emul.rs` obrigatório), **sem** heaps bindless SM 6.6 (`0xc00` recusado no Windows 10), **sem** `SV_Barycentrics` nativo, **sem** `ConservativeRaster`, **sem** atômicas de imagem de 64 bits em SM 6.5, e suporte nativo a **`TiledResourcesTier = 2`**.
- **CPU / RAM:** Intel Xeon E5-2666 v3 (10C/20T Haswell-EP; instruções `CLZERO`, `CLWB`, `MONITORX`, `MWAITX` e `SSE4A` emuladas em `crates/victory-loader/src/console_insn.rs`), **15,85 GiB** de RAM física utilizável + `19 GiB` de `pagefile.sys` em `D:`.
- **SO:** Windows 10 22H2 (build 19045).

### Layout de Discos (NÃO VIOLAR)
- `E:\build-phase1`: arquivos do título (**somente leitura**; disco `E:` possui apenas ~3,6 GB livres — nunca gravar builds, caches ou logs no `E:`).
- `D:\Leonida\victory-work`: diretório de trabalho principal:
  - `D:\Leonida\victory-work\env.ps1`: configura `CARGO_TARGET_DIR`, SDK, `TEMP`/`TMP` no disco `D:`.
  - `D:\Leonida\victory-work\target\diag\victory.exe`: binário principal de diagnóstico/execução.
  - `D:\Leonida\victory-work\cache`: cache aquecido (`shaders` VSH2 v7 com ~25.000 shaders + `pipelines` com `host-pipelines.bin`, `early-pipelines.txt` e `static-samplers.txt`).
  - `D:\Leonida\victory-work\Jogar-VItoriaBr-RX580.cmd`: lançador interativo pronto para abrir o jogo nativamente na área de trabalho do usuário.
  - `D:\Leonida\victory-work\execucoes\comparativo-rodrion-20261128\comparar.py`: suíte automatizada de benchmark (coleta `resultado.json`, `quadros.csv`, `memoria.csv`, `boot.err.log` e capturas em `janela/*.jpg`).

### Regras de Política do Repositório (`docs/asset-policy.md`)
1. **Zero material proprietário no repositório:** nunca escrever nomes literais de shaders do título, nomes internos de arquivos de pacote, strings extraídas do executável, dumps ou capturas dentro de `c:\Users\dzvini\Documents\Leonida\VItoriaBr`.
2. Para identificar shaders específicos no código, usar **hashes de container de 16 caracteres** (`s.hash`) ou **FNV-1a de 64 bits `(tamanho, hash, prefixo)`** sobre `s.container`, exatamente como em `crates/victory-gpu/src/ambient.rs` e `crates/victory-gpu/src/pipeline/make.rs`.
3. Manter compatibilidade `--offline` no Cargo (não adicionar novas dependências externas ao `Cargo.toml`).
4. Sempre validar ao final de qualquer edição:
   ```powershell
   . 'D:/Leonida/victory-work/env.ps1'
   Set-Location 'c:\Users\dzvini\Documents\Leonida\VItoriaBr'
   cargo build -p victory --profile diag --features victory-hle/scripted-input
   if ($LASTEXITCODE -eq 0) { cargo test -p victory-gpu -p victory-hle -p victory-loader -p victory-shader --profile diag --lib -- --test-threads=1 }
   if ($LASTEXITCODE -eq 0) { cargo xtask policy }
   ```
   *(Observação para PowerShell 5.1: encadear comandos com `; if ($LASTEXITCODE -eq 0) { ... }`, nunca com `&&`.)*

---

## 2. Estado Atual Consolidado (Baseline `vitoriabr-coolfox` — 28/11/2026)

### Otimizações Já Integradas no `VItoriaBr`
1. **Base RX 580 (`VItoriaBr` + `Belobug`):**
   - Emulação de mesh shaders em 2 estágios (`compute` + `vertex` indexado) com cache em disco (`crates/victory-gpu/src/mesh_emul.rs`, `VICTORY_MESH_EMUL=1`, `VICTORY_MESH_PROGRAM_CACHE=1`).
   - Substituição de `R9G9B9E5_SHAREDEXP` gravável por `RGBA16_FLOAT`, compositor espacial com auto-exposição adaptativa e curva ACES (`crates/victory-gpu/src/host/display.rs`).
   - Desativação automática de `ConservativeRaster` na Polaris (`crates/victory-gpu/src/pipeline/host.rs`).
2. **Adaptações do `rodrion-vi` (commitadas):**
   - `crates/victory-gpu/src/port.rs` (`VICTORY_PORT_CONSTANTS=1`): heap gráfico 32-bit de `182–185 MiB` aberto **zero-copy** na RX 580 via `ID3D12Device3::OpenExistingHeapFromFileMapping` em `0,095 ms`.
   - `crates/victory-gpu/src/placement.rs` (`VICTORY_PLACEMENT_HEAPS=1`), `plaincopy.rs` (`VICTORY_COPY_PLAIN=1`, `VICTORY_WRITE_PLAIN=1`), `RwLock` em `LOOSE`/`JOURNAL` e coalescência de refreshes (`VICTORY_REFRESH_COALESCE=1`).
3. **Adaptações do `klbf-lab` (`v26.11.5`, commitadas):**
   - `crates/victory-loader/src/watchdog.rs`: desativa o watchdog de 30 s do título em `+0x2215ab8`.
   - `crates/victory-gpu/src/ambient.rs` (`KLBF_EYES_FIX=1`): corrige olhos brancos brilhantes e reflexos estourados sem ray tracing (`RAY_MISS` + `WATER_RESOLVE` + `R11G11B10_FLOAT`).
   - `crates/victory-gpu/src/pipeline/sampler_order.rs` (`KLBF_SAMPLER_ORDER=1`): ordem determinística de `151` static samplers em `static-samplers.txt`, elevando o reaproveitamento de PSOs entre sessões.
   - `crates/victory-gpu/src/pipeline/make.rs` (`KLBF_PIPELINE_NOBLOCK=1`), `crates/victory-hle/src/modules/rpcrt4.rs` (`BCryptGenRandom`), `dsp.rs` (áudio passthrough) e `KLBF_EMERGENCY_RECLAIM=1` (mantendo `KLBF_8GB_SAFE=0` para usar 90% da VRAM sem thrashing de texturas).
4. **Adaptações do `cool_fox` (`42b95b9`, atualmente na working tree — 6 arquivos prontos para commit):**
   - `crates/victory-gpu/src/shadow.rs`: reserva dedicada de até `64 MiB` na cota de VRAM (`card_reserve` / `card_reserved_bytes`) exclusiva para buffers grandes (`>= 16 MiB`), permitindo usar `VICTORY_CARD_BUFFERS_MIN_KB=64` (**200 buffers / 515,5 MiB residentes em GDDR5**) sem expulsar buffers críticos de compute.
   - `crates/victory-gpu/src/pipeline/library.rs` (`VICTORY_LIBRARY_STORE_LATER=1`): `store_or_defer` entrega PSOs recém-compilados sem bloquear enquanto `save()` serializa a biblioteca em disco.
   - `crates/victory-gpu/src/indirect.rs` (`VICTORY_INDIRECT_REST=0` padrão): registros indiretos que excedem `BUDGET - before` deixam de zerar o orçamento restante dos draws legítimos menores na mesma command list.
   - `crates/victory-gpu/src/pipeline/make.rs` + `pipeline/host.rs`: descarte imediato de ~1.000 shaders mortos de resolução de raios sem BVH (`RT_RESOLVE` via FNV-1a), fila prioritária + `screen_budget` (`10 s`) para passes de tela e inicialização única de blendshapes faciais (`BLENDSHAPE_INIT` via FNV-1a), e pilha de `16 MiB` nos workers.
   - `crates/victory-gpu/src/descriptor/host.rs`: máscara de 48 bits (`w1 & 0xffff`) em `move_raw` preservando `STRIDE`/flags superiores de `SQ_BUF_RSRC_WORD1` na Polaris GCN4.

5. **Adaptações do `ITzNomadic/VIctory` v0.2 / `DanShag/deVIant` (28/11/2026 — na working tree):**
   - **Baricêntricas exatas via Geometry Shader (`crates/victory-shader/src/emit/triangle.rs` + `mesh_emul.rs`):** elimina todas as `45.978` aproximações constantes/derivadas no SM 6.5 (`13.475` PSOs VS+PS aceitos offline + **`1.028` PSOs de malha emulados** ao vivo com `0` recusas e `0` colisões de registradores `OSG1`).
   - **Proteção contra TDR de descritores em voo (`crates/victory-gpu/src/descriptor/host.rs` + `host.rs`):** cada slot do view heap preserva sua classe (`KIND_*`: buffer SRV/UAV, CBV, textura 1D/2D/3D SRV/UAV) ao virar nulo, adia sobrescritas nulas visíveis por shader enquanto há voos na GPU (`flush_deferred_nulls` no `sweep`) e usa `retire(...)` nos blocos de scratch (`trim_spare_chunks` / `give_chunks`).
   - **Travas para 16 GiB de RAM e 8 GiB de VRAM (`crates/victory-gpu/src/resource.rs` + `host.rs`):** teto de `82%` sobre a memória compartilhada WDDM (`NON_LOCAL`) em `resource::room()`, disjuntor limpo após 32 falhas seguidas de `E_OUTOFMEMORY` (`VICTORY_OOM_ABORT=1`, código `137`), override `VICTORY_WINDOW_IDLE_MS`, e `VICTORY_CARD_REHASH_RUNS=1` + `VICTORY_JOIN_COPIES=1` ativos no lançador.

### Métricas Atuais Medidas na RX 580 (`vitoriabr-triangle` / `vitoriabr-rdna1-final`, 250 s)
- **Estabilidade:** `254,9 s` contínuos com **0 crashes, 0 TDRs (`device removed: 0`)** e **0 avisos de GS em malha emulada**.
- **Quadros 3D renderizados (`draws >= 500`):** salto de `145` (`vitoriabr-coolfox`) para **`329`–`460` quadros** em 250 s (**2,3x a 3,2x mais avanço na cena**, cruzando toda a abertura até os créditos iniciais no carro!).
- **Ritmo de quadros (`quadros.csv`):**
  - Mediana no mundo: **`311,8–376,5 ms` (`2,66–3,21 FPS`)** (vs `526,0 ms` / `1,90 FPS` antes)
  - Melhor quadro 3D (pico): **`121,6–139,2 ms` (`7,19–8,22 FPS`)** (vs `201,8 ms` / `4,95 FPS` antes)
- **Decomposição do tempo por quadro (`boot.err.log`, regime estável):**
  - **GPU (`on_gpu`):** mediana **`75,7 ms`** (chegando a **`42,9–59,6 ms`** nos melhores intervalos — a RX 580 sozinha já teria fôlego para **13 a 23 FPS**!).
  - **CPU `copying back` (leitura/merge de escritas de shaders):** **`154,5–187,1 ms/quadro`** (`20–28 MB/quadro`) — **maior gargalo atual de tempo de quadro**.
  - **CPU `preparing: copies` (sincronização de buffers/janelas para a GPU):** **`80,3–184,5 ms/quadro`** (`55–83 MB/quadro`) — **segundo maior gargalo**.
  - **RAM privada máxima:** `15,29 GiB` (no limite dos `15,85 GiB` físicos).

---

## 3. Próximos Passos Priorizados (`P0` a `P6`)

### P0 — Camadas Visuais Ausentes (Torso/Roupas/Cabelo): 17 Pixel Shaders + 1 Compute Shader Descartados por Atômica de Imagem 64-bit no SM 6.5
- **Sintoma visual observado:** nas cenas próximas dos personagens, parte do torso/camiseta desaparece, decalques/camadas de roupa faltam e o cabelo apresenta aspecto pontilhado.
- **Causa raiz comprovada no `boot.err.log`:** exatamente **17 pixel shaders** e **1 compute shader** falham na tradução com:
  `converter shader.dxil v1: GFX10 code at ...: a 64-bit image atomic on SM 6.5 is not supported`
  - Hashes de pixel afetados: `8ba01719b71d1d35`, `d16aa6328e7f5025`, `663d1c4f50206212`, `783771bb40fcc6c9`, `c2c7dc37d15fdcad`, `629743ca412296d4`, `3f1c61d954b46f31`, `9a326171ff144fc9`, `ce3f0432a08f1d35`, `5436c45060d74ebe`, `9616b2b43090f859`, `66197aea7ca52bed`, `97175c2c1a214a2f`, `635c530cbf1213c5`, `b6e7a1d41b618738`, `82b7719a9232280b`, `bc532d6ab7945f77`.
  - Hash de compute afetado: `b6df66af105d8b2d`.
- **Onde fica no código:**
  - `crates/victory-shader/src/emit/lower.rs` (linhas `9902–9908`):
    ```rust
    if self.s.sm65 {
        return Err("a 64-bit image atomic on SM 6.5");
    }
    ```
  - Teste unitário correspondente: `crates/victory-shader/src/emit/mod.rs` (linhas `1526–1534`).
- **Como implementar a correção:**
  1. Quando `self.s.sm65` estiver ativo (controlável por variável ex.: `VICTORY_SM65_IMAGE_ATOMIC64=1`, padrão ligado), **não abortar a tradução do shader** (abortar descarta o draw inteiro, perdendo todas as escritas nos MRTs do G-buffer!).
  2. Baixar a operação `wide` sobre `R32G32_UINT` (`component = 0x105`) usando `textureLoad` de 2 dwords (`lo`, `hi`), reconstruindo o `u64` com `join64`, avaliando a operação (`CmpSwap`, `UMax`, `UMin`, `Add`, `Exchange`, etc.) em aritmética inteira de 64 bits (suportada em SM 6.5 com `flags::INT64`!) e gravando o novo par `[new_lo, new_hi, 0, 0]` via `textureStore` quando a condição for satisfeita, retornando o valor antigo se a instrução pedir retorno (`glc`).
  3. **Cuidado com o cache de shaders:** manter a chave de `shader_cache.rs` intacta para os ~25.000 shaders já traduzidos com sucesso no disco `D:` (apenas entradas inexistentes no cache — justamente os 18 shaders que falharam — serão compiladas sob demanda na abertura!). Atualizar ou parametrizar o teste em `emit/mod.rs:1526`.

---

### P1 — Superfícies Cinzas Sem Textura (Roupas, Asfalto, Prédios, Interior do Carro): Fila de Texturas Bindless (`20.584` Slots Pendentes)
- **Sintoma visual observado:** pele, olhos, sobrancelhas e troncos de palmeiras já exibem texturas, mas asfalto, paredes e parte das roupas/veículos aparecem em cinza sólido.
- **Causa raiz comprovada no `boot.err.log`:**
  - `textures picked by index, the queue: 25615 slots, 20584 of them due (the oldest written 540 frames ago), 3955 waiting for their memory`
  - `presenting opaque materials from the G-buffer frame=2452 material_masks_ready=true`
  - Em `crates/victory-gpu/src/draw.rs` (linhas `29–55`), `material_fields` e `world_fields` listam apenas **19 hashes de pixel shaders** conhecidos para ler os índices de textura do registro de material (`table 0 + 0xac0`, offset em `graphics root 4, dword 1`) e promovê-los imediatamente via `due_for_draw`. Qualquer pixel shader opaco fora dessa lista (incluindo os 17 shaders do `P0`) espera atrás de 20.584 texturas na fila!
  - Além disso, o log registra `200x WARN victory_gpu::draw: a texture picked by index changed after its upload with nothing to tell of it: uploaded again`, consumindo parte do orçamento de `20 ms / 64 MB` por quadro com re-uploads repetidos.
- **Como implementar a correção:**
  1. Instrumentar `draw.rs` (sob diagnóstico / env var) para listar todos os hashes de pixel shaders que escrevem no G-buffer durante a cena e ainda não constam em `material_fields` / `world_fields`, inspecionando os dwords candidatos do registro de material em `root 4` que apontam para descritores `View::Placed` / `View::Shader` válidos de textura 2D.
  2. Expandir `material_fields` / `world_fields` (ou generalizar a detecção de slots válidos no registro de material) para cobrir roupas, veículos, fachada e asfalto.
  3. Investigar a invalidação repetida (`changed after its upload`) para evitar re-upload de texturas cujo conteúdo útil de mip já está residente.

---

### P2 — Reduzir o Maior Gargalo de CPU no Xeon: `copying back` (`154–187 ms/quadro` -> meta `< 50 ms`)
- **Evidência medida:** a GPU gasta apenas `43–76 ms/quadro`, enquanto a thread de retorno (`relay`) leva **`154,5–187,1 ms/quadro`** mesclando `20–28 MB` byte a byte na CPU.
- **Referência pronta para adaptar:** `c:\Users\dzvini\Documents\Leonida\cool_fox\crates\victory-gpu\src\land.rs` (`VICTORY_LAND=1`) + `crates/victory-gpu/src/host/card_steps.rs` (`VICTORY_CARD_STEPS=2`).
- **Como implementar a correção:**
  1. Portar `land.rs` do `cool_fox` para `VItoriaBr` (`4` threads paralelas de merge no Xeon de 20 threads, `merging: RwLock<()>` em `Shadow`, comparação em blocos de 32 bytes / dwords alinhados em vez de byte a byte sequencial, e bitmap `landings` de páginas de 4 KiB).
  2. Avaliar a portabilidade de `card_steps.rs` (`VICTORY_CARD_STEPS=2`), que executa *buffer fills* e cópias internas do título diretamente na fila da GPU em vez de forçar *settle* síncrono dos voos em andamento.

---

### P3 — Reduzir o Segundo Gargalo de CPU e Pressão nos 16 GiB de RAM: `preparing: copies` (`80–185 ms/quadro`)
- **Evidência medida:** `55–83 MB/quadro` copiados na preparação, concentrados nas ~670 janelas `LOOSE` de 4 MiB (`~2,8–3,3 GiB` de memória sombra em RAM), levando o commit privado do processo a `15,29 GiB`.
- **Como implementar a correção:**
  1. **Aliasing físico de seções (`crates/victory-gpu/src/inplace.rs`):** o teste físico `native_reserved_section_alias` já provou que a RX 580 lê e escreve zero-copy sobre vistas de seções reservadas via `ID3D12Device3`. Falta reter a vista antiga até a conclusão da fence da submissão em voo (com teto de orçamento em MB) quando o título remapeia páginas físicas.
  2. **`VICTORY_PORT_GUARD=1` (`cool_fox/crates/victory-gpu/src/watch.rs`):** compartilhar o lock de guarda de escrita (`RwLock`) entre page faults do título e refreshes de submissão.
  3. **`VICTORY_PORT_CBV=1` adaptado para SM 6.5 (`cool_fox/crates/victory-gpu/src/port_cbv.rs`):** ler constant buffers elegíveis já situados no heap 32-bit zero-copy (`0x2f120000+182MB`) diretamente, eliminando milhares de cópias pequenas de CBV por quadro.

---

### P4 — Cadeia Nativa de Iluminação, Pós-Processamento e Descritores Dinâmicos
- **Evidências exatas no `boot.err.log`:**
  1. `shader does not translate ... stage="compute" hash=ceb5eb68cd99cb07 error=... a descriptor's address or format read as data is not supported`
     - **Solução de referência:** `SLOT_VIEW_ADDRESSES` em `c:\Users\dzvini\Documents\Leonida\cool_fox\crates\victory-shader\src\emit\lower.rs` (linha `3502`), `emit/shader.rs` (linha `34`) e `victory-gpu/src/draw.rs` (linha `1909`).
  2. `WARN victory_gpu::descriptor::host: placed unordered texture view not mirrored dimension=3` (`crates/victory-gpu/src/descriptor/host.rs:2380-2385`)
     - Descritores `View::Placed(true, resource, desc)` para texturas 2D (`dimension=3`) colocadas pelo título hoje retornam `None` (viram UAV nulo!), descartando passes compute que escrevem texturas intermediárias colocadas (ex.: iluminação/upscale). Espelhar `View::Placed(true, ...)` via `crate::resource::texture_at` + `ALLOW_UNORDERED_ACCESS`, análogo a `placed_texture` para SRVs!
  3. Mismatch RTV `1920x1080` + DSV `1280x720` (`D3D12 id=728` / `id=615` em `draw.rs` `OMSetRenderTargets`): validar se `VICTORY_PAD_SMALL_DSV=1` cobre todos os formatos depth-stencil ou se um passe pós-upscale vincula um DSV residual que sequer tem `DepthEnable`/`StencilEnable` ativo no PSO (caso em que o DSV pode ser desvinculado na chamada ao host!).

---

### P5 — Descritores Desalinhados Residuais e Slots Não Implementados do Device
- **Evidências no `boot.err.log`:**
  - `constant buffer not 256-byte aligned on the host address=0x3035f9a0` (`descriptor/host.rs:2237`): quando `gpu % 256 != 0` e `size <= 65536`, copiar os bytes do CBV para um bloco alinhado a 256 bytes ou deslocar a janela de leitura quando o shader permitir, em vez de deixar o slot nulo.
  - `buffer view the host would refuse left null format=39 first=2 count=32 stride=0 raw=true width=4194304` (`descriptor/host.rs:1925`): inspecionar num teste em `descriptor/host.rs` os 8 dwords exatos gravados por `amdxc64.dll` em `cpu_raw_stage` na RX 580 para confirmar o layout exato do SRD de CPU no driver `31.0.21924.61`.
  - `buffer view not on an element of its host copy offset=1496272 element=12` e `unordered buffer view ... offset=9 element=32`: views estruturadas com `stride=12` / `stride=32` cujo endereço base não é múltiplo de `stride` desde o início do buffer host.
  - `a pipeline creation method that is not implemented ... slot=0x1c8 calls=16384`: verificar na vtable do dispositivo Xbox (`crates/victory-gpu/src/device.rs`) qual método corresponde ao offset `0x1c8` (chamado 16.384 vezes no carregamento!) para garantir que nenhum estado útil não-RT esteja sendo ignorado.

---

### P6 — Texturas Esparsas 2D Sob Demanda na RX 580 (`TiledResourcesTier = 2`)
- Ao contrário de buffers esparsos (`Tier 3`), texturas 2D esparsas exigem apenas **`TiledResourcesTier >= 2`**, que a **RX 580 suporta nativamente**.
- **Referência:** `c:\Users\dzvini\Documents\Leonida\cool_fox\crates\victory-gpu\src\tiles.rs` (`VICTORY_LEVELS_ON_DEMAND=1`).
- **Benefício esperado:** alocar blocos de 64 KiB na VRAM somente para os níveis mip efetivamente mapeados pelo jogo, economizando **2,2 a 3,0 GB de VRAM** em ~1.600 texturas colocadas e permitindo desligar `VICTORY_TEXTURE_DROP_MIPS=1` sem estourar os 8 GB da RX 580.

---

## 4. Como Rodar Benchmarks Comparativos e Testar Nativamente

### Benchmark Automatizado Reprodutível (250 s)
```powershell
python 'D:\Leonida\victory-work\execucoes\comparativo-rodrion-20261128\comparar.py' minha-etiqueta 'D:\Leonida\victory-work\target\diag\victory.exe' 250
```
- Gera `resultado.json`, `quadros.csv`, `memoria.csv`, `boot.err.log` e capturas JPEG em `D:\Leonida\victory-work\execucoes\comparativo-rodrion-20261128\minha-etiqueta\`.
- Comparar sempre contra a baseline `D:\Leonida\victory-work\execucoes\comparativo-rodrion-20261128\vitoriabr-coolfox` (`145` quadros 3D, mediana `526,0 ms` / `470,2 ms` estabilizada, pico `201,8 ms`).

### Teste Nativo Interativo pelo Usuário
- Executar diretamente no Explorer ou PowerShell do desktop do usuário:
  ```powershell
  & 'D:\Leonida\victory-work\Jogar-VItoriaBr-RX580.cmd'
  ```
