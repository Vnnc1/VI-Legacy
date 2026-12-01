# Fase 1 — mundo visual funcional (RX 580)

Objetivo: a cutscene de abertura e o começo do jogo com mundo, personagens,
texturas, luz e sombra completos e sem piscadas, independente do FPS (o FPS
fica para uma fase seguinte).

Máquina de referência: Radeon RX 580 2048SP 8 GB (Polaris, SM 6.5, wave64,
sem mesh shaders nem baricêntricas), Xeon E5-2666 v3, 16 GB de RAM.

## 1. Onde estamos (medido)

| Sintoma | Causa encontrada | Estado |
|---|---|---|
| Paredes, chão e partes de objetos escuros ou sumindo | IDs de material escritos no "gêmeo" da profundidade só chegavam à profundidade no fim da lista; desenhos que testam igualdade de profundidade liam o valor antigo | **Corrigido** (`HostList::twin_planes_now`, `VICTORY_PLANE_NOW=0` desliga) |
| Roupa explodindo em triângulos gigantes, torso sumindo | `arrange()` (com `VICTORY_PORT_CONSTANTS=1`) trocava páginas físicas que já tinham conteúdo; o jogo lia zeros (UV = 0, posições lixo) | **Corrigido** (`Section::filled`; 0 desenhos explodidos em 421 contra 1 em 435) |
| Dados de malha/textura velhos depois de carregar | Gravações do DirectStorage em páginas físicas não avisavam a GPU | **Corrigido** (`section_will_write` antes, `section_written` depois; sem custo de FPS) |
| Tomadas inteiras pretas ou cinza depois de cortes de câmera | A escolha automática do produtor da cena HDR pegava passes intermediários | **Corrigido** (`VICTORY_SPATIAL_SCENE_AUTO` agora desligado por padrão; 13 de 60 quadros mortos → 0 de 55) |
| Torso da protagonista sumindo e exterior pela janela virando mancha escura (cena jogável) | A pirâmide de oclusão do jogo (profundidade reduzida ao valor mais próximo por bloco, com reduções entre lanes de uma onda de 64) sai perto demais em alguns quadros, e o descarte do jogo joga fora coisas visíveis | **Corrigido por contorno** (`VICTORY_OCCLUSION_OFF=1`: a pirâmide não é construída e nada é descartado; custa desenhar o que está escondido). O conserto definitivo é achar o erro da redução no tradutor |
| Pele/objetos pretos onde a textura ainda não chegou | Slot de textura sem textura no host lê zeros | **Portado, opcional** (`VICTORY_NEUTRAL_NULL_VIEWS=1` = cinza; `VICTORY_DEBUG_NULL_VIEWS=1` = xadrez magenta). Testado: mais de 8 mil slots cobertos, mas o topo do cabelo da protagonista fica cinza-claro; fora do lançador padrão até a causa (textura do cabelo que não chega) ser resolvida |
| Cabelo pontilhado, piscadas, branco estourado, cena "lavada" | A cena era apresentada **antes** do anti-aliasing temporal e do pós-processamento do jogo (o caminho FSR de 11 passes não funciona aqui) | **Corrigido** (`VICTORY_UPSCALER=6` + `VICTORY_SPATIAL_SCENE_PS=off`): o jogo apresenta a própria imagem final, com TAA, gradação de cor, exposição e profundidade de campo — ver §3.1 |
| Fundo estourado em algumas tomadas, mãos pretas | Não investigado ainda | Pendente |

## 2. Repositórios investigados

Comparação feita por variáveis de ambiente introduzidas em cada commit
visual (os assuntos dos commits divergem entre forks).

**victory-rx580, branch `simo-rx580`** — malhas esticadas perto de NPCs vinham
das cópias de constantes feitas na GPU (`VICTORY_CARD_STEPS`); corrigido lá
com `VICTORY_FILL_TITLE=1`. O VI-Legacy não tem esse caminho; nossa causa
de malha esticada era outra (`arrange`, acima).

**rodrion-vi, branch `motor3-v1`** — o achado mais importante: o jogo escolhe
o upscaler numa função pequena (7 = FSR, padrão no Series S; 6 = o TAA e
upscaler do próprio jogo). Forçar 6 elimina o FSR de 11 passes e devolve o
anti-aliasing temporal. Portado como `crates/victory-loader/src/upscaler.rs`,
verificando a função por hash FNV-1a (nenhum byte do jogo no repositório).
Também traz orçamento de residência RAM/VRAM e luz ambiente direcional
(`VICTORY_AMBIENT_AIR`, `VICTORY_RESIDENCY*`), não portados.

**victory-ka1qux, branch `main`** — texturas substitutas (portado), e ainda:
- `VICTORY_BAKE_SOURCES` (08bb7e6): as texturas de um "bake" de decoração
  (pele, roupa) sobem antes dele; corrigiu pele preta no mundo aberto. ~600
  linhas. **Próximo candidato.**
- `VICTORY_FAULT_SAY`/`VICTORY_SWEEP_SAY` (e1bafc2): o log diz o que deixou
  uma textura preta. Pequeno; útil para diagnóstico.
