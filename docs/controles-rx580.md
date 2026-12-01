# Controles de imagem e desempenho na RX 580

## Protocolo

O controle usa o preset `low`, renderização interna a 480p e saída de 1280 × 720. O hardware de referência é um Xeon E5-2666 v3 com 16 GB de RAM e uma RX 580 2048SP com driver 31.0.21924.61 no Windows 10. A rodada mantém os vídeos habilitados e a liberação antecipada da cópia de 2 KiB desligada. Capturas, caches, saves e traces ficam no diretório externo dos testes.

Há duas condições iniciais. A de história copia as preferências do jogador e as configurações locais para um diretório novo, sem os contêineres de progresso da missão. Ela começa na abordagem policial. A de continuação inclui o save da prisão e permite repetir o close e a câmera diante da janela. Carregar essa segunda condição é uma medida independente da passagem entre as cenas.

1. Compilar com `cargo build --profile diag --features diagnostics --locked -p victory`. Fixar o executável, o perfil, o estado inicial do cache e a sequência de teclas entre as repetições. Na máquina de referência o lançador supervisiona perda de dispositivo e tempo de execução.
2. Registrar `VICTORY_FRAME_TIMES`, `VICTORY_CAPTURE` e `VICTORY_CAPTURE_WORLD=1`. O primeiro quadro com 500 desenhos indica o início do trabalho 3D. A imagem identifica a cena e a tomada.
3. Usar `Get-SceneSheet.ps1` para escolher tomadas e `Find-SceneFrame.ps1` para localizar candidatas na repetição. Conferir visualmente as duas extremidades e a sequência entre elas antes de medir. Menus, créditos e carregamento têm números próprios.
4. Usar `Measure-Scene.ps1` para calcular FPS pela duração acumulada, a mediana e o percentil 95 dos intervalos entre apresentações do título. O primeiro quadro marca o início da janela. Seu intervalo anterior fica fora da conta. Uma lacuna no CSV invalida a medida. Esses tempos incluem o custo de captura e não medem quando o monitor exibiu cada quadro. [Definições de métricas de apresentação](https://github.com/GameTechDev/PresentMon/blob/main/README-CaptureApplication.md)
5. Registrar separadamente a saída da lanchonete, a entrada na prisão e uma resposta a comando de jogo. Uma parada pelo tempo-limite só estabelece até onde a execução chegou.

As ferramentas ficam em `tests/hardware`. `Invoke-SceneTrial.ps1` aceita um executável, o jogo, um cache, uma semente de saves e um diretório de resultados novo. Salva os hashes de entrada, a configuração, os tempos e o resultado do processo. `Test-SceneTools.ps1` verifica as estatísticas, a seleção dos quadros e a correspondência de imagens com dados sintéticos.

Para reproduzir o cache, criar uma cópia externa do cache aquecido antes de abrir o jogo e iniciar cada condição com os mesmos arquivos. Na máquina de referência, as entradas endereçadas por conteúdo admitem hard links porque o conversor publica arquivos novos por renomeação. A biblioteca de pipelines e suas listas recebem cópias privadas. O primeiro estado fixado tinha 155.075 entradas de shader, somando 5.261.536.470 bytes. As rodadas guardam o identificador desse estado em `trial.json`.

## Observações de 30 de novembro de 2026

A exploração inicial partiu de `31d29f0`. Um perfil inteiramente vazio chegou às telas de configuração e avisos. A repetição com as preferências copiadas e sem progresso de missão alcançou a abordagem policial. No primeiro controle exploratório, os quadros 3068 a 3108 cobriram 40 intervalos durante a conversa junto ao carro. A média foi 1,50 FPS, a mediana 602,58 ms e o percentil 95 foi 1101,28 ms. O cache nesta exploração era o cache aquecido de uso local.

Na mesma execução, a lanchonete ficou reconhecível nos quadros 4188 a 4220. Foram 2,29 FPS, mediana de 357,79 ms e p95 de 1025,28 ms. Na janela da prisão, os quadros 4348 a 4492 renderam 3,15 FPS, mediana de 307,28 ms e p95 de 443,24 ms. A execução foi encerrada pelo operador do teste após atingir essas marcas.

Na entrada da lanchonete, em sete capturas entre 4092 e 4132, praticamente toda a região central tinha os três canais RGB em 230 ou mais, na escala de 0 a 255. A região exclui 10% no topo e na base e 5% nas laterais. O intervalo de 4084 a 4132 durou cerca de 19 s. Essas imagens servem para verificar a duração do clareamento e a recuperação do interior sob cada ajuste gráfico.

A suíte do workspace expôs uma divergência no teste que cria 20 mil descritores em endereços diferentes. O runtime normaliza dois campos de preenchimento antes de identificar a forma do descritor. A expectativa do teste passou a considerar essa normalização e continua conferindo todos os campos ativos. Na repetição, 617 testes passaram e 13 ficaram ignorados. O mesmo teste também passou em processo separado com `VICTORY_PLACED_NORMAL=0`.

O primeiro controle com cache fixo alcançou a janela, porém grandes superfícies cobriram o pátio. A câmera respondeu à entrada programada de giro e mostrou a lateral dos beliches. Nessa condição visual, o PresentMon do driver AMD registrou 149 apresentações na mesma swap chain e 148 intervalos de exibição. A média efetivamente exibida foi 3,737 FPS com p95 de 400,09 ms. Entre os quadros 4742 e 4889, alinhados pelos relógios do Windows, o runtime registrou 3,735 FPS com p95 de 367,38 ms. A proximidade das médias valida a medida de FPS nesse trecho. O tempo até a exibição também entra na análise das travadas.

### Repetição com cache fixo

Os controles B e C usam o mesmo executável, cópia inicial das preferências, sequência de entrada e estado inicial de cache. Os limites abaixo seguem a ação na imagem. A duração de uma tomada varia entre execuções. A coluna p95 mostra o intervalo abaixo do qual ficam 95% dos tempos medidos.

| Tomada | Controle | Quadros do título | FPS médio | Mediana (ms) | p95 (ms) |
| --- | --- | --- | ---: | ---: | ---: |
| Carro, mãos levantadas | B | 3031–3055 | 1,79 | 502,05 | 861,21 |
| Carro, mãos levantadas | C | 3041–3057 | 1,75 | 443,13 | 1184,64 |
| Lanchonete, do celular à transição | B | 4247–4319 | 1,68 | 421,24 | 1479,44 |
| Lanchonete, do celular à transição | C | 4273–4361 | 1,73 | 434,78 | 1467,44 |
| Prisão, janela antes do giro (Windows) | B | alinhados a 4742–4889 | 3,74 | 255,49 | 400,09 |
| Prisão, janela antes do giro (Windows) | C | alinhados a 4743–4874 | 3,36 | 288,88 | 377,71 |

No segundo controle o pátio estava visível e havia polígonos espúrios menores. O giro programado deslocou a janela à esquerda e trouxe os beliches para o centro. Os 132 intervalos de exibição medidos pelo Windows deram 3,363 FPS. O registro interno deu 3,361 FPS no mesmo trecho. A diferença de visibilidade entre os dois controles impede usar a variação de FPS da prisão como ganho de uma intervenção. As comparações seguintes devem guardar o enquadramento e registrar se o pátio e as personagens aparecem.

A Fase 0 fecha com duas travessias automáticas completas das cenas até o controle da câmera na prisão. As duas execuções chegaram ao limite programado de 17 minutos, sem perda do dispositivo registrada pelo supervisor. A saturação da lanchonete, as superfícies espúrias e o custo dos quadros são pendências de renderização.

## Fase 1 em investigação

O teste `VICTORY_VOLUMETRICS=low` solicita o nível nativo mais baixo de iluminação e amostragem volumétrica no perfil Series S. A preparação verifica a identidade da build e as duas leituras do gerenciador de configurações. O cache usa um diretório próprio. A ausência da variável mantém a seleção do título. A origem dos dois parâmetros é o código do [VIctory-Hydra](https://github.com/ToLIManl/VIctory-Hydra/blob/47c7e3b6a6ec988bf352b12a43d4c63f2c1e9486/crates/victory-loader/src/engine.rs).

Dois experimentos independentes usam `VICTORY_LOD_SCALE=0.25` para a distância de detalhe do mundo e `VICTORY_SHADOW_RES=1024` para o limite de resolução dos mapas de sombra no seletor nativo. Cada combinação tem seu próprio cache de imagem preparada. No início da execução pelo adaptador de software do Windows, a escala de detalhe passou de 1,00 para 0,25 com o ajuste nativo. Alterar somente o XML de uma cópia das preferências manteve o valor inicial do motor em 1,00. A qualidade de amostragem volumétrica passou de 1 para 0 e a iluminação já estava em 0 no controle. O limite das sombras apareceu como 1024 nas quatro entradas do seletor. Estas observações verificam a configuração antes de medir seu efeito visual e de desempenho na Radeon.

Na primeira passagem com o executável da Fase 1 e a qualidade nativa, a tomada do carro rendeu 1,93 FPS nos quadros 2907–2923. A última captura, 4043, mostra o início do interior da lanchonete. Após o quadro 4044, o driver retornou `DXGI_ERROR_DEVICE_HUNG` (0x887A0006). Havia 19 submissões e 110 listas no grupo reportado. A rodada estava com a redução volumétrica desligada. O registro dessa passagem não identifica o comando que travou a GPU.

Para diagnóstico, a ferramenta de hardware aceita `-StopOnD3DError` com `VICTORY_D3D12_DEBUG=1`. Ela guarda a primeira mensagem de severidade de erro e encerra seu próprio processo de teste. `Test-ValidationTrial.ps1` exercita aviso, erro e perda de dispositivo usando um processo sintético. Para medir cada tomada, `Measure-Scene.ps1 -Work` acrescenta o número médio de desenhos e os tempos e volumes médios de envio e retorno por quadro. As operações de cópia podem ocorrer em paralelo.

Na lanchonete há pelo menos dois defeitos que precisam de verificação independente. Na passagem B faltam partes do tronco da personagem em pé nos quadros 4263 e 4279. Na passagem C, o fundo estoura no quadro 4289 e volta a ficar escuro no 4297. Nos dois controles o último quadro da transição tem 100% das amostras quase brancas. Para distinguir a transição de um clarão no meio da tomada, `Measure-SceneExposure.ps1` informa a porcentagem por captura, mantendo o número do quadro. Mede uma grade de 80 × 48 pontos no centro da imagem e conta os que têm os três canais RGB em 230 ou mais. No 4289, esse valor é 57,86%. A inspeção das imagens continua necessária para comparar a presença da personagem e do fundo.

Nas sete amostras do controle B e nas nove do C dentro dessas tomadas, os motivos registrados para descarte por falta de pipeline foram a construção de BVH e o sombreamento dos resultados de ray tracing. A origem da malha incompleta continua aberta. Nesses mesmos intervalos os contadores de memória registraram 1.214 recriações de texturas em 36,1 s em B e 2.867 em 43,0 s em C. O contador de pedidos recusados mesmo com os mips maiores removidos avançou 0 em B e 1.387 em C. As rodadas terminaram na prisão.

### Perda de sinal na rodada de diagnóstico

Em 30/11, a execução física iniciada às 20h26, com qualidade nativa, DRED e camada de validação D3D12, perdeu o sinal em todos os monitores e exigiu reinicialização manual, segundo o operador. O último quadro salvo foi o 3024. A liberação antecipada de 2 KiB estava desligada. O log preservado contém avisos de validação, termina sem erro D3D12 de severidade 0 ou 1 e sem relatório final de remoção. O Windows registrou os eventos 41 e 6008 após reiniciar, com código de bugcheck zero no evento 41. Esses registros deixam a causa em aberto. A rodada é uma falha de estabilidade. Os ensaios automáticos na Radeon foram suspensos e a Fase 1 segue aberta.

A última amostra do processo registrou 378 MiB de RAM livre no PC e 4.023 MiB disponíveis para comprometer. Houve dois avisos D3D12 sobre o tamanho do heap de descritores (1013) e três sobre valores de limpeza de render targets (820). São os últimos dados diagnósticos preservados, insuficientes para atribuir a perda de sinal à memória ou a um comando específico.

### Queda de RAM ao carregar a primeira cena

O menor valor preservado no ensaio que exigiu reiniciar foi **263 MiB**, cerca de 78 segundos antes da última amostra de 378 MiB. A última captura mostra a policial na primeira cena. Os controles B e C chegaram a 226 e 277 MiB no primeiro quadro com pelo menos 500 desenhos e depois completaram as duas cenas e chegaram à prisão. O outro ensaio que perdeu o dispositivo chegou a 315 MiB cedo e a última amostra antes da falha na lanchonete registrou 897 MiB. A pressão ocorreu nos quatro ensaios. O registro do Windows no intervalo do apagão contém os eventos 41 e 6008 após o reinício. A causa imediata do apagão permanece indeterminada. [Documentação do evento 41](https://learn.microsoft.com/en-us/troubleshoot/windows-client/performance/event-id-41-restart)

| Ensaio com validação, hora local | RAM disponível | Memória privada do processo | Cópias de buffers no PC | Janelas incluídas nessas cópias | Texturas do host | Memória compartilhada reportada por DXGI |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 20h28min37s, antes de entrar na cena | 2.187 MiB | 10.584 MiB | 36 MiB | 36 MiB | 2.861 MiB | 1.049 MiB |
| 20h28min47s, primeiro quadro com pelo menos 500 desenhos | 263 MiB | 15.457 MiB | 2.994 MiB | 2.488 MiB | 3.533 MiB | 4.558 MiB |
| 20h30min05s, última amostra | 378 MiB | 17.788 MiB | 3.364 MiB | 2.852 MiB | 3.006 MiB | 5.911 MiB |

Em aproximadamente 11 segundos as cópias de buffers cresceram 2.958 MiB e a memória compartilhada reportada pelo driver cresceu 3.509 MiB. Os contadores se sobrepõem. O código de `shadow::loose` cria buffers de memória do sistema acessíveis pela GPU para endereços fora de buffers conhecidos. As janelas têm grade padrão de 4 MiB e a última amostra registrou 1.680 MiB em janelas usadas por pelo menos um pedido sem comprimento. Texturas, cópias de buffers e outros consumidores concorrem pela RAM. O controle de admissão de texturas indexadas cobre parte dessas alocações. O log registra 65.772 pedidos de slots recusados até a última amostra e ainda havia 2.195 MiB entre o uso local da GPU e o orçamento DXGI. Os dados descrevem a pressão e o caminho de alocação, sem atribuir toda a queda a um único consumidor.

`./tests/hardware/Read-TrialMemory.ps1 <diretório-do-ensaio>` alinha cada amostra periódica ao último present anterior. O supervisor também aceita `-MinAvailableMiB` e `-MinCommitMiB` em conjunto. Ele verifica o Windows antes do lançamento, mede novamente a cada espera de 200 ms e encerra o processo filho ao atingir qualquer piso ou perder a leitura durante o teste. Grava as amostras em `host-memory.csv` e a razão da interrupção em `exit.json`. O supervisor usa o limite global de commit menos o total comprometido do Windows. O contador interno do jogo consulta a margem de commit disponível para o processo. [Contadores de memória do Windows](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-performance_information)

### Perfil de texturas compactas

`--compact-textures` seleciona para a cópia de PC os mips existentes de até 512 px nas texturas de material 2D BC elegíveis. Texturas sem cadeia de mips, multisample, arrays e recursos que o renderizador escreve mantêm os critérios originais. A seleção ocorre depois da leitura do pacote do título. Quando o layout permite e a leitura por prefixo está ativa, o port lê para a conversão apenas a parte que contém os mips usados. A resolução da cena continua sendo definida por `--preset`.

No Xeon, um teste sintético usou cadeias de 13 níveis de 4096 × 4096 em BC1 e BC7 com layout de blocos de 64 KiB. A comparação de bytes conferiu todos os níveis de 512 até 1 px. A tabela mostra a mediana de nove passagens pela rotina de reorganização de blocos em CPU, com a entrada em RAM, uma passagem de aquecimento e ordem alternada. Disco, descompressão do pacote, driver e desenho da cena ficam fora desse tempo.

| Fonte sintética | Cadeia inteira, 4096 px | Perfil de 1024 px | Perfil de 512 px |
| --- | ---: | ---: | ---: |
| BC1, prefixo de origem / tempo | 10.944 KiB / 1,485 ms | 704 KiB / 0,078 ms | 192 KiB / 0,018 ms |
| BC7, prefixo de origem / tempo | 21.888 KiB / 5,475 ms | 1.408 KiB / 0,129 ms | 384 KiB / 0,029 ms |

Na build de diagnóstico os contadores registram as alocações bem-sucedidas de texturas 2D BC amostradas cujo maior lado original tem pelo menos 4096 px. Uma recriação conta como nova alocação. Há contadores distintos para o tamanho efetivo da cópia, o volume lido da origem e o tempo das atualizações, incluindo espera por locks. Eles permitem verificar se a cena realmente usa essas texturas.

### Retomada na RX 580 com margem de memória

Após 30 minutos do reinício, duas rodadas de até um minuto usaram o mesmo executável, preferências, sequência de entrada e instantâneo inicial do cache. A camada D3D12 de validação e o DRED estavam desligados. O piso de RAM disponível era 5.120 MiB e o de margem global de commit, 6.144 MiB. Antes da segunda execução, uma tentativa foi barrada com 9.143 MiB pela verificação inicial de 9.216 MiB. A segunda execução usou o supervisor numa instância PowerShell a menos e manteve os mesmos pisos.

| Medida | Controle, `--preset low` | Mesmo preset com `--compact-textures` |
| --- | ---: | ---: |
| RAM disponível antes de iniciar / ao parar | 9.472 / 5.106 MiB | 9.290 / 5.105 MiB |
| Tempo entre a primeira e a última leitura do supervisor | 21,1 s | 20,4 s |
| Último quadro registrado | 322 | 307 |
| Textura BC com lado de origem ≥ 4096 px, última amostra | 1 alocação, 11,25 MiB | 1 alocação, 11,25 MiB |
| Bytes de origem lidos pela rotina de atualização dessa classe até a última amostra | 0 | 0 |

O port carregou uma textura BC7 de 2048 × 128 como 512 × 32 na execução compacta. A única alocação da classe ≥ 4096 px ainda tinha lado maior que 1024 nas duas execuções. O registro agregado guarda o tamanho da alocação e deixa em aberto qual critério preservou esse recurso.

O supervisor encerrou as duas execuções ao atingir o piso de RAM, durante o carregamento. As 23 capturas de números coincidentes, do quadro 1 ao 304, eram pretas em ambos os perfis. Os quadros periódicos de diagnóstico 294 e 296 registraram 322 e 320 MiB de texturas do host e 898 MiB de memória da GPU compartilhada em ambos. As execuções começaram com 182 MiB de diferença na RAM disponível. Essas amostras só caracterizam o carregamento. A imagem e os FPS das duas cutscenes e da prisão continuam pendentes no perfil compacto. O Windows não registrou nova reinicialização ou reset de driver no intervalo e a Radeon terminou com estado OK.
### Pré-aquecimento por cena

Os dois controles começaram com 155.075 entradas no cache de shaders em disco. A biblioteca de pipelines identificou 3.107 chaves de uso anterior para priorizar enquanto o título cria os pipelines. A CLI `victory translate --warm-cache` também permite preparar os shaders reconhecidos antes de abrir o jogo. Uma tradução em disco, um pipeline pronto no driver e uma textura residente na placa são três estados distintos.

As medidas abaixo usam `tests/hardware/Measure-SceneStreaming.ps1` nas seis janelas de quadros da seção “Repetição com cache fixo”. Cada relatório entra somente se os dois extremos do período estiverem dentro da tomada. A rotina de texturas registra os tempos somados de todas as threads e imprime a linha a partir de 1 ms por quadro. As duas últimas colunas são medianas dos relatórios impressos. Elas podem incluir trabalho simultâneo.

| Tomada | Controle | Quadros cobertos pelo contador de pipelines | Maior espera média reportada por pipelines (ms/quadro) | Atualização de texturas (ms/quadro) | Dentro da atualização, espera pelo remapeamento (ms/quadro) |
| --- | --- | ---: | ---: | ---: | ---: |
| Carro | B | 12 | 0,0 | 195,6 | 177,2 |
| Carro | C | 9 | 0,0 | 200,6 | 159,6 |
| Lanchonete | B | 59 | 0,0 | 218,8 | 167,4 |
| Lanchonete | C | 67 | 0,0 | 237,4 | 216,3 |
| Prisão | B | 126 | 0,0 | 22,4 | 0,0 |
| Prisão | C | 97 | 0,0 | 17,2 | 0,0 |

A coluna de pipelines tem precisão de 0,1 ms. Fora dessas tomadas, o maior relatório chegou a 24,2 ms/quadro em B e 26,6 em C. Ambos os controles já tinham cache aquecido. Permanece em aberto o benefício da preparação em uma primeira execução com cache vazio. Nos quadros da prisão, os contadores por apresentação mediram 155,7 e 180,0 ms/quadro de cópias GPU → CPU, respectivamente.

Um teste de pré-carga de texturas deve identificar quais mips de material a próxima tomada realmente usa, separar a primeira transferência das atualizações repetidas e comparar com o streaming atual. Para avaliar o resultado, registrar duração do loading, p95 dos quadros, presença das texturas nas capturas e menor margem de RAM e VRAM. Uma barra pode contar preparações concluídas após definir esse conjunto. A origem das esperas de animação ainda precisa de medição própria.

### Listas de comandos da abertura

No controle de abertura, o primeiro relatório contou 635 listas nativas vivas, 620 delas ainda sem reset. A variação acumulada de memória privada durante as chamadas de criação foi de 764 MiB e inclui alocações concorrentes. O experimento `VICTORY_DEFER_TITLE_LISTS=1` cria a lista nativa e seu alocador no primeiro uso. Fechar e reiniciar uma lista vazia do título preserva seu estado sem alocar esses objetos. A opção é desligada por padrão.

No teste sintético com o adaptador de software WARP, o jogo simulado criou e fechou 632 listas e depois usou 12 para escrever 12 valores distintos. O controle criou as 632 listas nativas. O experimento criou zero antes das gravações e 12 após as submissões. Os 12 valores lidos foram idênticos nas duas condições. Outro teste submeteu uma lista vazia e verificou uma escrita após seu reset. Na tentativa de medir a abertura real na Radeon, havia 9.083 MiB de RAM disponível, abaixo dos 9.216 MiB definidos para iniciar o jogo.

### Carregamento antecipado experimental

Com `--preload-assets`, antes de executar o título o port lê blocos de 256 KiB dos pacotes de texturas, shaders, animações, cenário e packs. O primeiro carregamento usa até 1 MiB por pacote. Nas partidas seguintes, começa pelos primeiros blocos que o DirectStorage leu com sucesso, até 8 MiB por pacote. O console informa quantos blocos foram lidos. O histórico fica no cache local por build, nome do pacote, tamanho e data de modificação.

Durante a partida, uma thread consulta a sequência aprendida e adianta até quatro blocos por lote. Na primeira partida, duas leituras contíguas permitem antecipar até dois blocos seguintes. O intervalo mínimo entre lotes previstos é 50 ms. O buffer de leitura usa 256 KiB. O Windows administra a permanência desses dados no cache de arquivos. O contador `prefetched archive blocks requested by title` identifica pedidos posteriores que coincidiram com blocos antecipados recentemente. [Cache de arquivos no Windows](https://learn.microsoft.com/en-us/windows/win32/fileio/file-caching)

Dois quadros consecutivos com até oito desenhos e oito despachos de computação abrem uma janela de preparação gráfica. Nesse período, a fila pode admitir pipelines adicionais, com no máximo quatro trabalhos pendentes no momento da admissão. A apresentação pode esperar a próxima conclusão por até 24 ms, com orçamento acumulado de dois segundos por período leve. O passe adicional de texturas percorre os descritores de materiais já mapeados, com orçamento de 16 MiB e 64 ms entre verificações. Duas apresentações recentes de até 32 ms permitem um lote menor, de 2 MiB e 3 ms. Uma operação individual já iniciada pode exceder o orçamento de tempo.

A preparação extra consulta a margem de memória. A admissão requer mais de 5.184 MiB físicos e 6.208 MiB de margem de commit reportada ao processo. O trabalho gráfico adicional também considera os orçamentos local e compartilhado do DXGI. Esses controles complementam o supervisor externo dos ensaios físicos. O desenho da cena, o preenchimento dos recursos dinâmicos e a sincronização exigida pelo jogo continuam ocorrendo durante a execução.

Em três aberturas com o jogo real e o WARP 1.0.22, o executável, o save e o estado inicial do cache de shaders e pipelines foram os mesmos. A terceira recebeu apenas o histórico de leituras da primeira como diferença adicional.

| Condição | Leitura antes de iniciar o jogo | Observação na abertura |
|---|---:|---|
| Primeira execução com a opção | 5 MiB | Aprendeu 526 blocos distintos de `shaders.rpf`. O jogo voltou a pedir pelo menos um bloco antecipado. |
| Controle com a opção desligada | 0 MiB pelo pré-carregador | A validação gráfica chegou ao mesmo ponto das outras execuções. |
| Execução com histórico | 12 MiB | Leu 8 MiB de `shaders.rpf` e 1 MiB de cada um dos outros quatro pacotes antes do jogo. Durante a abertura, a leitura em segundo plano registrou mais 8 MiB e o jogo pediu pelo menos dois blocos antecipados. |

O WARP parou nas três condições ao validar uma tabela de buffers constantes sem limite de descritores (D3D12 699), antes de produzir imagens das cenas. Os contadores medem leituras concluídas e coincidências com pedidos posteriores. A redução de espera por quadro, os materiais visíveis e a estabilidade no carro, na lanchonete e na prisão continuam pendentes. O supervisor da RX 580 bloqueou a abertura física com 7.670 MiB de RAM disponível, frente aos 9.216 MiB de margem inicial do ensaio.

Nos testes automáticos, os 18 casos de DirectStorage passaram, incluindo a entrega dos bytes e a reutilização do histórico. Com a opção ligada no WARP 1.0.22, o módulo gráfico passou em 173 casos e tinha seis testes ignorados. Na suíte ampliada, o teste de diagnóstico de pilha `unwinds_like_the_system_walk` falhou ao obter a pilha de referência do Windows. A falha também foi reproduzida com um binário da mesma máquina compilado às 19h03, anterior ao pré-carregamento.

### Espera de materiais durante o remapeamento

Nos controles físicos B e C, a mediana reportada de espera das texturas pelo remapeamento foi de 177,2 e 159,65 ms por quadro no carro, 167,4 e 216,3 ms na lanchonete e 0,0 ms na prisão, somando as threads. Esses registros são anteriores ao ajuste e servem como referência para a comparação por tomada.

Com `--preload-assets`, uma leitura direta da cadeia de mips que cabe numa região de 4 MiB pode prosseguir enquanto o XMem altera outra região. O port protege toda a extensão afetada, inclusive as pontas de uma vista que o Windows desmonta e que o XMem recria. Leituras ou mudanças que cruzam a divisão usam proteção ampla. Duas regiões que compartilham uma das 64 travas também esperam. [Desmapeamento de vistas no Windows](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-unmapviewoffile2)

Num teste de CPU com uma descrição de textura registrada pelo port e dados sintéticos idênticos, uma thread manteve a trava de outra região por 40 ms. Em nove repetições por condição, a espera mediana pela leitura foi de 40,797 ms no controle (40,212 a 40,932 ms) e 0,013 ms com o ajuste (0,012 a 0,014 ms). Os 2.048 bytes produzidos pela conversão da textura foram idênticos nas 18 execuções. O teste também exigiu bloqueio para a mesma região, para uma colisão entre travas e para operações que atravessam uma divisão. Um segundo teste exercitou mapas físicos reais do Windows, lendo a página vizinha enquanto o XMem desmontava e recriava a vista.

O relatório por tomada `Measure-SceneStreaming.ps1` passou a contar as leituras que conseguiram uma trava enquanto havia uma alteração ativa em outra região. Ele só inclui intervalos integralmente contidos nos quadros selecionados. Nos logs anteriores, o campo de contagem fica vazio. O DirectStorage também passou a comparar o instante de conclusão da leitura antecipada com o início da leitura normal do jogo. Uma notificação antiga que aguardava na fila já não pode virar um acerto por atraso do observador.

Na repetição com WARP 1.0.22 e Direct3D do sistema, a etapa de abertura leu 5 MiB em 35,2 ms sem histórico e 12 MiB em 52,8 ms com histórico. Ao todo, o observador confirmou pelo menos 4 e 32 blocos, respectivamente, concluídos antes da leitura normal. As três condições, incluindo o controle sem a opção, chegaram ao erro de validação 699 antes das cutscenes. As durações acima medem somente o pré-carregador de arquivos. Na verificação para a RX 580, o Windows reportou a placa em estado OK e 7.402 MiB de RAM disponível, abaixo dos 9.216 MiB de entrada do ensaio físico.

### Abertura no adaptador de software com o Agility SDK

Uma sondagem confirmou Shader Model 6.5 no WARP 1.0.22 usando o Direct3D do sistema e 6.6 ao carregar o Agility SDK 1.620.2 ao lado do executável. Uma build de diagnóstico separada usou este último caminho com WARP, validação D3D12, parada no primeiro erro e os mesmos pisos de RAM e commit. As três rodadas usaram o mesmo executável, save e instantâneo inicial dos shaders e pipelines. C e D também começaram com o mesmo histórico de 526 blocos do pacote de shaders. [Carregamento local do Agility SDK](https://devblogs.microsoft.com/directx/gettingstarted-dx12agility/)

Para reproduzir o teste em software, a build usa as features Cargo `diagnostics,agility`, com `d3d10warp.dll` junto ao executável e `D3D12Core.dll` e `d3d12SDKLayers.dll` na subpasta `D3D12`. No `Invoke-SceneTrial.ps1`, as opções do ensaio foram `VICTORY_D3D12_WARP=1`, `VICTORY_D3D12_DEBUG=1` e `VICTORY_SHADER_MODEL=6.6`, com `-StopOnD3DError -MinAvailableMiB 5120 -MinCommitMiB 6144`. A confirmação do adaptador e do modelo de shader fica no `stderr.log`.

| Condição | Pré-carregamento de arquivos | Blocos confirmados antes da leitura normal | RAM disponível ao iniciar / ao parar |
|---|---:|---:|---:|
| B · controle | Desligado | — | 7.394 / 4.945 MiB |
| C · pré-carregamento | 12 MiB em 48,6 ms | ≥ 32 | 7.134 / 4.912 MiB |
| D · pré-carregamento e criação adiada de listas | 12 MiB em 52,2 ms | ≥ 32 | 7.204 / 5.076 MiB |

C registrou dois pipelines adicionais admitidos durante o carregamento e 18,7 ms concedidos à compilação em quadros leves. D também registrou dois pipelines adicionais. A validação permaneceu ativa e o supervisor encerrou as três execuções pelo piso de 5.120 MiB de RAM. Os quadros capturados 1, 2, 4 e 8 foram inteiramente pretos e idênticos em todos os pixels nas três condições. O primeiro intervalo de diagnóstico de C e D registrou zero leituras de texturas durante um remapeamento disjunto. Nesse trecho não houve evidência de benefício visual, de ganho de FPS ou de que adiar listas permitisse entrar na cena. A aprovação continua dependente de capturas e tempos de quadro do carro, da lanchonete e da prisão.

### Espera por texturas que atravessam uma região de 4 MiB

Com `--preload-assets`, uma cadeia de mips ou um remapeamento que alcança duas regiões adjacentes pode reservar os dois bancos de memória envolvidos. A ordem de aquisição é a mesma para leitura e escrita, inclusive na volta do banco 63 para o 0. Faixas maiores ou de extensão desconhecida continuam sob exclusão ampla. O diagnóstico `crossing` conta as leituras admitidas durante um remapeamento disjunto quando a leitura, a escrita ou ambas cruzaram a divisa. O analisador de tomadas só apresenta essa contagem quando os intervalos medidos incluem o campo.

No ensaio isolado em CPU, seis capturas de 640 × 360 dos controles físicos B e C forneceram os pixels de entrada, duas por cena. Os pixels passaram pelo mesmo código de conversão de layout do runtime (`SW_64KB_S`). A origem atravessava a divisa após os primeiros 128 bytes. Uma thread segurou a proteção de remapeamento por 8 ms em uma faixa distante ou na própria faixa da textura. As duas builds usaram o pré-carregamento ligado e a ordem das quatro rodadas foi anterior, nova, nova, anterior. Cada célula de tempo agrega 144 leituras.

| Condição | Espera mediana anterior | Espera mediana nova | p95 anterior | p95 novo |
| --- | ---: | ---: | ---: | ---: |
| Sem remapeamento | 0,1 µs | 0,2 µs | 0,3 µs | 0,3 µs |
| Remapeamento distante | 8,463 ms | 0,3 µs | 9,081 ms | 0,4 µs |
| Remapeamento sobre a textura | 8,405 ms | 8,460 ms | 8,929 ms | 8,950 ms |

As 864 leituras reproduziram todos os pixels da entrada. O experimento verifica a espera do leitor e a integridade do material reconstruído. Os FPS das cutscenes dependem da frequência com que esse tipo de disputa ocorre no caminho que atrasa a apresentação. Nos registros históricos amostrados de reenvio de texturas por índice, 4 das 237 faixas distintas de B e 5 das 283 de C cruzavam exatamente uma divisa. Nas janelas visuais selecionadas, nenhuma das faixas amostradas cruzava a divisa. Esses registros antigos cobrem apenas os reenvios selecionados pelo diagnóstico e não medem conflitos simultâneos.

O ensaio do título no WARP comparou os dois executáveis com o mesmo save, entradas, histórico de leitura e instantâneo de cache. Entre os quadros 16 e 80 da abertura, a média foi 12,99 FPS na versão anterior e 13,57 FPS na nova. O p95 do tempo de quadro passou de 107,50 para 122,82 ms. Todas as capturas foram pretas, inclusive as nove comuns às duas execuções. A nova versão registrou cinco leituras durante remapeamentos disjuntos e zero envolvendo duas regiões. As rodadas começaram com margens diferentes de RAM (7.852 e 9.096 MiB) e pararam por memória antes das cutscenes, sem erro de validação ou perda de dispositivo registrada. Essa amostra de abertura não permite atribuir a variação de FPS à mudança nas texturas.

Nos dois ensaios físicos protegidos, a verificação feita após preparar o manifesto, imediatamente antes de iniciar o jogo, encontrou 8.941 MiB de RAM disponível para o controle e 8.963 MiB para a versão nova. Ambas as margens ficaram abaixo dos 9.216 MiB de entrada. O supervisor registrou `Started=false` nas duas condições. O ensaio físico usa `-StartAvailableMiB 9216 -StartCommitMiB 12288 -MinAvailableMiB 5120 -MinCommitMiB 6144`, sem camada de depuração D3D12. A liberação antecipada da cópia de 2 KiB permaneceu desligada.

### Retomada da abertura na RX 580

O supervisor físico passou a acompanhar a saída do runtime, os eventos do driver e a memória no mesmo processo. A opção `-MaxResidentMiB` limita o conjunto residente do processo do jogo. O Windows confirma o limite antes do ensaio e o supervisor continua medindo a RAM e o commit da máquina a cada 200 ms. A opção atua apenas durante o teste. [Documentação do Windows sobre o conjunto residente de um processo](https://learn.microsoft.com/en-us/windows/win32/memory/working-set)

Os ensaios usaram a história inicial, o perfil baixo, texturas BC elegíveis de até 512 px, volumetria baixa, sombras de até 1024 px e pré-carregamento. As listas de comandos do título foram criadas sob demanda. A leitura de uma textura parcialmente mapeada passou a conferir as páginas interiores quando as extremidades estão ausentes. Uma nova escrita em uma textura incompleta pode provocar outra atualização no quadro seguinte.

| Ensaio | Último quadro no CSV | RAM disponível ao encerrar | Margem de commit ao encerrar | Resultado |
| --- | ---: | ---: | ---: | --- |
| RX 580, conjunto residente de 1.792 MiB | 600 | 6.235 MiB | 10.893 MiB | Abertura visível, encerramento programado após um minuto |
| RX 580, mesmo limite, pool em disco e janelas de 256 KiB | 1.729 | 5.105 MiB | 13.231 MiB | Artes de carregamento visíveis, encerramento pelo piso de RAM |
| WARP, conjunto residente de 1.792 MiB | 179 | 5.120 MiB | 9.654 MiB | Encerramento pelo piso de RAM |
| WARP, mesmo limite e pool em disco | 168 | 5.098 MiB | 13.455 MiB | Encerramento pelo piso de RAM |

O experimento `VICTORY_XMEM_DISK_POOL=1` usa um arquivo local temporário para armazenar as páginas das maiores seções de memória do título. No ensaio físico a seção tinha 3.977 MiB. No quadro 128 do WARP, a margem de commit passou de 11.770 para 15.832 MiB. Na rodada física longa o último relatório completo mostrou 1.788 MiB residentes no processo, 2.143 MiB locais da placa, 306 MiB compartilhados e 13 MiB em buffers de envio de texturas. Esses números medem categorias diferentes e não devem ser somados para atribuir a causa da perda de vídeo anterior. As fotos da abertura e o FPS dessa sequência não validam a história jogável.
### Alocação compacta de texturas pequenas no D3D12

O teste `VICTORY_SMALL_BC_PLACEMENT=1` solicita alinhamento de 4 KiB para texturas BC individuais de até 128 × 128, amostradas em 2D, sem MSAA. O alocador usa o tamanho e o alinhamento que o dispositivo confirma, conserva a descrição para criar o recurso e pode voltar ao caminho comum. A mudança afeta o espaço entre recursos no heap. O formato, as dimensões, os pixels e a cadeia de mips são os mesmos da criação anterior. [Alinhamento de recursos no D3D12](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_resource_desc)

O teste WARP gravou padrões diferentes em duas texturas BC1, transferiu as duas antes de começar a leitura e comparou as 16 linhas de blocos devolvidas. As duas alocações obtiveram alinhamento de 4 KiB e a leitura reproduziu todos os bytes. O diagnóstico do jogo registra a contagem acumulada de criações bem-sucedidas com esse alinhamento. Ela inclui recriações e não equivale à memória residente economizada.

### Entrada no cenário e páginas modificadas

Três ensaios físicos usaram o limite residente de 1.024 MiB, a mesma história, o mesmo instantâneo inicial dos shaders e a alocação compacta de texturas pequenas. Todos foram interrompidos pela RAM disponível. O novo supervisor de laboratório abre o runtime em um job do Windows e aplica os mesmos pisos e verificações de driver. Um teste de processo filho confirmou o encerramento ao fechar o job.

| Arquivo de páginas temporário | Último quadro no CSV | RAM livre no encerramento | Margem de commit |
| --- | ---: | ---: | ---: |
| SSD SATA, paginação pelo Windows | 1.834 | 5.055 MiB | 13.112 MiB |
| SSD SATA, gravação antecipada solicitada | 2.088 | 5.097 MiB | 12.719 MiB |
| SSD NVMe, gravação antecipada confirmada pelo runtime | 3.040 | 5.115 MiB | 9.506 MiB |

Com `VICTORY_XMEM_WRITEBACK=1`, um trabalhador percorre em faixas de 32 MiB apenas o arquivo temporário do título enquanto a RAM disponível está em até 7 GiB. O contador de faixas indica solicitações ao Windows. A quantidade de dados que o disco efetivamente grava depende das páginas modificadas. `VICTORY_XMEM_DISK_POOL=temp` escolhe o diretório temporário do Windows e exige que caibam a seção inteira e mais 16 GiB livres no volume. Os ensaios com SATA e NVMe começaram com folgas diferentes e os números de quadro não representam a mesma tomada. [Gravação de páginas modificadas no Windows](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-flushviewoffile)

No NVMe, o último relatório de memória registrou 4.054 alocações a 4 KiB. No quadro 3.038 ainda havia 5.657 MiB de RAM disponíveis e a GPU usava 3.218 MiB do orçamento local de 7.403 MiB. A captura 3.024 mostra a ilustração de carregamento e a 3.040 está preta. O log do quadro seguinte já registrava materiais do cenário e a criação de vários buffers, mas a proteção encerrou o título antes de outra apresentação. Essa sequência localiza a transição para investigar o pico de memória.

Nos 4,12 segundos entre a última apresentação e o encerramento apareceram 153 pares distintos de endereço e comprimento de buffers com cópia na placa, somando 377,9 MiB lógicos. O caminho de criação arredonda cada tamanho para 64 KiB e pede tanto um buffer mapeável na RAM quanto um buffer na placa. Para esses 153 pares são 380,19 MiB solicitados de cada lado. A RAM disponível passou de 5.699 para 5.115 MiB e a margem de commit de 10.925 para 9.506 MiB. Os pedidos ocorreram no mesmo intervalo da queda. Os tamanhos solicitados não medem a residência das páginas nem explicam sozinhos toda a variação.

O perfil experimental seguinte combina texturas BC elegíveis de até 256 px, LOD nativo de 0,25, sombras de até 1.024 px e volumetria baixa. A preparação offline verificou a imagem local e resolveu todos os imports do executável e das quatro DLLs do título. As três primeiras tentativas físicas terminaram antes da partida com 9.094, 9.082 e 9.081 MiB disponíveis, abaixo da reserva de 9.216 MiB.

### Pré-carregamento com o histórico da Radeon

O comando `victory run "caminho\jogo.exe" --preset low --compact-textures --preload-assets` permite medir a preparação dos arquivos antes de iniciar o título. O comando e a abertura normal passam pelo mesmo leitor. A rodada física que chegou ao quadro 3.040 forneceu o histórico de leituras concluídas dos cinco pacotes. A comparação offline usou os mesmos arquivos e o mesmo perfil de 256 px nas duas condições.

| Histórico usado | Texturas | Shaders | Total nos cinco pacotes | Duração da leitura |
| --- | ---: | ---: | ---: | ---: |
| Histórico anterior, só com pedidos de shaders | 1 MiB | 8 MiB | 12,00 MiB | 52,2 ms |
| Pedidos da partida na Radeon | 8 MiB | 8 MiB | 39,87 MiB | 137,0 ms |

O segundo ensaio leu 32 blocos de cada pacote e preservou os cinco arquivos de histórico. Os blocos alimentam o cache de arquivos do Windows, cuja permanência depende da pressão de memória. Os tempos medem apenas a leitura inicial. O efeito sobre os quadros e a aparência das sombras e dos materiais depende de uma medição na mesma cena.

Na quarta tentativa do perfil de 256 px, desta vez com o histórico dos cinco pacotes, a RAM disponível atingiu no máximo 9.119 MiB nas 298 amostras ao longo de cinco minutos. A verificação terminou com 9.072 MiB disponíveis e margem de commit de 20.635 MiB. O supervisor registrou `Started=false`. O Windows indicou a Radeon em estado OK, com zero eventos de recuperação de vídeo 4101 desde o boot. O bloqueio de partida foi pela RAM física. As capturas comparáveis das duas cutscenes e da prisão continuam pendentes.

O teste de materiais 4K comparou cada nível de detalhe retido pelos perfis de 512 e 256 px com o mesmo nível lido da textura inteira. Os bytes coincidiram para blocos BC de 8 e 16 bytes em ambos os perfis. O comando offline também passou a abrir o histórico para leitura, permitindo que uma partida simultânea registre novos pedidos. Uma repetição com o executável final leu os mesmos 41.809.696 bytes com os cinco históricos intactos.

Passaram 35 testes de formatos, 176 de GPU, 127 de HLE e 7 do executável. Na suíte de shaders, dois testes de paridade de hardware divergiram com WARP forçado. O teste de pilha do carregador alternou entre sucesso e falha em execuções separadas. Essas pendências estão fora da contagem de testes aprovados acima.

### Buffers na entrada do cenário

Os três maiores dos 153 buffers da captura tinham 50, 45 e 25 MiB. A criação de uma vista precisava do endereço na GPU e também alocava o buffer auxiliar inteiro em memória de sistema. O experimento `VICTORY_DEFER_CARD_STAGING=1` cria o recurso de GPU no momento original e aloca o auxiliar no primeiro acesso aos dados pela CPU. Uma consulta aos hashes da GPU pode completar sem essa alocação. O port mantém o recurso mapeado vivo enquanto o endereço de CPU pode ser usado. A opção vem desligada. [Mapeamento persistente no D3D12](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12resource-map)

O teste no WARP reproduziu os 153 comprimentos da captura na mesma ordem, em quatro processos novos, alternando controle e experimento na ordem A–B–B–A. A medição termina antes do primeiro envio de dados. O conjunto residente é amostrado depois de cada vinculação.

| Condição | Memória auxiliar solicitada ao vincular | Crescimento dos bytes privados | Maior crescimento residente amostrado |
| --- | ---: | ---: | ---: |
| Controle, duas execuções | 380,19 MiB | 762,50–762,51 MiB | 0,92–0,95 MiB |
| Alocação no primeiro acesso, duas execuções | 0 MiB | 381,21 MiB | 0,58–0,59 MiB |

Em outro teste, uma lista real do D3D12 vinculou o recurso e adiou o primeiro envio até a submissão. O WARP devolveu os 16 bytes enviados. Uma escrita subsequente da GPU alterou os 16 bytes esperados no endereço original e preservou os vizinhos. A verificação passou com a opção ligada e desligada. A suíte da GPU com o experimento ligado passou em 177 testes. No jogo, cada primeira alocação emite `first CPU use of deferred card staging` com endereço e comprimento para medir quando a economia termina.

Para a Radeon, foram preparados o perfil de 512 px usado na captura dos 153 buffers, sombras de até 1.024 px, o mesmo estado inicial de shaders e pré-carregamento de arquivos. A tentativa de história e a tentativa com o save da prisão passaram cinco minutos cada na verificação de partida. A história atingiu 8.169 MiB disponíveis e terminou com 8.077 MiB. A prisão atingiu 8.258 MiB e terminou com 8.157 MiB. Em ambos os casos a RAM ficou abaixo dos 9.216 MiB exigidos e o supervisor registrou `Started=false`. Nenhuma das três tomadas teve uma amostra física nova de FPS, textura ou sombra.

Com os arquivos do jogo no WARP, o Direct3D do sistema parou no erro de validação 699 ao criar uma tabela de descritores sem limite. Com o Agility SDK e SM 6.6, o título apresentou 231 quadros. A captura 224 ainda mostra o seletor de conta. O supervisor encerrou essa execução com 5.118 MiB de RAM disponíveis e margem de commit de 11.780 MiB. O log terminou antes de registrar qualquer buffer elegível para a nova opção. Ao fim dos ensaios, a Radeon estava em estado OK e o Windows tinha zero eventos 4101 desde o boot.

### RAM antes de abrir o jogo em 1 de dezembro

O Windows via 16.225 MiB de RAM física. Antes da partida havia 8.136 MiB disponíveis, dos quais 4.011 MiB já estavam na lista de espera e podiam ser reutilizados. A margem de commit era de 19.747 MiB. Os processos somavam 3.105 MiB de RAM privada residente. O ChatGPT usava 1.042 MiB em 12 processos e o Codex usava 222 MiB em dois. O pool não paginável ocupava 923 MiB e a parte residente do pool paginável ocupava 1.142 MiB. Esses contadores do Windows têm escopos distintos. O jogo e o compilador estavam fechados. [Definição de memória física disponível no Windows](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-performance_information)

`tests/hardware/Measure-LaunchMemory.ps1` produz esse retrato por nome de processo. A coluna de RAM disponível para decidir a partida vem do supervisor em `host-memory.csv`. Em uma amostra durante a espera, o supervisor tinha 2,5 MiB de RAM privada residente. O preparador verificou o índice de 155.075 shaders por nome e tamanho, usou cópias privadas dos 11 arquivos mutáveis e conferiu os cinco históricos de leitura. Reutilizar o banco de teste existente levou 5,42 s, com pico residente de 19,8 MiB no preparador. O preparador saiu antes da partida.

Depois que o operador liberou aplicativos e o controle da história encerrou, outro retrato sem o jogo registrou 9.725 MiB disponíveis. Entre os dois retratos da ferramenta, a RAM privada residente dos processos caiu de 3.104 para 2.539 MiB. Os processos de WebView2, Raycast e SteelSeries vistos no primeiro retrato já tinham saído, e o grupo Node passou de 135 para 43 MiB. Também houve variação no Windows. Por exemplo, a parte residente do pool paginável passou de 1.143 para 815 MiB. A diferença na RAM disponível inclui essas mudanças e a atividade dos ensaios entre as duas medições.

Uma análise dos horários da captura física anterior localizou duas concentrações de pedidos após o quadro 3.040. Em 750 ms apareceram 56 dos 153 pares de endereço e tamanho, somando 158,75 MiB alinhados. Depois da marca de três segundos apareceram outros 93, somando 218,19 MiB. Entre 742 e 2.640 ms nenhum par apareceu pela primeira vez. Nas amostras dentro desse intervalo, a RAM disponível caiu de 5.527 para 5.419 MiB e a margem de commit de 10.526 para 10.251 MiB. Nesse trecho o log também registra seis primeiras vinculações de pipeline. A variação pode incluir páginas de recursos já criados e outras alocações do sistema. O registro não identifica o proprietário de cada página.

### Os 153 buffers na RX 580 2048SP

A primeira tentativa da história atingiu 8.286 MiB nos cinco minutos de espera. Mais tarde, o supervisor admitiu o save da prisão com 9.239 MiB e a história com 9.848 MiB. Os limites de partida eram 9.216 MiB físicos e 12.288 MiB de margem de commit. Com o jogo aberto, o supervisor examinava a memória a cada 200 ms e encerrava no piso de 5.120 MiB físicos ou 6.144 MiB de margem de commit.

Quatro processos novos repetiram os 153 comprimentos da captura na ordem original, no adaptador físico identificado pelo LUID do dispositivo D3D12. Cada processo usou as mesmas proteções da partida. O teste vincula os buffers sem enviar seus dados e mede o conjunto residente e os bytes privados antes da primeira vinculação e após as vinculações.

| Ordem | Alocação do auxiliar | MiB solicitados para auxiliares | Maior crescimento residente amostrado (MiB) | Crescimento dos bytes privados (MiB) |
| --- | --- | ---: | ---: | ---: |
| 1 | Ao vincular | 380,19 | 382,13 | 762,63 |
| 2 | No primeiro acesso da CPU | 0 | 1,32 | 381,26 |
| 3 | No primeiro acesso da CPU | 0 | 1,41 | 381,32 |
| 4 | Ao vincular | 380,19 | 381,65 | 762,75 |

Para repetir com `tests/hardware/Invoke-SceneTrial.ps1`, fornecer o executável de testes de `victory-gpu` compilado com `diagnostics` como `-Runtime`, a sequência de comprimentos em bytes como `-CardBindingReplay` e os mesmos parâmetros de proteção da Radeon. Usar `VICTORY_CARD_BUFFERS_MIN_KB=64` para incluir o menor comprimento desta captura, SM 6.5 e `VICTORY_DEFER_CARD_STAGING` igual a 0 ou 1. Guardar o resultado do processo e a linha `bindings=153` do teste.

Nas partidas do experimento de 512 px, a história e o save da prisão registraram os mesmos totais para os pares da referência. Em cada um, 147 dos 153 reapareceram com o mesmo endereço e comprimento, correspondentes a 379,625 MiB alinhados. Quatro desses 147 mostraram primeiro uso pela CPU (5,0625 MiB). Para os demais 143 (374,5625 MiB), o log terminou antes de registrar tal uso. A reserva encerrou o primeiro carregamento com 5.120 MiB físicos e o segundo com 5.107 MiB. A última imagem da história estava preta, e a do save da prisão ainda mostrava a ilustração de carregamento. Esses números de buffers medem pedidos e eventos observados. A economia residente da tabela foi medida no ensaio isolado.

Nos controles da mesma build, a alocação ao vincular também alcançou 147 pares em cada save. A história começou com 9.633 MiB e parou com 5.100 MiB disponíveis. A prisão começou com 9.681 MiB e parou com 5.120 MiB. Os controles terminaram nas mesmas telas que as respectivas rodadas com o auxiliar adiado. Os números de quadro variam com a duração do carregamento.

Em mais duas partidas, o experimento usou BC de até 256 px nas texturas elegíveis, LOD de 0,25, alvo de sombras de 1.024 px, pré-carregamento e um trabalhador de pipelines. Na história, os **153 pares da referência** apareceram na placa física. Cinco pediram auxiliares de 6,0625 MiB somados. Os outros 148, que somavam 374,125 MiB, chegaram ao ponto de parada sem esse evento. Pelo save da prisão apareceram 144 pares, dos quais dois pediram auxiliares. A proteção encerrou a história com 5.116 MiB disponíveis e a prisão com 5.097 MiB. Ambas as últimas capturas mostram a ilustração de carregamento.

Na última amostra de Windows anterior à parada da história de 256 px, o processo tinha 10.815 MiB de bytes privados e conjunto residente total de 1.016 MiB. Na tentativa de 256 px pelo save da prisão, o processo tinha 10.139 MiB de bytes privados e conjunto residente de 1.023 MiB. O Windows registrava 1.269 MiB privados residentes no processo de compressão de memória e 1.420 MiB no cache de sistema residente. Esses contadores são globais ou por processo conforme a coluna e não atribuem a pressão a uma textura ou pipeline individual.

Nas seis partidas que iniciaram, o CSV terminou antes do primeiro quadro com 500 desenhos. A inspeção das capturas confirmou que não houve tomada comparável no carro, na lanchonete ou na prisão. Continuam valendo como referências históricas o torso incompleto no carro, o clareamento no interior da lanchonete e os polígonos que atravessam o pátio da prisão. A variação de FPS e a aparência das sombras com o novo caminho seguem pendentes. Ao fim da rodada o Windows indicava a RX 580 em estado OK, sem evento de recuperação de vídeo 4101 desde o boot.

### Alocações durante a gravação do primeiro quadro 3D

Em uma build com `diagnostics`, `VICTORY_SCENE_MEMORY=1` inicia a amostragem na primeira vinculação de um buffer registrado com cópia local na placa. Ela continua por até 60 segundos, inclusive quando o jogo passa vários segundos preparando uma única apresentação. As linhas `scene memory sample` registram a RAM física disponível, os bytes privados do processo, os usos local e compartilhado do adaptador e os contadores de listas, texturas e shaders. As linhas `scene allocation interval` somam os pedidos bem-sucedidos de buffers desde a coleta anterior, por chamador. O volume pedido, a memória residente e os bytes privados medem coisas diferentes. O supervisor pode encerrar o processo entre duas coletas.

No controle da história com grade de 256 KiB, os 153 pares da referência reapareceram. Durante a janela amostrada, o maior pedido acumulado veio das cópias D3D12 de trechos de memória do jogo fora dos buffers registrados.

| Origem no controle | Pedidos | MiB pedidos |
|---|---:|---:|
| Janelas fora dos buffers registrados, na memória compartilhada | 3.119 | 1.588,00 |
| Buffers registrados com cópia local na GPU | 182 | 495,56 |
| Cópias compartilhadas dos buffers registrados | 3.222 | 201,38 |
| Uploads de texturas | 1.513 | 94,11 |
| Auxiliares adiados criados no primeiro acesso da CPU | 6 | 7,44 |

O **153º par** apareceu às 05:10:20,104759 UTC. A primeira amostra posterior chegou 176 ms depois. Nos 10,95 s seguintes, até a última amostra completa, o port pediu **1.348,75 MiB em 2.813 janelas**. Houve ainda 73,27 MiB em uploads de texturas e 6,06 MiB nos cinco auxiliares dos buffers da referência. O uso compartilhado do adaptador cresceu 1.448,19 MiB, os bytes privados do processo cresceram 1.566,68 MiB e as alocações Rust monitoradas cresceram 5,49 MiB. O Windows passou de 6.185 para 5.140 MiB disponíveis nesse intervalo. O quadro ainda estava em preparação no encerramento. A ferramenta `tests/hardware/Measure-SceneAllocations.ps1` aceita `-Trial` e `-AfterUtc` para reproduzir o recorte. Para comparar rodadas, `-MeshShader` encerra a medição na primeira amostra posterior à vinculação do hash escolhido.

Da primeira à última amostra desse controle, o uso compartilhado do adaptador passou de 329 para 2.270 MiB. Os bytes privados do processo passaram de 7.976 para 10.679 MiB. As alocações Rust monitoradas cresceram 8,5 MiB e o cache de shaders monitorado permaneceu em 281,7 MiB. Com a grade de 64 KiB, o supervisor chegou ao mesmo piso depois de observar 8.233 janelas e 1.589,75 MiB pedidos por elas. Os volumes finais correspondem a pontos diferentes da preparação.

O experimento da história com grade de 256 KiB, `VICTORY_CARD_WINDOWS_MB=1536` e `VICTORY_DEFER_CARD_STAGING=1` manteve endereços da GPU estáveis para os descritores e adiou a alocação compartilhada de cada janela elegível até o primeiro acesso da CPU. A admissão de uma janela local também depende da folga no orçamento de VRAM. Na primeira vinculação do shader de geometria `c881e543ae1cb529`, as próximas amostras de memória chegaram 119 ms depois no controle e 133 ms depois no experimento. Havia respectivamente 5.209 e 6.315 MiB disponíveis. Desde a primeira amostra, o uso compartilhado do adaptador havia subido 1.882 e 490 MiB. O uso local havia subido 737 e 2.209 MiB. As rodadas seguiram até a proteção de memória antes de uma apresentação comparável.

No save da prisão, o experimento observou 1.513 MiB de janelas alocadas na VRAM durante a amostragem. O supervisor encerrou a execução com 5.105 MiB livres e 7.082 MiB de margem de commit. A última captura ainda era a ilustração de carregamento. Na história, a última captura era a transição preta. Os FPS das cenas, as texturas das roupas e as sombras continuam sem medição nesta variante.

Para verificar quanto o resultado dependia do shader escolhido, foram pareadas as primeiras vinculações dos 52 hashes de geometria que tiveram amostra posterior nas duas histórias após o 153º vínculo do controle. Tomando como base a RAM disponível na primeira amostra de cada processo, o experimento preservou de 182 a 1.080 MiB a mais nesses marcos, com mediana de **358 MiB**. Na mesma comparação, o aumento mediano do uso compartilhado foi 569 MiB menor e o do uso local foi 708 MiB maior. Esses marcos pertencem ao mesmo par de partidas, e algumas vinculações caem na mesma amostra de 250 ms.

Um segundo experimento, `VICTORY_BUFFER_HEAPS=1`, permite colocar buffers de até 2 MiB em blocos de 8 MiB. Cada buffer fica com uma faixa exclusiva durante toda a sua vida. O teste WARP manteve os buffers das duas classes de memória vivos após trocar e liberar os alocadores e recuperou os cinco padrões gravados. O teste de ida e volta pela janela também passou. Na repetição dos 153 vínculos no WARP em ordem A–B–B–A, a alocação em blocos apresentou 390,03–390,06 MiB de crescimento dos bytes privados, contra 381,20–381,23 MiB no controle. Em ambos os casos, zero bytes de auxiliares foram solicitados na vinculação. A opção fica desligada por padrão. [Recursos posicionados em heaps no Direct3D 12](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createplacedresource)

Com esse segundo experimento preparado para a Radeon, a história registrou até 8.163 MiB livres em 298 amostras de admissão e terminou com `Started=false`. A espera pelo save da prisão registrou até 8.214 MiB em 270 amostras. Uma instância independente do OldWolf abriu durante essa espera. O supervisor do ensaio foi encerrado antes da partida, com 6.267 MiB livres na última amostra. A suíte de GPU passou em 178 testes no WARP, com nove ignorados na execução geral. Ao encerrar, a Radeon estava em estado OK, sem evento de recuperação de vídeo 4101 desde o boot.

### Janelas com o mesmo início

Uma captura física anterior, com grade de 512 KiB, registrou 2.798 MiB de janelas sobre 1.652 MiB de endereços distintos. A diferença inclui todos os tipos de sobreposição. O experimento `VICTORY_WINDOW_PREFIX_REUSE=1` cobre o caso em que uma janela já criada começa no mesmo endereço e comporta a faixa inteira de outra. O port escolhe a primeira cópia ainda viva que atende ao pedido. Uma cópia maior criada mais tarde preserva a associação das vistas anteriores. A validação das vistas de leitura e escrita usa o limite que a janela menor teria separadamente. O contador cumulativo `prefix_lookups` informa quantas consultas usaram uma janela maior. Várias consultas podem se referir à mesma vista.

No WARP com grade de 256 KiB, o teste sintético fez pedidos de três, um, quatro e dois intervalos de grade com o mesmo início, em oito regiões independentes. Em quatro processos na ordem controle, experimento, experimento, controle, o total solicitado para os buffers compartilhados foi de **20, 14, 14 e 20 MiB**. Com cópias locais e auxiliares adiados, outros quatro processos solicitaram os mesmos volumes de buffers locais e zero bytes de auxiliares na vinculação. Nas oito execuções, o teste conferiu a identidade do recurso mostrado pelos descritores de leitura e escrita, os limites da vista, 16 bytes lidos de volta da GPU e uma escrita de 8 bytes que preservou os vizinhos. Esses números descrevem o teste sintético. A opção permanece desligada no perfil padrão.

Na RX 580, o save da prisão registrou **2.525 consultas** que usaram uma janela maior. Comparado à rodada anterior do mesmo save com 1.536 MiB para janelas locais e sem reutilização de prefixos, o crescimento relativo à primeira amostra foi medido em 170 vinculações de shaders de geometria comuns. A mediana foi de **78 MiB a mais de consumo de RAM** com a opção ligada. Agrupando os marcos que caíram no mesmo par de amostras, a mediana foi de 70 MiB em 59 pares. Há apenas uma partida de cada configuração. A proteção encerrou a variante com 5.102 MiB livres e 6.227 MiB de margem de commit. O último PNG, quadro 3600, ainda mostrava a ilustração de carregamento.

O diretório usado por shaders que leem endereços brutos também preserva a largura lógica quando um buffer registrado termina dentro da página de 64 KiB. Nesse caso a vista expõe os mesmos bytes que uma janela independente. A rodada acima precedeu esse ajuste.

Duas tentativas de abrir a história com reutilização de prefixos registraram máximos de 8.991 e 8.287 MiB de RAM livre durante a admissão. A segunda já incluía o ajuste do diretório. Ambas encerraram antes da partida. O limite continua em 9.216 MiB. A comparação de FPS, texturas e sombras do carro, da lanchonete e da prisão exige novos quadros 3D capturados com as proteções.

Durante o primeiro quadro longo, o diagnóstico `VICTORY_SCENE_MEMORY=1` também tenta ler a tabela de janelas uma vez por segundo. `scene window retention bytes` atribui o comprimento de cada janela a uma única categoria, pela ordem das verificações da rotina de limpeza. `shadow_owners` conta janelas que outra parte do port ainda referencia. `resource_owners` conta as demais com referência adicional ao recurso D3D12. `too_recent` conta as que ainda não atingiram o tempo e o número de quadros exigidos. `eligible` conta as que já satisfazem todos esses critérios. São bytes lógicos das janelas no instante da amostra. A RAM disponível vem do Windows e o uso local e compartilhado vem do DXGI. [Orçamento de memória no DXGI](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/ns-dxgi1_4-dxgi_query_video_memory_info)

### Fase 1 · Profundidade e chegada das texturas

Nos controles físicos do carro e da prisão aparece um alvo de cor de 1920 × 1080 associado a uma vista de profundidade de 853 × 480. O port copia a região de profundidade para uma superfície compatível antes de desenhar. Quando um shader acabava de escrever a classe de um material na cópia auxiliar da profundidade na mesma lista de comandos, essa operação podia ler o valor anterior. A correção aplica a escrita pendente antes da leitura. O próximo desenho também restaura o estado gráfico que o passe interno usou.

O teste `padded_depth_reads_material_classes_written_in_the_same_list` grava a classe do material em 16 pixels, copia uma superfície de 4 × 4 para outra de 8 × 4 e lê de volta os pixels que receberam luz. Antes da correção, o pixel 1, da classe 65, ficava apagado. Depois dela, todos os 16 pixels corresponderam ao esperado tanto no formato 118 quanto no 20 em D3D12 WARP.

Nos enquadramentos verificados dos controles B e C, `tests/hardware/Measure-SceneStreaming.ps1` encontrou os seguintes máximos de descritores de textura prontos para atendimento. Cada registro periódico publica a última contagem feita pela fila. A seleção usa o instante da publicação. Os FPS são dos mesmos intervalos de apresentações históricas.

| Cena | Descritores prontos B / C | Amostras da fila B / C | FPS B / C |
| --- | ---: | ---: | ---: |
| Carro | 2.834 / 4.845 | 2 / 2 | 1,785 / 1,753 |
| Lanchonete | 4.101 / 5.973 | 7 / 9 | 1,678 / 1,731 |
| Prisão | 1.613 / 79 | 7 / 6 | 3,735 / 3,361 |

Nas amostras históricas de memória dentro desses mesmos intervalos, o Windows tinha 620–968 MiB disponíveis no carro, 724–1.652 MiB na lanchonete e 1.349–1.997 MiB na prisão. Todas ficaram abaixo do piso de 5.120 MiB usado nas rodadas protegidas. A comparação visual atual exige alcançar as mesmas tomadas com essa reserva.

Cada passagem pode examinar até 4.096 descritores e também tem orçamento de tempo e bytes. Em um ensaio de CPU com 4.096 revisitas e 4.096 descritores novos simultaneamente prontos, a fila anterior selecionou 4.096 revisitas. A fila corrigida alternou os dois grupos e selecionou 2.048 de cada. Em uma passagem interrompida após quatro consultas, dois descritores novos já tinham sido selecionados. O material solicitado explicitamente por um desenho mantém a preferência. O efeito sobre a roupa, a pele, as sombras e o tempo de quadro depende de capturas físicas correspondentes.

### Fase 1 · Memória comprometida antes do primeiro quadro 3D

Em 1 de dezembro, o supervisor detectou outra instância do jogo entre a preparação do cache e a admissão na RX 580. O processo do ensaio ficou fechado. O supervisor também passou a conferir o PID durante o jogo para encerrar a própria rodada se outra instância abrir. A referência privada reproduz o índice original de 155.075 arquivos de shader. Cada partida restaura o histórico de pré-carregamento, as imagens e os pipelines do controle.

Com a correção de profundidade e da fila de texturas, a história partiu com 11.200 MiB de RAM disponíveis e o save da prisão com 10.692 MiB. A grade era de 256 KiB e o limite de janelas locais na GPU era de 1.536 MiB. Em ambos os casos, o supervisor interrompeu a execução pela margem de memória comprometida do Windows. A história registrou 6.016 MiB de RAM disponível e 6.144 MiB de margem de commit na interrupção. A prisão registrou 5.526 e 6.118 MiB, respectivamente. As últimas imagens ainda eram ilustrações de carregamento.

As duas rodadas reconheceram 147 dos 153 pares de endereço e tamanho da referência. Na última amostra de retenção da história, outros objetos do port ainda referenciavam janelas que somavam 2.454,75 MiB. Outros 70,50 MiB eram recentes demais para a limpeza. Na prisão, os totais foram de 1.910 e 35,50 MiB. O contador de janelas já elegíveis para descarte marcou zero nas duas amostras. Esses valores são os comprimentos lógicos das janelas. O passe de preparação dos buffers que os shaders acessam por índice registrou 78.617 vistas na história e 55.574 na prisão.

Para avaliar a grade de 64 KiB, a comparação usa o mesmo executável, save e estado inicial do cache em cada par de partidas. Pareamos a primeira vinculação de cada shader de geometria com a amostra seguinte, até 350 ms depois, nas duas rodadas. Medimos a variação a partir da primeira amostra da preparação da respectiva partida. Cada par distinto de amostras tem o mesmo peso na mediana.

| Partida | Shaders pareados | Pares distintos de amostras | Diferença no crescimento dos bytes privados, 64 − 256 KiB | Diferença no crescimento da memória compartilhada da GPU |
| --- | ---: | ---: | ---: | ---: |
| História | 163 | 68 | −564 MiB | −559 MiB |
| Save da prisão | 175 | 66 | −318 MiB | −70 MiB |

A grade menor reduziu a memória nesses marcos, mas aumentou o número de cópias distintas preparadas pelo passe de descritores. Na história, o passe registrou 8.250 cópias em 9,30 s com 256 KiB e 14.750 em 10,32 s com 64 KiB. Na prisão, registrou 7.229 em 6,37 s e 11.800 em 8,61 s. Os números de vistas variaram entre as partidas. Esses tempos descrevem uma preparação longa antes da apresentação do cenário.

Com 64 KiB, a margem de commit encerrou a história em 6.134 MiB e a prisão em 6.130 MiB. Restavam, respectivamente, 6.302 e 6.267 MiB de RAM física. A última captura da história já mostrava a transição preta e a da prisão ainda mostrava a arte de carregamento. As quatro partidas alcançaram 147 dos 153 vínculos de referência. Nenhuma forneceu uma tomada do carro, da lanchonete ou do pátio para comparar FPS, texturas e sombras. A grade de 64 KiB permanece experimental. A RX 580 terminou com status OK e o log do Windows não registrou recuperação do driver desde o boot.

A suíte de GPU no WARP passou em 180 testes, com dez ignorados. As verificações das ferramentas de cena e do supervisor passaram. Os resultados desta rodada estão no laboratório local em `fase1-partida/profundidade-20261201`, incluindo os pares de amostras em `comparacao-grade-historia.json` e `comparacao-grade-prisao.json`.

### Fase 1 · Quem mantém os buffers vivos antes do desenho

Cada heap de descritores agora possui seu próprio cache das faixas que os shaders acessam por índice. Destruir o heap libera suas entradas. Antes, uma tabela global guardava as referências mesmo depois da destruição do heap. O passe também entrega as faixas à lista de comandos e solta suas referências temporárias antes de preparar as texturas.

No experimento `VICTORY_WEAK_WINDOW_RANGES=1`, o cache usa uma referência fraca quando o descritor nativo já retém exatamente a mesma janela. Se ela expirar, o próximo passe resolve novamente o descritor e os limites da vista. Buffers registrados pelo jogo, vistas sem esse vínculo e atualizações já gravadas na lista preservam suas referências fortes. Uma lista pode ser executada novamente até o reset. O descarte continua exigindo ausência de referências nativas e o período de inatividade da janela. [Uso e tempo de vida das tabelas de descritores no Direct3D 12](https://learn.microsoft.com/en-us/windows/win32/direct3d12/advanced-use-of-descriptor-tables)

O teste isolado `rewritten_heap_ranges_keep_only_the_required_window_owners` usa duas janelas de 64 KiB. A primeira sobrevive à limpeza enquanto seu descritor a mostra. Depois da troca do descritor, o experimento permite recolher a janela antiga antes do próximo desenho. O controle ainda a retém no cache. Os dois modos recuperam os 16 bytes esperados da nova janela. Depois da destruição do heap, a mesma lista é executada novamente e recupera os 16 bytes modificados na origem.

Com `VICTORY_SCENE_MEMORY=1`, o registro `scene buffer ranges before consuming draw` captura os donos no primeiro passe não vazio observado após o início da sonda, antes do desenho que consome as faixas. `only_cache` mede os bytes que já satisfazem as demais condições de descarte. `also_native` mede os bytes ainda vinculados nativamente quando o cache é o último dono Rust além da tabela de janelas. `recorded_with_cache` e `recorded_without_cache` medem as janelas com atualização gravada em lista, com e sem referência forte no cache. Essas duas medidas se sobrepõem à classificação geral dos donos. As contagens amostram referências concorrentes e representam comprimentos lógicos.

#### Rodadas protegidas na RX 580 em 1º de dezembro de 2026

O controle e a variante usaram o mesmo executável, o mesmo save por par, o mesmo instantâneo inicial dos shaders, o pré-carregamento, a grade de 256 KiB e as mesmas configurações de textura e sombra. Ambos já usavam o cache por heap. O ensaio alternou apenas a força das referências desse cache. A ordem foi controle–variante na história e variante–controle no save da prisão. Uma tentativa do controle da prisão foi interrompida quando outra instância do jogo abriu. O supervisor esperou a placa ficar livre e o controle foi repetido.

| Entrada e condição | Maior amostra de bytes privados do processo | RAM livre ao parar | Margem de commit ao parar | Maior número de desenhos em uma apresentação |
| --- | ---: | ---: | ---: | ---: |
| História, controle | 11.471 MiB | 6.837 MiB | 6.102 MiB | 30 |
| História, referência fraca | 11.262 MiB | 6.775 MiB | 6.114 MiB | 20 |
| Prisão, controle | 10.809 MiB | 6.955 MiB | 6.062 MiB | 49 |
| Prisão, referência fraca | 11.024 MiB | 6.486 MiB | 6.124 MiB | 40 |

As quatro partidas alcançaram 147 dos 153 buffers de referência. Cada uma registrou três amostras periódicas de retenção e nenhuma chegou ao marco de entrega das faixas ao desenho. Nas 12 amostras, zero bytes satisfaziam as condições para descarte apenas pela remoção da referência do cache. Na última amostra do controle da história, 1.087,75 MiB lógicos do cache também tinham uma referência nativa. Outros 656,25 MiB tinham atualizações gravadas em listas, incluindo 62,50 MiB com referência do cache. Na variante, 1.099,75 MiB continuavam presos por referências nativas mesmo depois de eliminada a referência forte do cache. Os instantes dessas duas amostras diferem.

Nos marcos comuns de vinculação de shaders, com uma partida por condição, a mediana da diferença de crescimento dos bytes privados (variante menos controle, desde a primeira amostra de cada partida) foi de **+15,9 MiB** na história, em 27 pares de amostras para 65 shaders, e de **+9,0 MiB** na prisão, em 34 pares para 94 shaders. Os máximos da tabela também variaram em sentidos opostos nos dois saves. A rodada não demonstrou uma redução consistente do pico. A opção continua desligada por padrão.

As quatro partidas terminaram pelo piso de 6.144 MiB de margem de commit, com reserva física ainda acima de 5.120 MiB. As capturas finais mostram a transição preta na história e a ilustração de carregamento no save da prisão. Faltam imagens do carro, da lanchonete e da prisão para medir FPS, texturas e sombras desta alteração. Ao fim da rodada, o Windows indicava a RX 580 em estado OK e nenhum evento 4101 desde o boot. O laboratório local `fase1-partida/referencias-20261201` contém os manifestos, os pareamentos, as contagens de donos e a montagem `ultimas-capturas.jpg`.
