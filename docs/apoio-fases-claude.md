# Apoio às fases (branch `claude/fases-apoio`)

Trabalho feito numa worktree separada, a partir de `37b03b6`, para não colidir com a branch das fases (`codex/rx580-fases`). Cada item traz o que foi medido e em que fase ele entra.

## 1. Quem acessa o que a GPU devolve, por leitura e por escrita (Fase 4)

**Mudança:** `copystat/touch.rs`. O trace de toques (`VICTORY_READBACK_TOUCH=1`) agora separa leitura e escrita pelo parâmetro da exceção de guarda (`ExceptionInformation[0]`: 0 leitura, 1 escrita).
- A linha `readback touch by space` passou a mostrar `title N (read R write W)` por classe de reserva (`crate::spaces`).
- Uma linha nova, `readback title access code=<módulo+offset> read|write`, mostra cada ponto do código do título que tocou primeiro numa página devolvida.

**Rodada:** 01/12, 03:16. RX 580, `--preset low`, sem controle, ~10 min (100 intervalos), sem queda.

| Classe | Páginas vigiadas/quadro | Título lê | Título escreve | Runtime |
| --- | ---: | ---: | ---: | ---: |
| Write-combined (99,5% do retorno GPU→RAM) | 5.636 | **0,00** | 33,1 | 7.993 |
| GPU com cache | 35,5 | 34,2 | 0,24 | 36,4 |

Pontos do código do título:
- **Leitura:** `VCRUNTIME140.dll+0x1dafb`, um `memcpy` que fica na classe GPU com cache.
- **Escrita:** `victory-image+0x75885` e uma função em `0x50e23ed`–`0x50e3f09`. São os toques em write-combined.

**Leitura dos dados:** nesta rodada o título não leu nenhum byte da memória write-combined que a GPU devolve, só escreveu nela. O trace guarda apenas o primeiro toque por página e por armamento, mas como a página é rearmada a cada retorno, isso cobre cada quadro.

**O que isso permite:** retorno sob demanda para a classe write-combined:
1. A cópia fica na VRAM e não é buscada nem pousada a cada quadro. Isso responde por ~152 ms de espera pela placa e ~200 ms da thread de retorno.
2. As páginas do título que a GPU escreveu ficam vigiadas.
3. O primeiro acesso do título, **leitura ou escrita**, busca a página da placa e a pousa antes de liberar.

A escrita também precisa disparar a busca. Uma escrita parcial marca a página como suja, e o refresh seguinte copiaria a página inteira de volta para a GPU, com os bytes antigos do título por cima do que a GPU escreveu. Na medição, isso seriam ~33 páginas por quadro sob demanda, contra ~5.600 páginas pousadas hoje.

### Teto medido: `VICTORY_LAZY_READBACK=ceiling` (só medição)

**Chave:** `host.rs`, em `relay_card_back`. Os pedaços de cópia de cartão na classe write-combined não são buscados nem pousados, e a contagem vai para a linha `the relay left on the card per frame`. **Não é correta**, só mede quanto o retorno sob demanda pode ganhar.

**Rodadas (01/12):** mesmo binário, RX 580, `--preset low`, 10 min cada, captura de quadros, sem queda.

| Faixa 3.000–6.500 draws | Teto | Controle |
| --- | ---: | ---: |
| Intervalos estáveis | 34 | 2 (4 na faixa 1.000–6.500) |
| FPS | **4,5** | 3,1 |
| ms/quadro | **222,9** | 324,3 |
| Preparando (ms) | 111,5 | 161,8 |
| Cópias (ms / MB) | 62,8 / 41,1 | 77,7 / 97,3 |
| GPU (ms) | 98,2 | 115,2 |
| Retorno (ms / MB) | **7,9 / 0,4** | 208,1 / 31,1 |
| Espera da thread de retorno por buscas (ms) | 4,9 | 180,4 |
| Deixado na placa por quadro | 33,3 MB | — |