- `VICTORY_TEXTURE_VIEW_SWEEP` (2e439e1): visões que a fila perdeu são
  encontradas e repostas.
- `VICTORY_FILL_WAIT` (34ee902): preenchimentos esperam voos (uma mancha
  borrada ficava na tela).
- `VICTORY_GUARD_ALIASES` (3f0c244, grande): texturas cuja memória é escrita
  por outros caminhos do host são atualizadas.
- `VICTORY_CASCADE_EXACT` (sombras em cascata exatas em hosts de 32 lanes):
  não se aplica à RX 580 (64 lanes).

**VIctory-Belobug-AMD, branch `main`** — a luz ambiente que segue o céu, o
sombreamento por profundidade (`VICTORY_AMBIENT_SHADE`), a tinta e o
arquivo de ajuste, os gêmeos de profundidade e a luz indireta mínima sem
ray tracing **já estão no VI-Legacy**. Faltam: `VICTORY_TEXTURES=keep|always`
(reenvio quando o streaming reescreve), `VICTORY_LOD_CLAMP` e
`VICTORY_HAIR`.

**VIctory-LITE (`vix0e0e`, branch `main`)** — fork para placas de 4 GB
(exige mesh shaders/SM 6.6, então não roda na RX 580 como está), com muita
lógica de textura aproveitável:
- Portado: `VICTORY_TEXTURE_AWAY_MS` (3000 ms; o slot de uma textura cuja
  memória o jogo desmapeia só fica nulo se ela continuar ausente: o jogo
  desmapeia e remapeia ao mover texturas, e rostos, livros, cartazes e
  mangas piscavam pretos por 0,3-2 s).
- Portado: `VICTORY_STREAM_PRIORITY` (a thread de streaming do jogo, abaixo
  do normal, sobe para acima do normal quando mapeia páginas; modelos e
  texturas chegam mais rápido).
- Portado: `VICTORY_PLACED_NORMAL` (zera o lixo de preenchimento dos
  descritores "placed" antes de compará-los). Medido na abertura: formas
  de visões placed guardadas 63.485 → 21.260 (a mesma textura deixava de
  ser contada três vezes); slots em magenta na mesma faixa (~524 mil), ou
  seja, as texturas ausentes têm outra causa.
- Não se aplica: `VICTORY_TEXTURE_FILL` só corrige o modo
  `VICTORY_TEXTURE_NO_WAIT=1`, que o lançador não usa (aqui a atualização
  espera o remapeamento e nunca envia um buffer vazio).
- Candidatos: `VICTORY_MAPPED_BY_VIEWS` e
  `VICTORY_TEXTURE_SAME` (desempenho), luz da noite e tela do celular
  (`VICTORY_AMBIENT=1.0`, `VICTORY_AMBIENT_FLOOR=0`, `VICTORY_SHADOW_LIFT=0.8`).
- Não se aplica: o envio por fila de cópia própria e `VICTORY_SHOW_AFTER`
  (arquitetura de upload diferente); helper lanes e `log2` já estão certos
  no VI-Legacy. Confirma nossa correção do `arrange` (o LITE também conta
  páginas "não frescas").

**victory-rx580, `simo-rx580` (atualizado em 29/11)**:
- Portado: prioridades das threads do jogo (`SetThreadPriority` interceptado
  no HLE). As 6 threads "idle"/"lowest" do jogo, entre elas o paginador de
  streaming, sobem para "below normal" (lá as cargas atrasavam 1,1 s em
  média e até 4,8 s; `VICTORY_TITLE_PRIORITIES=0` desliga);
  `VICTORY_TITLE_HIGHEST=<-2..1>` rebaixa as threads "highest" (lá
  travavam um i5 de 6 núcleos por 2-17 s; opcional aqui, o Xeon tem 10
  núcleos).
- Portado: listas de pulos na build normal (`VICTORY_SKIP_PIPELINES` e
  `VICTORY_SKIP_FILE=<arquivo>[;<arquivo>]`, um hash por linha, `#` para
  comentários). Testado com a lista de Hi-Z deles (26 passes): **pior** que
  `VICTORY_OCCLUSION_OFF=1` (torso escuro e um triângulo gigante voltam);
  mantido o `OCCLUSION_OFF`. As listas deles não estão no repositório.
- Pendente: `VICTORY_MESH_SLOT_MB` (grupos de mesh emulado acima da
  capacidade do bloco são descartados e modelos somem; lá um desenho pede
  até 1.248 grupos no porto). Aqui o buffer de vértices já tem 32 MB, mas é
  o limite da codificação do ID de vértice (2^23 dwords); um shader com
  256 vértices de 56 dwords cabe ~585 grupos. Aumentar exige mudar a
  codificação no tradutor e no shader de passagem.
- Teste: os lançadores de teste precisam de `VICTORY_KEYS` (ex.:
  `10:Enter,...,100:Enter`) para passar do seletor de conta sozinhos.

## 3. Refatorações grandes (para decidir)

