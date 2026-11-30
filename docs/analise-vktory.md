# Análise do VKtory (vktory6/VKtory) — o que é, o que vale para o VI-Legacy

Revisão de 30/11 de um clone raso fora do repositório. Este documento cita só nomes de arquivos, chaves e números publicados pelo projeto (ver [asset-policy.md](asset-policy.md)).

## O que é

- É um fork do VIctory com um **backend Vulkan próprio** (`greenfield/vkback`, ~32 mil linhas) e **memória unificada** (`greenfield/umem`, ~5,6 mil linhas).
- O caminho D3D12 (`crates/victory-gpu`) foi reduzido a ~22 mil linhas, contra ~49 mil aqui.
- **Só roda no Linux, dentro do Wine/Proton.** O renderizador é uma *unixlib* do Wine (`__wine_unix_call_funcs`) que roda do lado Linux.
- **Alvo único e declarado: AMD RDNA4 (RX 9070 XT, 16 GB) com o driver RADV.** O README diz que correções para outras placas, outros drivers ou para o Windows só entram se não atrapalharem esse alvo.
- O histórico público tem 12 commits, todos de 30/11: uma importação de trabalho feito antes em branches privadas.

## Os números deles

| | FPS | Tempo de quadro |
| --- | --- | --- |
| Caminho D3D12 de partida, RX 9070 XT, parado no mundo | ~15 | 62–68 ms (80–85% sincronização de memória) |
| VKtory, cela da prisão | 22–23 | 43–45 ms em média |
| VKtory, cena do barco | 23,1 | média de 43,5 ms, p99 de 164 ms |

Problemas conhecidos, segundo eles: travadas de vários segundos no streaming, faróis sem luz, o mundo estático escurece depois de 30 min, cross-fades de LOD desenham os dois níveis, sem vsync.

## Como a memória unificada funciona (e por que não se transporta)

`greenfield/README.md`:
- **Cada pedaço da memória do título é um buffer da GPU** (`amdgpu` BO), alocado pelo Vulkan como dma-buf exportável e mapeado no endereço fixo do título com `mmap(MAP_FIXED|MAP_SHARED)` do descritor do dma-buf. CPU e GPU veem as mesmas páginas.
- **O endereço na GPU é o endereço do título mais uma constante.** Isso usa buffers esparsos com captura/repetição de endereço, num comportamento do RADV que eles verificaram lendo o código do Mesa. Os shaders leem por ponteiro: `buffer_reference`, via DXIL → `dxil-spirv` → SPIR-V.
- A memória que o título marca como da GPU vai para a VRAM mapeada pela CPU por **ReBAR**.

Nada disso existe para nós:
- O D3D12 no Windows não mapeia memória da placa num endereço escolhido pela aplicação. O mais próximo é importar memória da CPU para a GPU (`OpenExistingHeapFromAddress`/`FromFileMapping`), que é o que o nosso `port.rs` já faz para constantes. Nesse caso os dados ficam na RAM, e a GPU os lê pelo PCIe.
- A RX 580 numa placa-mãe X99 não tem ReBAR.
- Pela tabela deles, ler a memória do sistema pela GPU já é ~12× mais lento em fluxo contínuo (26 contra 313 GB/s) e ~45× mais lento em acesso aleatório num PCIe 4/5. No PCIe 3 da RX 580 seria pior.

Conclusão: a memória unificada deles é a resposta certa para o problema que medimos (`copying back` e `preparing: copies`), mas exige Linux, amdgpu/RADV e uma placa com ReBAR. Não dá para portar para Windows + RX 580. Adotar o VKtory inteiro também não serve: ele não roda no Windows nem é feito para a RX 580.

## O que se transporta