- O controle bate com as linhas de base anteriores (2,5–3,4 FPS). O teto chegou ao mundo 3D bem antes: 70 intervalos com ≥3.000 draws, contra 13. O carregamento também anda mais rápido.
- **A imagem quebra.** Na mesma cena da prisão, o controle está correto. O teto mostra:
  - rosto preto;
  - geometria da roupa faltando;
  - estilhaços escuros na borda inferior;
  - a vista pela janela trocada por superfícies chapadas;
  - tom azulado lavado em outros quadros.

**Leitura:** o título não lê a memória write-combined, mas o **runtime** lê: são os 7.993 toques/quadro da tabela acima. As cópias de preparação reenviam a sombra em RAM para a placa, e com a sombra velha isso sobrescreve o que a GPU escreveu. O mecanismo completo precisa, além da guarda para o título:
1. tratar as páginas que a GPU escreveu como residentes na placa: não reenviar a sombra delas nas cópias de preparação, ou buscar antes de reenviar;
2. buscar sob demanda só quando um caminho de CPU (título ou leitura do runtime fora das cópias) precisa dos bytes.

O ganho máximo é ~100 ms/quadro (~+45% de FPS) e só vale se o item 1 for resolvido sem reintroduzir a busca por quadro.

### Quem relê o que a GPU devolve (trace com o leitor marcado)

Rodada de 01/12, 13:35, com `VICTORY_READBACK_TOUCH=1`. As cópias do runtime marcam para qual cópia leem (`touch::reading_as`). Dos ~11.000 toques/quadro do runtime em páginas devolvidas:

| Leitor | Páginas/quadro |
| --- | ---: |
| A própria cópia que pousou (refresh dela, merge do fetch seguinte) | ~11.000 (99,7%) |
| Outra cópia na placa | 14 |
| Outra cópia em RAM | 7 |
| Sem marca (texturas, constantes) | 10 |

Por isso o teto quebrou a imagem. A forma correta deixa na placa só o que nenhum outro leitor vê.

### Retorno sob demanda: `VICTORY_LAZY_READBACK=1` (`lazy.rs`, desligado por padrão)

Cada pedaço de 64 KiB de uma cópia na placa passa por três estados:
1. **Observado.** É pousado como hoje, e as páginas pousadas ficam com `PAGE_GUARD`. A leitura da própria cópia (`reading_as`) volta a guarda depois. Qualquer outro primeiro toque torna o pedaço compartilhado: o título, outra cópia, uma textura, uma leitura ou escrita do kernel.
2. **Na placa.** Depois de 3 pousos sem toque alheio, o relay não busca mais o pedaço. Isso só acontece se o pedaço:
   - for write-combined;
   - não aparecer em outro endereço do título (`inplace::mapped_elsewhere`);
   - não tiver uma cópia in place por cima (`shadow::placed_over`).
3. **Compartilhado, de vez.** Um pedaço que estava na placa e passa a compartilhado é buscado no pouso seguinte (`take_fetches`).

Garantias:
- O refresh de uma cópia sobre um pedaço na placa sobe só os bytes que o título mudou (`Shadow::copy`).
- Uma janela com pedaços na placa não é solta antes da busca.
- `watch.rs` recoloca a guarda depois de reproteger um bloco (`lazy::reguard`).
- Uma guarda nossa sem entrada no mapa continua sendo reclamada (`State::ever`).

Rodadas de 01/12, RX 580, 10 min:

| Rodada | Resultado |
| --- | --- |
| 13:57 | Caiu: `0x80000001` numa escrita do título. Uma guarda nossa perdeu a entrada do mapa por corrida, e `watch.rs` apagava as guardas (1.006 perdidas por quadro). Corrigido. |
| 14:10 | Sem queda; 36 MB/quadro ficam na placa. A imagem ainda quebra: parede faltando, cunha escura. Faltava o leitor que a guarda não vê: a mesma página física em outro endereço, ou a GPU lendo in place. |
| 14:26 | Com as checagens de alias. Sem queda, chegou mais longe (6.074 draws), e a captura do mundo parece correta. **Ainda mais lento: 592 ms/quadro**, contra 324 do controle. |

