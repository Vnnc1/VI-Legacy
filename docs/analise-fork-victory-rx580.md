# Análise do fork `victory-rx580` (bymsec, branch `simo-rx580`) — o que serve ao VI-Legacy

Revisão de 29/11 do checkout local em `Documents/Leonida/victory-rx580` (17 commits sobre o fonte do SimLauncher de Simo, recebido em 28/11). Este documento cita só nomes de módulos, chaves de ambiente e hashes de shader. Nenhum byte do executável, string ou imagem do jogo foi copiado (ver [asset-policy.md](asset-policy.md)).

## Visão geral

| | VI-Legacy (`recomp-native`) | victory-rx580 |
| --- | --- | --- |
| Linhas em `victory-gpu` | ~49 mil | ~111 mil (68 arquivos que não existem aqui) |
| Arquivos iguais em `victory-gpu` | 0 de 34 em comum | — |
| Máquina de teste | RX 580 8 GB, Xeon E5-2666 v3, **16 GB** | RX 580 8 GB, i5-9600K, **32 GB** |
| Desempenho relatado | 2–3 FPS, saída 720p, cena 480p | 10–13 FPS, saída 1080p, escala 2/3, com cortes de qualidade |
| Memória do processo | ~12 GB | 20–23 GB (o script fecha acima de 27 GB) |
| Shader Model | 6.5 sem Agility (emulação de mesh própria) | 6.6 via Agility SDK (`D3D12Core.dll`) |

As duas árvores divergiram demais para um merge. O caminho é portar mecanismos, um a um. O perfil de memória deles não cabe numa máquina de 16 GB, e o build com Agility travou o driver em 2 de 4 rodadas aqui (28/11). Um teste direto do build deles nesta máquina precisaria de cache aquecido próprio e de limite de memória ajustado.

## O que corresponde aos nossos problemas abertos

### 1. Texturas com lixo de perto (rostos roxos, recortes) — **causa provável identificada**

`texture.rs` (`Staging::held_levels`, `judgement`) e `descriptor/host.rs` (`next_start`, `first_viewed`, estrutura `Spans`).

- O título reserva no endereço a cadeia inteira de mips, mas guarda só os menores.
- A memória onde ficariam os mips grandes pode **pertencer à próxima textura**, que o título empacota ali.
- Um upload que lê todos os níveis põe nos mips grandes os dados da vizinha, e esses mips são os usados de perto.
- A correção deles:
  - um nível só conta como da textura se está mapeado, termina antes do início da próxima textura e não está acima do menor nível que as views mostram;
  - os outros níveis sobem como zeros;
  - a view do host começa no primeiro nível válido.
- O VI-Legacy não tem nada disso. O nosso upload só pergunta se a memória está mapeada.
- Isso independe do "levels on demand" (`tiles.rs`, recursos reservados), que eles mesmos deixam desligado.

Esforço médio: o cálculo de `next_start` sobre as views do heap que já temos em `descriptor/host.rs` (`placed`), e o zerar no detile.

**Portado em 30/11** (`VICTORY_STALE_TEXTURES=start`, desligado por padrão): a regra `Start`, `next_start`, os níveis zerados no detile e o limite de LOD da view. Rodada de 8 min: 35.615 detilings com vizinha, 52.509 níveis que antes subiriam com dados de outra textura. Os rostos ficaram limpos na cutscene inicial. Ver [analise-cutscene-rx580.md](analise-cutscene-rx580.md).

### 2. Congelamento de segundos na prisão (P0)

- **`VICTORY_TITLE_HIGHEST=-1`** (`victory-hle` `kernel.rs`). Seis ou sete threads de jobs do título, em prioridade "highest", ficam consultando a fila e ocupam todos os núcleos. A thread de submissão espera (inversão de prioridade). Eles mediram 22 de 32 linhas congeladas antes e 0 de 300 depois. **Já está portado no VI-Legacy (`f6b409e`), mas o preset não liga a chave.** O nosso travamento foi a thread de submissão parada por 41,9 s.
- **Lista `skip_killfx`** (dois hashes acrescentados no commit `833acaf`: `618a9eb51df0501d`, `c3878e7eee5ae6e5`). São efeitos de tela usados antes do travamento da GPU deles na prisão. Os dois shaders existem e foram usados na nossa rodada que travou. A evidência deles é uma única rodada que passou.

### 3. Passes de ray tracing que não mostram nada numa RX 580

`rx580/skip/skip_*.txt`: 24 grupos de hashes (sondas de tela `sptrace`/`sprays`/`spfilter`/`spinject`, `bvhskin`, `killfx` e outros).
- Eles medem 15–20 ms por quadro só nas sondas de tela e ~10 ms no resto.
- O nosso `VICTORY_SKIP_FILE` lê esses arquivos (um hash por linha). As linhas `%2`/`%4` (rodar a cada N quadros) não são entendidas aqui.
- Cuidado registrado por eles: o `TemporalResolve` das sondas precisa rodar, senão o ambiente fica preto de dia.

### 4. Cortes de qualidade do motor (nosso "Passo 2" do roadmap)

- `apps/victory/src/run.rs` `apply_byte_patches`: `VICTORY_PATCH=rva=bytes:esperados,...` aplica patches só na cópia preparada em memória, e só se os bytes esperados conferem.
- O `rx580/run_rx580.ps1` tem a lista. Ela vem do `engine.rs` do VIctory-Hydra e cobre volumétricos, escala de LOD, corte de objetos pequenos, LOD de veículos, árvores, água, reflexos, detalhe de terreno e sombras do sol.
- É o que o nosso roadmap pedia para a função `0x028F_1EA0` e explica boa parte do FPS deles.
- Portar o mecanismo custa ~45 linhas. A lista de patches fica fora do repositório (no launcher), porque contém bytes do executável.