### 3.1 Apresentação pelo caminho do próprio jogo (feito)
Antes a imagem vinha de um atalho: o alvo HDR da cena era capturado antes do
pós-processamento e convertido para SDR pelo nosso compositor
(`VICTORY_SPATIAL_SCENE_PS`). Faltavam TAA, gradação de cor, exposição e
profundidade de campo, e o cabelo ficava pontilhado.

Com `VICTORY_UPSCALER=6` o jogo usa o próprio TAA no lugar do FSR, e a
imagem final dele sai correta. Com `VICTORY_SPATIAL_SCENE_PS=off` ela é a
que vai para a tela. Medido na cutscene de abertura (RX 580, 6 min, sem
TDR): close com luz e profundidade de campo do jogo, pátio e cela com a
exposição certa, cabelo liso.

O único TDR desta fase aconteceu com o atalho desligado **e o FSR ainda
ativo** (o patch do upscaler não tinha sido aplicado por diferença de
hash, já corrigida). Com o TAA do jogo, três execuções seguidas sem TDR.

Pendência vista na imagem final: uma tomada clara demais no começo do
flashback. O torso e a janela errados não eram do TAA: a cena antes dele
já vinha assim; a causa era a pirâmide de oclusão (ver tabela).

### 3.2 Luz indireta sem ray tracing
O jogo calcula luz indireta e reflexos com ray tracing; aqui o construtor
de BVH está desligado e a luz indireta é substituída por uma constante
(luz ambiente). Interiores e sombras de contato ficam planos. Fazer o BVH
funcionar na RX 580 é um projeto grande à parte; o caminho curto é ajustar
a luz ambiente (já existente) por cena.

### 3.3 Streaming de texturas
Durante a cutscene ~13-20 mil slots de textura esperam na fila, e no
momento do "bake" (a composição da pele dos personagens, feita uma vez na
carga) só parte deles está liberada para subir. Uma pele cujas texturas
não subiram antes do bake fica errada pelo resto da sessão.

Feito: os programas de bake passam a ser reconhecidos **pelo que leem**
(uma tabela com registros de 304 bytes + um CBV), não só pelos 4 hashes
conhecidos; as texturas que cada um nomeia (constantes 0x20-0x60 e os
registros que percorre) sobem antes dele (`VICTORY_BAKE_ANY`, ligado;
`=0` volta aos 4). Medido: 2 → 8+ desenhos de bake tratados, 54
texturas nomeadas na abertura. Efeito visível pequeno: o close da
protagonista e o pátio saem certos, mas um personagem do flashback segue
sem textura e um rosto preto continua. A causa desses é outra (a
investigar com `VICTORY_DEBUG_NULL_VIEWS=1`: magenta = textura ausente;
preto que continua preto = não é textura).

Diagnóstico com o xadrez (`VICTORY_DEBUG_NULL_VIEWS=1`, cutscene de
abertura): **é textura ausente (magenta)** a tela do celular, a grama e o
chão do pátio, grades e cercas, decalques na porta e objetos no chão da
cela; **não é textura ausente** o rosto liso ou escuro dos personagens do
flashback (a pele "bakeada" saiu errada, não falta textura) e o rosto
preto. ~524 mil vezes um slot virou magenta contra ~16 mil sem visão
nenhuma (ciano): o problema dominante é o host não ter a textura que a
visão aponta, não slots vazios.

Ainda não portados do ka1qux: servir as fontes do bake mesmo fora da vez
e sem orçamento (`TextureQueue::queued`/`requeue`), e a varredura de
visões perdidas (`VICTORY_TEXTURE_VIEW_SWEEP`).

### 3.4 Verificação de profundidade e da fila de texturas

O passe que adapta a profundidade à resolução da tela já consegue usar a
classe de material escrita na mesma lista de comandos. No teste de
iluminação em WARP, a classe 65 voltou a receber luz. A fila de texturas
também intercala a primeira consulta a um descritor com as revisitas a
descritores anteriores, preservando a preferência do material pedido pelo
desenho. As medições por cena e os controles usados para conferir essas
mudanças estão no [registro das rodadas da RX 580](controles-rx580.md#fase-1--profundidade-e-chegada-das-texturas).

## 4. Ferramentas de diagnóstico desta fase

- `VICTORY_CAPTURE` + `VICTORY_CAPTURE_WORLD=1`: quadros apresentados a cada
  8 a partir do primeiro quadro 3D; `VICTORY_DUMP_TARGETS` salva os alvos
  (albedo, normais, profundidade).
- `VICTORY_MESH_OUTPUT_PROBE=1` com `VICTORY_MESH_PROBE_ONLY=<hash>` e
  `VICTORY_MESH_PROBE_MAX=<n>`: vértices e índices dos desenhos de mesh
  emulados, para achar geometria explodida.
- `VICTORY_DEBUG_NULL_VIEWS=1`: slots de textura vazios em xadrez magenta.
- `VICTORY_SCENE_TRACE=1`: qual fonte foi apresentada em cada quadro.