Para onde foi o tempo na rodada de 14:26:
- Refreshes sobre pedaços na placa: 105 ms/quadro (113 chamadas, 12 MB), com ~5.000 faltas de guarda/quadro das leituras da própria cópia (uma exceção e um `VirtualProtect` por página).
- 19 MB/quadro de pedaços compartilhados ainda são buscados, o que mantém a espera da thread de retorno (202 ms de retorno).

Próximo passo (a medir):
- tirar a guarda de um intervalo inteiro antes do refresh da própria cópia e recolocar depois, em vez de uma falta por página;
- deixar um pedaço compartilhado voltar à observação depois de N quadros sem toque alheio.

A chave continua desligada por padrão.

**Onde mexe:** `host.rs` (`relay`, `relay_land`), `shadow.rs` (`card_merge_relay_run`) e `watch.rs` (a guarda). São arquivos que a branch das fases está editando, então o desenho fica aqui para entrar na Fase 4. Antes de virar padrão, falta medir as duas cutscenes: carro e lanchonete.

## 2. Por que `VICTORY_MESH_LEAN=1` impede o jogo de avançar (GPU, antes da Fase 5)

`VICTORY_MESH_LEAN` foi commitado em `31d29f0` e reduz de 4 para 2 os lotes de barreira por draw de mesh emulado. Nas rodadas de 30/11, uma travou no boot e outra perdeu o device.

**Ferramenta nova:** `VICTORY_HOST_MESH=0` (só em builds `diagnostics`, `host.rs` `mesh_shaders`) faz o runtime ignorar os mesh shaders nativos e emular todos, como na RX 580. Assim a emulação roda em placas com mesh nativo, inclusive no WARP com o Agility SDK (SM 6.6).

| Rodada (01/12) | Condição | Resultado |
| --- | --- | --- |
| WARP, D3D12 do sistema (SM 6.5), validação | `MESH_LEAN` | Não chega aos draws de mesh: 2.592 erros `id=699` (tabelas sem limite) e RAM abaixo de 4 GB em ~1 min |
| WARP, Agility (SM 6.6), `HOST_MESH=0`, validação | `MESH_LEAN` | Perfil de dados novo, parado nas telas iniciais (11 draws); RAM abaixo de 3 GB antes de qualquer pipeline de mesh |
| RX 580, validação (sem DRED/GBV), perfil de dados das rodadas que chegam ao mundo | `MESH_LEAN` | 12 min na tela de 11 draws a 30 FPS, a RAM sem subir. **Nenhum erro de validação de severidade 0 ou 1** (fora o `id=962` da biblioteca de pipelines) |
| RX 580, idem | sem `MESH_LEAN` | Passou da tela de 11 draws e entrou no carregamento; o piso de 1 GB de RAM livre encerrou a rodada |

Leitura:
- **O modo enxuto impede o jogo de avançar, e as transições de estado estão corretas**: a camada de validação não acusa nada. O defeito é de lógica.
- Já descartados, lendo o código:
  - o deslocamento da cópia que zera o anel (o `upload_buffer` é um recurso próprio);
  - um cache de argumentos raiz (o `bind_stages` religa as views raiz a cada chamada);
  - um anel não reiniciado (todos os caminhos de reset passam por `HostList::reset`, e as listas cortadas vêm do conjunto reiniciado).
- Próximo passo: comparar a saída dos primeiros draws emulados com e sem o modo (`VICTORY_MESH_OUTPUT_PROBE=1`, `mesh_emul::capture_output`, que já devolve os buffers para `COMMON` antes de copiar) na tela de 11 draws.
- A chave continua desligada por padrão.

**Segurança:** com a camada de validação, a RAM livre no carregamento chega a ~0,7 GB, a mesma faixa do apagão de 30/11. Rodadas com validação na Radeon precisam de um piso de RAM durante a execução; o supervisor `Rodar-Radeon-Lean.ps1` usa 1 GB.