| # | O quê | Onde | Para quê |
| --- | --- | --- | --- |
| 1 | **Memória declarada "só da GPU" pelo título.** No console, a proteção `0x800` sem bits de CPU marca views que a CPU não pode acessar. Tudo o que a GPU escreve ali nunca precisa voltar para a RAM nem ser vigiado. O commit `a84f386` deles tira esse mapeamento da CPU: 650 mil → 296 mil chamadas de `mmap`, 22,0 → 22,7 FPS. Aqui, a `xmem` descarta esses bits (`protect & 0x1ff`), então hoje não sabemos quais são. | `victory-hle` `xmem.rs`, depois `copystat/readback` | Medir quanto do retorno GPU→RAM (~28 MB por quadro) cai nessas views. Se for o grupo A, o corte de cópias deixa de ser heurística e passa a ser uma regra do console. Cuidado: o runtime emula na CPU cópias e preenchimentos da GPU que leem essa memória, então esses caminhos teriam de mudar junto. |
| 2 | **`show_new_later`.** Um slot que mostraria uma imagem criada enquanto lotes enviados antes ainda rodam mantém o conteúdo antigo e só muda depois que eles terminam. Sem isso, a GPU leu memória recém-criada por um descritor reescrito no lugar e o device caiu (`device-loss.md`). A função veio do próprio victory-gpu, e o VI-Legacy não a tem. | `descriptor/host.rs` (`mirror`, `keep_views`) | Candidata para o nosso congelamento de ~42 s seguido de queda do device. |
| 3 | **Views de buffer que não começam em 16 bytes.** O console lê os bytes exatos. O caminho D3D12 anula essas views, e uma malha recebia "índice 0 em todo lugar". A solução deles é copiar os bytes para um lugar alinhado antes de cada uso e devolvê-los depois, no caso de views de escrita. | `descriptor/host.rs` (`buffer_srv`, `buffer_view_ok`) | Aqui o `KLBF_RAW_VIEW_FIX`/`move_raw` já resolve o caso cru no driver AMD nativo. Sobram ~3.600 anuladas em 8 min (views tipadas e estruturadas), que é o nosso P4. |
| 4 | **Regras de trabalho** (`PHILOSOPHY.md`, `docs/AGENTS.md`, 72 notas em `docs/learnings/`): o console é a referência; falha visível em vez de valor padrão silencioso; medições intercaladas A B B A. | docs | Vale para o nosso processo de medição, que hoje compara rodadas que não passam pela mesma cena. |

## Medição de 30/11: em que classe de memória cai o retorno GPU→RAM

As reservas do título agora são classificadas pela proteção do console. A `xmem` informa `victory_gpu::title_space_reserved` e o módulo `crates/victory-gpu/src/spaces.rs` guarda a tabela. A linha `readback by space` do mapa de readback soma o tráfego por classe. A rodada foi de 8 min, `--preset low`, sem controle e com o resto no padrão.

| Classe | Reservado | Busca na VRAM | Pousa na memória do título |
| --- | --- | --- | --- |
| Só da GPU (`0x800`) | 17,2 GB, 1 reserva | 0,00 MB/quadro | 0,00 |
| Write-combined (`0x400`) | 3,0 GB, 3 reservas | ~36,6 MB/quadro (99,5%) | ~27,9 |
| GPU com cache (`0x2000`) | 5,9 GB, 5 reservas | 0,20 | 0,20 |
| CPU com cache | 17,6 GB, 413 reservas | 0,00 | 0,00 |

O item 1 da tabela acima, na forma estrita, **não se aplica**: nenhum byte do retorno cai em memória só da GPU.

O retorno cai quase todo em memória **write-combined**. No console a CPU pode acessá-la, mas sem cache: ela serve para a CPU escrever e a GPU ler, e uma leitura pela CPU é lenta. O VKtory trata essa classe como "nenhum código da CPU lê" (`viewspace.rs`), por convenção, não por garantia de hardware.

A favor dessa convenção pesa o trace de toques de 29/11: o título não leu nenhuma das 10 maiores cópias. O próximo passo é rodar o trace de toques junto com esta classificação e ver se **alguma** leitura do título cai em write-combined. Se nenhuma cair, um retorno sob demanda restrito a essa classe (o item 5b do roadmap) passa a ter base medida, e as poucas leituras que existirem disparariam a busca pela guarda.

### Segunda rodada (30/11, 10 min): o título acessa memória write-combined

Trace de toques (`VICTORY_READBACK_TOUCH=1`) junto com a classificação, com a linha `readback touch by space`:

| Classe | Páginas armadas/quadro | Primeiro toque do título | Primeiro toque do runtime |
| --- | --- | --- | --- |
| Write-combined | 6.027 | 33/quadro (0,55%) | 10.125 |
| GPU com cache | 38 | 37/quadro | 38 |

- O título tocou memória write-combined em 83 dos 105 intervalos. A convenção "a CPU não lê write-combined" **não vale** como regra absoluta para este título.
- Os toques vêm de poucos pontos fixos: um `memcpy` chamado de `0x1f4c75`, uma rotina em `0x75885` e uma função em `0x50e1e9d`–`0x50e3f09`. São candidatos a hooks pontuais.
- **O trace ainda não separa leitura de escrita.** Escrever é o uso normal dessa memória e não exige trazer os dados de volta; só leitura exige. A informação já vem no registro da exceção (`ExceptionInformation[0]`: 0 leitura, 1 escrita) e falta só gravá-la.
- Se a maioria dos toques for escrita, o retorno sob demanda restrito a write-combined fica muito barato: 99,5% do volume de retorno está nessa classe, e a guarda só dispararia nos poucos pontos de leitura.

## O que não se transporta

- `vkback`, `umem` e a *unixlib* do Wine.
- O ray tracing deles roda no tamanho de onda do console numa placa com RT por hardware, coisa que a RX 580 não tem.
- As medições e ajustes feitos para RDNA4.