### 5. Retorno GPU→RAM (`copying back`, nosso P0 de desempenho)

`land.rs` + `safecopy::merge` + `inplace::beside` + `watch::landed_beside`.
- Cada pedaço é mesclado numa passada, comparando 32 bytes por vez e lendo a memória do título só onde mudou.
- O trabalho é dividido em algumas threads (`VICTORY_LAND_THREADS`).
- Na memória que é view de páginas físicas, a escrita vai pela view do runtime: as guardas não trocam de proteção e não há falta nem `VirtualProtect`.
- Eles mediram 58–60 ms de um quadro de 104 ms antes. Nós medimos 180–240 ms por quadro.
- Esforço alto: o `watch.rs` deles tem 5.962 linhas contra 1.346 aqui.

### 6. Custo das faltas na memória guardada

`titlewrite.rs`: `memcpy`/`memset` do título e stores que faltam passam a escrever pela view do runtime, sem reabrir o bloco. Eles contaram 590 faltas e 590 reproteções por quadro, a ~5 µs cada. Isso passa a importar se a nossa `VICTORY_HEAP_GUARD` for ligada por padrão, porque ela acrescenta faltas.

### 7. Escritas por views escolhidas por índice (correção)

`picked.rs` (`VICTORY_PICKED_WRITES`, desligado lá). Shaders que escrevem por uma view tirada do heap por um índice calculado não declaram essas escritas. O resultado fica na placa, e o refresh seguinte do título escreve os bytes antigos por cima. O VI-Legacy também não declara essas escritas. O exemplo deles (`82a2ad6d07417d36`, 4,6 MB por quadro) roda no nosso jogo, mas é skinning de BVH, sem efeito visível sem ray tracing.

### 8. Memória

`residency.rs` e `pool.rs`:
- Admissão por RAM e commit com histerese (abaixo de 3 GiB livres limita o prefetch, abaixo de 512 MiB de commit para).
- Blocos reaproveitados para texturas e staging, porque cada alocação custava ~310 µs.

A nossa `VICTORY_RAM_GATE=local` resolve o caso medido aqui (recusas com a VRAM sobrando). As ideias de pool e histerese valem para a próxima etapa.

## O que não se aplica

- `VICTORY_FILL_TITLE` / `VICTORY_CARD_STEPS`: as malhas esticadas deles vinham dos próprios `CARD_STEPS`, que não existem aqui.
- `VICTORY_MESH_SLOT_MB`: a emulação de mesh deles tem slots de 8 MB (170–340 grupos). A nossa usa 32 MiB de vértices e 8 MiB de índices por draw. O descarte silencioso também existe aqui (bloco `exhausted` em `mesh_compat.rs`), mas com folga muito maior. Falta só um contador.
- Geração de quadros por iGPU, menu de mods, replay e timeline: ferramentas, não correções.

## Teste de 29/11 (23:39): `VICTORY_TITLE_HIGHEST=-1` + listas de skip deles

Foi usado o conjunto que o script deles liga por padrão (`bvhskin`, `sptrace`, `sprays`, `spfilter`, `spinject`, `killfx`): 60 hashes, dos quais 28 rodam no nosso jogo. A rodada tinha `--preset low` e não tinha controle.

- **O jogo congelou em 3,5 min**, mais cedo do que qualquer rodada automática anterior, que passaram por esse ponto.
- A assinatura é a mesma da rodada gravada às 22:13:
  - todas as threads do runtime param de registrar por ~42 s (41,85 s contra 41,9 s);
  - a thread de submissão fica "preparando", sem nada na placa;
  - depois o device cai (`0x887A0004`), sem TDR do driver.
- Nas duas vezes foi numa transição de cena. Aqui veio logo depois de um intervalo com 1,46 milhão de faltas de página.
- Não existe tempo-limite perto de 40 s no código do runtime. As esperas pela placa são infinitas.

Leitura: as listas deles não são seguras como estão no nosso runtime, e a prioridade das threads não evitou o congelamento. Falta isolar as duas chaves (uma rodada só com `TITLE_HIGHEST`, outra só com as listas) e medir a RAM livre do sistema durante a transição.

## Ordem recomendada

| # | O quê | Custo | Para quê |
| --- | --- | --- | --- |
| 1 | Ligar `VICTORY_TITLE_HIGHEST=-1` e testar as listas de skip deles via `VICTORY_SKIP_FILE` (fora do repositório). **Testado em 29/11: congelou cedo, ver acima.** Isolar as duas chaves. | nenhuma linha de código | congelamento na prisão, 15–30 ms por quadro |
| 2 | Níveis da textura limitados pela próxima textura e pelo menor nível visto | médio | rostos e recortes com lixo |
| 3 | `VICTORY_PATCH` + presets com cortes de qualidade | baixo (código), lista fora do repo | draws por quadro, FPS |
| 4 | Contador de grupos descartados na emulação de mesh | baixo | confirmar ou descartar modelos sumindo |
| 5 | Pouso em paralelo, escrita ao lado e `titlewrite` | alto | `copying back`, custo das guardas |
| 6 | Escritas por views escolhidas por índice | médio | dados de compute perdidos |
