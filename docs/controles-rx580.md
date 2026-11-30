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
