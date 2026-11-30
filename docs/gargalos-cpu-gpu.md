# Gargalos de CPU e GPU — RX 580 + Xeon E5-2666 v3, `--preset low` (30/11)

Duas rodadas de 8 min sem controle:
- `11:28`: limpa, com o mapa de readback;
- `12:08`: com `VICTORY_GPU_TIMING=1` + `VICTORY_D3D12_DRED=1`. Nela cada lista roda isolada, então os tempos absolutos de GPU saem inflados; a proporção entre comandos vale.

Os números vêm das linhas por intervalo do próprio runtime, na cena 3D estável.

## Um quadro típico: 3,3 FPS, 303,6 ms

| Onde | Tempo por quadro | Linha do log |
| --- | --- | --- |
| Placa sem nada nosso na fila | **131 ms** (placa ~62% ocupada) | `the card's clock per frame` |
| ↳ porque a thread de submissão está ocupada | 88 ms | idem |
| ↳ porque o título ainda não submeteu | 43 ms | idem |
| Thread de submissão esperando a placa | **99 ms** | `submissions sent ahead per frame` |
| ↳ por "memória do título lida por uma cópia de buffer" | **82 ms**, por ~1 cópia/quadro | `of the waiting for the card in settles` |
| Preparação | 165 ms | linha de FPS |
| ↳ cópias título→GPU | 77 ms, 66 MB | idem |
| ↳ write-watch (≈4.000 consultas ao kernel) | 52 ms | `copies per frame` |
| ↳ guardas | 23 ms | `recording per frame` |
| ↳ texturas | 24 ms | linha de FPS |
| Thread de retorno (paralela) | 203 ms no total, 152 ms esperando a placa copiar pedaços | `the relay per frame` |
| Trabalho da GPU | ~105 ms (rodada normal) | linha de FPS |
| Gravação de listas pelas threads do título | 37.889 chamadas, 547 ms somados entre threads | `recording per frame` |

### O que trava a submissão: uma cópia de 2 KiB

A espera de 82 ms vem de `blocked_by` (`host.rs`). Quando a origem ou o destino de uma `Step::Copy` toca uma faixa declarada para escrita por shaders em voo, a submissão espera. No modo padrão do relay, a espera termina quando as dependências da submissão ficam livres.

No mapa de readback (`CopySource`) aparecem duas origens de 2 KiB que se alternam, com ~0,9 cópia por quadro. Ambas ficaram fora dos oito maiores retornos listados por intervalo. Essa medição deixou em aberto quais bytes da origem mudaram.

O rx580 resolveu o mesmo problema com `VICTORY_FILL_TITLE=2` (`fill_is_titles`): só espera se algum retorno escreveu naquela página nos últimos 600 quadros. Eles mediram 88,8 contra 100,5 ms por quadro.

### Medição por espera na cena da janela

Na RX 580 com `--preset low`, a rodada de 17h45 acompanhou 144 quadros com a câmera parada diante da janela, de `world+224` (exclusivo) a `world+368` (inclusivo). A build com `--features diagnostics` usou `VICTORY_TRACE_COPY_2K=1` e `VICTORY_RELAY_COPY_2K=0`. O diagnóstico observa a decisão a cada reavaliação. A liberação antecipada exige ativação explícita.

| Condição observada | Esperas em que apareceu | Última verificação bloqueada |
|---|---:|---:|
| Origem coberta por uma faixa declarada para escrita, mantida inteira no mapa de retorno | 144 | 144 |
| Destino coberto por uma escrita no mapa de retorno | 0 | 0 |
| Origem coberta por uma peça selecionada para cópia da placa | 0 | 0 |
| Mapa do lote em retorno livre para toda a submissão, com outros itens na fila | 121 | 0 |
| Fila ainda com itens | 144 | 128 |
| Todos os critérios de liberação antecipada satisfeitos | 0 | 0 |

A espera mediana foi de 117,9 ms por cópia. Na última verificação, o mapa estava disponível nas 144 esperas. Em 16 delas, a fila já estava vazia e a declaração sobre a origem ainda segurava a cópia. Esse caminho de `publish_landing_writes` preserva a faixa declarada quando o buffer usa memória do host ou quando o lote está sem plano de comparação na placa.

### Bytes da origem antes e depois da espera

Na rodada de 18h11, o diagnóstico leu os 2.048 bytes na primeira verificação bloqueada e novamente ao sair da espera, antes de executar a cópia. As capturas confirmaram o mesmo enquadramento diante da janela entre `world+304` (exclusivo) e `world+448` (inclusivo). Com `VICTORY_TRACE_COPY_2K=1` e `VICTORY_RELAY_COPY_2K=0`, houve uma espera por quadro. As duas leituras foram completas nas 144 cópias.

