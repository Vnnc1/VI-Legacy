# Análise visual da cutscene de abertura — RX 580, `--preset low` (29/11)

Rodada limpa de 15 min (sem mapa de readback, trace ou captura), gravada fora do repositório pelo usuário e cruzada com o log da mesma rodada. Os tempos `mm:ss` são da gravação local, que não entra no repositório (ver [asset-policy.md](asset-policy.md)). Os defeitos são descritos sem falas, nomes ou imagens do jogo.

FPS no período: 1–5, com 1.700–5.400 draws/quadro.

## Resumo por prioridade

| Prio | Defeito visto | Onde aparece | Causa mais provável (evidência no log) |
| --- | --- | --- | --- |
| P0 | Tela branca, depois verde sólido, congelamento de ~42 s e queda do device | 14:10–15:02, na saída da cutscene da sala | Thread de submissão "preparando" por 41,9 s sem nada na placa, depois `device removed`. Sem TDR do driver (nenhum evento 4101/141/117). |
| P1 | Rosto e braços com textura roxa ou arco-íris, blocos pretos, roupas com padrão errado (ver "Correções de textura testadas") | 2:50, 3:00, braços de personagens em 6:10–9:00 | Texturas por índice preenchidas depois do upload, sem aviso: **39.001** re-uploads nesta rodada, 65 ainda mudando na última checagem (400 quadros). Depois disso a textura fica velha para sempre. |
| P1 | Pele cinza e sem textura (braços, mãos), detalhes faltando | Quase toda a rodada, a partir de ~2:00 | `textures picked by index: the card has no room for more; they wait` às 2:00. No fim: 3.857 esperando, 39.560 puladas por memória não mapeada, 58 mil texturas sem cópia na placa. |
| P1 | Roupas "explodidas" em lascas triangulares, faixa triangular gigante cruzando a tela | 3:00–3:20 | Candidatos: os 3 compute shaders que não traduzem (`ceb5eb68cd99cb07`, `6871d6e4b3ac9a10`, `926c46bab3b86bd6`). Se um deles deforma malha (pano ou skin), o buffer de vértices fica com dados velhos. A confirmar com captura de ops. |
| P1 | Iluminação indireta chapada, reflexos ausentes ou errados (lajes rosadas no vidro do corredor) | Interiores, 7:30–9:00 | `the program that activates the screen probes' rays is left out` (GI desligado). Por quadro: 366–579 draws de *hits* de ray tracing descartados e 180–400 estágios do construtor de BVH desligados. |
| P2 | Pipelines que o título pede e não recebe | Rodada toda | Métodos `0x1c8` e `0x218` do device não implementados (`unknown_pipeline` em `device.rs`): mais de 16 mil chamadas, e o título fica sem esses pipelines. O que eles desenham não aparece. |
| P2 | Quadros brancos em cortes, exteriores lavados com névoa clara demais | 1:40, 3:30, 3:50, 14:10 | Exposição se adaptando a partir de quadros pretos ou de carregamento. Composição HDR e névoa a investigar (exposição automática do compositor contra a do upscaler nativo `kind 6`). |
| P2 | Bolhas laranja brilhantes nas paredes, retângulo verde semitransparente no ar, paredes com mosaico de blocos 8×8 | 5:40–7:00 | Sem evidência direta no log. Hipóteses: sprites de luz ou volumétricos sem a profundidade certa, decal com textura errada, mips parciais ou BC com dados incompletos. Precisa de captura do quadro. |
| P2 | `conservative rasterization` pedido em 4 pipelines e ignorado | — | A RX 580 não suporta. Afeta voxelização e oclusão, com risco de buracos de sombra ou GI. |
| P3 | Jogo pausado três vezes com a tela de controle desconectado | 1:50–2:30 | A camada de entrada não informa um controle ao título. |

## Correções de textura testadas (29/11, noite)

Duas chaves novas, ambas **desligadas por padrão**. Cada linha da tabela é uma rodada de 8 min com `--preset low` e captura de quadros, sem controle (a câmera não é repetida entre rodadas).

| Rodada | Chaves | Resultado |
| --- | --- | --- |
| Base | nenhuma | 39.001 texturas mudaram depois do envio. Rosto roxo e arco-íris na cutscene. |
| B | `VICTORY_HEAP_GUARD=1` | 65.656 envios passaram a ser avisados por guarda de escrita; só 8.401 (memória que não é view) continuaram na amostragem, e "mudou depois do envio" caiu para 2.171. **Ainda houve rosto com lixo** num quadro (3603) e manchas escuras recortadas noutros. |
| C | B + `VICTORY_RAM_GATE=local` | **Nenhuma** recusa por falta de espaço (antes: 131.989 texturas recusadas e 61.887 criadas sem os mips maiores). VRAM a 71% do orçamento e faltas de página no mesmo nível. Nenhum rosto com lixo nos quadros capturados. |
| D | C + `VICTORY_MIP_PREFIX=0` e `VICTORY_TEXTURE_DROP_MIPS=0` | VRAM a 88%, e a reserva de RAM voltou a barrar (1.779 recusas, todas por RAM livre). Inconclusivo: a cena com rostos de perto não foi alcançada. |

| F | C + `VICTORY_STALE_TEXTURES=start` (porte do rx580) | **35.615 detilings** tinham uma vizinha nos níveis grandes: 52.509 níveis teriam subido com dados de outra textura e subiram como zeros, com a view limitada aos níveis válidos. Nenhum rosto com lixo nos planos da cutscene inicial, onde o defeito aparecia. Restou um trecho pequeno de ruído colorido num objeto do pátio. 3,2 FPS (309 ms) contra 2,5 na C, dentro do ruído. |

O que a regra de vizinhas faz (`descriptor::host::neighbours`, `texture::held_levels`, `resource::first_held_level`): uma view que começa dentro do espaço dos níveis grandes de outra textura, depois dos primeiros 4 KiB dela, passa a ser a **vizinha** dessa textura, não a substituta. Os níveis da textura mais velha que caem a partir do início da vizinha sobem como zeros, e a view do host recebe `ResourceMinLODClamp` no primeiro nível que é dela. Antes, a vizinha anulava a mais velha, ou a mais velha subia os dados da vizinha nos seus níveis grandes, que são os usados de perto. Limitação: uma view feita antes de a vizinha aparecer só ganha o limite de LOD quando o título reescreve a view; até lá, de perto, aparece preto em vez de lixo.

O que a guarda faz (`watch::guard_texture`): antes de enviar uma textura cuja memória é toda mapeada, os blocos dela ficam somente leitura, pelo caminho do journal (`watch::writes`), para não roubar escritas das cópias de buffer. A próxima escrita do título cai no handler de `watch.rs`, que abre o bloco e avisa `descriptor::host::remapped`, e a textura é reenviada no passe seguinte, sem prazo.

O que a chave da RAM faz (`resource::ram_gates`): a reserva de RAM física (`VICTORY_RAM_RESERVE_MB`, 1.536 MB por padrão em PCs de até 20 GB) só barra texturas quando a VRAM local já passou de `VICTORY_RAM_GATE_PERCENT` (85%) do orçamento. Texturas vivem na VRAM e só vão para a RAM quando ela enche. A linha `room refused ... (by shared memory, commit, free RAM)` agora separa as causas: nas rodadas medidas, todas as recusas eram da reserva de RAM.

Conclusão até aqui: a recusa por RAM parece ser a maior causa visível de pele cinza e de texturas com lixo. A guarda reduz as texturas velhas, mas sozinha não eliminou o defeito. Antes de ligar as duas por padrão, falta uma rodada com controle que repita a cena dos rostos de perto, com e sem as chaves.

## O que fazer em seguida

1. **P0 — travamento na transição.** Reproduzir até a saída da cutscene com `--profile diag --features diagnostics` e capturar `VICTORY_CAPTURE_FRAMES` nos quadros anteriores. O log já registra que a submissão ficou parada 41,9 s antes da queda: falta saber em quê (espera de valor, lock ou cópia). Sem TDR do driver, o mais provável é que a placa tenha ficado sem trabalho e o device tenha sido perdido no encerramento.
2. **P1 — coerência das texturas por índice.** Hoje `draw.rs` reconfere cada textura por amostragem (48 KiB, 5 vezes, até 400 quadros). Trocar por write-watch ou guarda na memória das texturas, como já é feito com buffers (`watch.rs`), para reenviar só o que o título escreveu, sem limite de tempo.
3. **P1 — orçamento de texturas.** Medir quanto a "falta de espaço" contribui para a pele cinza. Testar `VICTORY_BC_MAX_SIDE` menor e priorizar texturas de personagem. A solução de fundo é o P2 do roadmap (texturas esparsas, `TiledResourcesTier = 2`).
4. **P1 — geometria quebrada.** Capturar os ops de um quadro com roupa explodida e conferir se um dos 3 compute shaders descartados escreve o buffer de vértices dessas malhas. Se sim, a tradução deles (P3 do roadmap) passa a ser prioridade visual.
5. **P2 — métodos `0x1c8`/`0x218`.** Decodificar a descrição que o título passa (o log já mostra as palavras) e implementar a criação do pipeline.