| Bytes com valor diferente ao final da espera | Cópias |
|---:|---:|
| 0 | 19 |
| 1 | 28 |
| 2 | 42 |
| 3 | 39 |
| 4 | 14 |
| 5 | 2 |

Em 125 das 144 cópias (86,8%), pelo menos um byte da origem tinha outro valor ao final. Somadas as cópias, mudaram 295 das 294.912 posições comparadas. A mediana foi de 2 bytes por cópia. Cada uma das duas origens apareceu 72 vezes, com 10 cópias idênticas na primeira e 9 na segunda. O campo `src_changed_bytes` conta a diferença líquida por espera. Escritas que repõem o valor inicial entre as leituras ficam invisíveis nessa contagem.

## GPU: ~205 ms na rodada com tempo por comando

| Tipo | Tempo por quadro | Comandos por quadro |
| --- | --- | --- |
| Draws indiretos de mesh (emulados: compute → barreira → draw indexado) | **155 ms (75%)** | ~4.200 |
| Dispatches de compute | 29 ms | ~3.300 |
| Emulação de mesh direta | 17 ms | 360 |
| Draws comuns, cópias, alias | ~7 ms | — |

- Os pipelines mais caros: `ef5409053e14aa82` com 11,7 ms, o compute `7a071f906f98311b` com 8,4 e `b7a81f5b96f4ca93` com 7,5.
- Draws de mesh **sem pixel shader** (`db875f50…`, `6016f52c…`, `8ded0d53…`, `cf9ea039…`, `30332cf8…`) somam ~20 ms. São passes só de profundidade, provavelmente mapas de sombra.
- Cada draw de mesh emulado tem a sua própria barreira entre o compute e o draw. O rx580 agrupa 8 (`VICTORY_MESH_BATCH`): vários computes, uma barreira, vários draws.

## Ordem de ataque

| # | O quê | Ganho esperado | Custo | Evidência |
| --- | --- | --- | --- | --- |
| 1 | **Não esperar cópias pequenas cuja origem nenhum retorno escreveu recentemente.** Port de `fill_is_titles` do rx580; precisa marcar as páginas pousadas com o quadro em que pousaram. | Até ~80 ms/quadro da submissão, menos placa ociosa | baixo | 82 ms medidos, origem fora das cópias devolvidas |
| 2 | Retorno sob demanda para memória write-combined, depois de separar leitura de escrita no trace | Grande parte dos ~200 ms da thread de retorno | médio | 99,5% do retorno nessa classe; o título toca 0,55% das páginas |
| 3 | Agrupar os draws de mesh emulados (uma barreira para vários) | Parte dos 155 ms de GPU | médio | 4.200 draws indiretos/quadro com barreira cada |
| 4 | Patches de qualidade do motor (LOD, sombras do sol) | Menos draws; ~20 ms só nos passes de sombra | baixo (código) | lista do rx580 |
| 5 | Menos consultas ao write-watch (4.000/quadro, 52 ms) | até ~50 ms de preparação | médio | `copies per frame` |
| 6 | Custo por chamada de gravação (~14 µs × 37.889) | CPU das threads do título | a medir | `recording per frame` |

O polimento de texturas e shaders vem depois. Com 3 FPS, cada passe visual novo custa pouco na proporção, e é a sincronização que define o teto.

## Tentativa #3a: menos barreiras por draw de mesh emulado (`VICTORY_MESH_LEAN=1`, 30/11)

O que foi feito (`mesh_emul.rs`, `host.rs`, `draw.rs`), sem mudar a ordem dos comandos:
- um anel de 256 blocos de controle zerados de uma vez por lista, no lugar de uma cópia e duas barreiras por draw;
- os buffers de rascunho ficam em estado de leitura entre um draw e outro;
- uma transição direta "leitura → UAV" no draw seguinte;
- a volta para `COMMON` acontece no `HostList::close`.

O resultado é 2 lotes de barreira por draw em vez de 4 mais uma cópia.

Resultado: **não funciona ainda.**

| Rodada | Chaves | O que aconteceu |
| --- | --- | --- |
| 12:26 | `MESH_LEAN` + `GPU_TIMING` + `DRED` | Ficou 8 min numa tela de 11 draws, sem chegar ao mundo |
| 12:35 | mesmo binário, sem `MESH_LEAN` | Chegou ao mundo (~5.000 draws), como sempre |
| 12:41 | só `MESH_LEAN` | O device caiu em ~4,5 min, ainda no carregamento. O Windows deu como motivo "um comando inválido repassado pelo aplicativo" |

Leitura: alguma transição do modo enxuto supõe um estado que o buffer não tem em algum caminho. Todos os fechamentos de lista passam pelo `close()`, que devolve para `COMMON`, então a causa está em outro lugar. O próximo passo é uma rodada com a camada de depuração do D3D12, que nomeia a barreira inválida. A chave continua desligada por padrão; sem ela, o comportamento é o de antes.
