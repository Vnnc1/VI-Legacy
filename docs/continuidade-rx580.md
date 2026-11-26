# Continuidade da RX 580 — 26 de novembro de 2026

**A RX 580 apresentou a rua da primeira cena com créditos e legenda em português no quadro 2635 do piloto `hdr-apresentacao-fila`.** Também foram observados o menu, a abertura e o áudio. A câmera avançou durante a cena. A iluminação continua escura, a paginação é intensa e o controle do personagem segue sem confirmação. Os quadros 2528 e 2752 descritos mais abaixo pertencem à referência anterior ao caminho de mesh e à apresentação espacial.

As primeiras medições foram feitas sobre `c679539`. O piloto descrito na seção da primeira legenda usa as alterações locais da branch `amd-rx580` sobre `b762650`, incluindo o compositor, a conversão dos shaders de mesh e os ajustes de memória. Os resultados de NVIDIA no README referem-se a outra máquina.

## Máquina, arquivos e fases

| Item | Estado verificado |
| --- | --- |
| Host | Windows 10 22H2, build 19045. Xeon E5-2666 v3. RAM física utilizável de 15,85 GiB. |
| GPU | Radeon RX 580 2048SP, driver `31.0.21924.61`. O driver informa **8 GiB de VRAM** no campo de 64 bits. Shader Model 6.5, Wave64 e ausência de suporte nativo a mesh shaders. |
| Fases 1 a 4 | O pacote Xbox `1.0.2.1` está integrado em `E:\build-phase1`. As 108 entradas do manifesto estão presentes com os tamanhos esperados, incluindo áudio, animações, dados, packs, navmeshes e levels. Os dois arquivos adicionados por último também tiveram SHA-256 conferido com o manifesto. |
| Arquivos finais | `gameos.xvd` tem 348.069.888 bytes e `Update.alignmentchunk` tem 1 byte. O menu já funcionava antes da chegada dos dois. O caminho testado usa a plataforma HLE no Windows. |
| Discos | Build do jogo e fases no E. Binário de release em `E:\victory-work\target\release\victory.exe`. Binário de diagnóstico em `D:\Leonida\victory-work\target\diag\victory.exe`. Cache, perfil de teste, temporários, logs e capturas ficam no D quando se usa o lançador. |
| Paginação e depuração | Arquivo de paginação observado em `D:\pagefile.sys`, com 19 GiB alocados. As Ferramentas Gráficas opcionais do Windows foram instaladas com autorização. O DISM retornou 0 e a API nativa de depuração passou a responder. |

## Como reproduzir o piloto da rua

```powershell
& 'D:\Leonida\victory-work\execucoes\rx580-polimento-20261126-0911\Iniciar-Piloto.ps1'
```

Para comparar a redução de um nível das texturas grandes, usar o mesmo lançador com `-TexturasReduzidas`. Esse parâmetro escolhe o perfil `texturas-1mip`, que apresentou as personagens e a rua ao amanhecer. Ambos os perfis manuais abrem a saída a 720p e deixam a entrada inteiramente com o jogador. `-Preparar` valida os caminhos e grava as opções em uma nova pasta no D.

O lançador usa a versão leve que apresentou a cena a 1280×720, o cache de pares compute/vertex e os arquivos reais em `E:\build-phase1`. Com `-Referencia1080` ele usa o executável de diagnóstico isolado que apresentou o quadro 2635. Na primeira sessão ele cria um perfil persistente em `D:\Leonida\victory-work\perfis\piloto-rx580\data` a partir de uma cópia do perfil de teste. As sessões seguintes preservam as gravações desse piloto. A entrada é manual, com o menu e o seletor de conta originais. Cada sessão tem logs próprios no D. Com `-Preparar` ele valida os caminhos e prepara o perfil sem iniciar o jogo.

## Como reproduzir a referência anterior

Execute o lançador em PowerShell. Ele usa o perfil de console Series S, mantém a introdução habilitada e abre os arquivos reais do pacote. Cada execução recebe uma pasta própria em `D:\Leonida\victory-work\execucoes`, inclusive para dados do perfil. Uma execução com perfil novo pode voltar às telas de configuração inicial.

```powershell
& 'D:\Leonida\Testar.ps1'
```

Para registrar a transição em resolução integral, use `& 'D:\Leonida\Testar.ps1' -CapturarCena`. Essa opção habilita as capturas em torno do primeiro quadro com pelo menos 500 chamadas de desenho e o diagnóstico DRED. A quantidade de desenhos marca o início do trabalho pesado da GPU. A confirmação de geometria exige examinar a imagem.

O lançador já aplica os valores da execução que chegou ao quadro 2752. Ele os configura somente para o processo de teste e restaura o ambiente ao sair.

| Variável | Valor |
| --- | --- |
| `VICTORY_TEXTURE_STAGE_MB` | `32` |
| `VICTORY_TEXTURE_STAGE_MS` | `16` |
| `VICTORY_TEXTURE_CATCHUP` | `0` |
| `VICTORY_BAKE_TEXTURES_MS` | `32` |
| `VICTORY_EARLY_TEXTURES_MS` | `8` |

A execução de referência usou uma cópia do perfil que já havia passado pela configuração inicial. Para repetir a medição com esse perfil, o roteiro externo `medir-memoria.py` copia os dados para outra pasta e grava métricas com horário UTC. Os argumentos exatos da comparação estão ao fim deste documento. O lançador usa `D:\Leonida\victory.toml`. O `victory.toml` ignorado pelo Git na raiz do checkout ainda aponta o cache para E. Ao chamar o binário diretamente, selecione a configuração do D.

Para recompilar o diagnóstico a partir da raiz do repositório, use o ambiente local com o SDK e o linker já configurados.

```powershell
. 'D:\Leonida\victory-work\env.ps1'
cargo build --locked --offline --profile diag -p victory --features diagnostics
cargo test --locked --offline --profile diag -p victory-gpu --lib
cargo xtask policy
```

Para refazer o binário de release no E, use o ambiente de release e mantenha os temporários no D.

```powershell
. 'E:\victory-work\env.ps1'
$env:TEMP = 'D:\Leonida\victory-work\temp'
$env:TMP = $env:TEMP
cargo build --locked --offline --release -p victory
```

## Correções que sustentam este resultado

| Área | Mudança e verificação |
| --- | --- |
| CPU e inicialização | O loader passou a emular corretamente a limpeza de linhas de cache pelo laço `CLZERO` no Xeon. Os arquivos relevantes são `crates/victory-loader/src/console_insn.rs` e `console_insn_decode.rs`. O relatório de crash também ganhou contexto para identificar o ponto da falha. |
| Assinaturas de recursos | O serializador D3D12 do Windows 10 recusava flags de indexação direta de heaps de SM 6.6. Em `crates/victory-gpu/src/root.rs`, ambas as entradas de serialização agora adequam essas flags ao modelo do shader. No caminho SM 6.5, os shaders usam tabelas de descritores. Os 12 passes de iluminação monitorados foram criados e a falha anterior em Game Init, quadro zero, deixou de se reproduzir. |
| Apresentação | O título entrega uma superfície principal de 1920×1080 e outra de 3840×2160 com a interface. `queue.rs` e `host/display.rs` passaram a compor os dois planos SDR, respeitando os retângulos e o alfa pré-multiplicado. O logo, a interface e os créditos apareceram na captura final. Essa implementação cobre o par de planos RGBA8 observado. |
| Formato HDR gravável | Com a depuração nativa, o erro que encerrava o processo foi identificado em `CreateRenderTargetView`, mensagem 38, ao usar `R9G9B9E5_SHAREDEXP`. A criação de um recurso com escrita nesse formato também gerava a mensagem 599. `resource.rs` passou a selecionar `RGBA16_FLOAT` para os alvos graváveis quando o adaptador recusa o original. Texturas apenas amostradas preservam RGB9E5. Recursos, views, clear e pipelines usam a mesma escolha. `list.rs` protege cópias entre representações incompatíveis. O teste de regressão cria texturas de leitura, RTV e UAV. |
| Shaders Polaris | A árvore local contém correções de emissão DXIL, inclusive para UAV, e cache VSH2 com schema **v7**. A passagem registrada analisou 26.599 containers e produziu 25.065 entradas, com 24.994 programas validados. A compilação do shader e a criação do pipeline no adaptador são verificações distintas. |

| Estágio | Emitidos | Validados | Pipelines aceitos na passagem de validação |
| --- | ---: | ---: | ---: |
| Vertex e pixel | 13.572 | 13.572 | 13.535 |
| Compute | 2.728 | 2.728 | 2.728 |
| Mesh | 8.765 | 8.694 | 0 |

A suíte final de `victory-gpu` passou com **122 testes aprovados, zero falhas e dois ignorados**. Os binários `diag` e `release` foram recompilados após a correção HDR. As capturas e medições descritas abaixo vieram do caminho de diagnóstico na RX 580 real.

## Evidência local

As pastas da tabela estão sob o diretório de referência no D.

```text
D:\Leonida\victory-work\execucoes\game-init-20261126-030222
```

| Arquivo relativo a esse diretório | O que conferir |
| --- | --- |
| `presenca-manifesto.json` e `integracao-final.json` | Presença e tamanho das 108 entradas. Hash dos dois últimos arquivos. |
| `entrada-sincrona\janela.mp4` e `tela-composta\frames\frame-1100.png` | Vídeo da janela e interface de abertura. O áudio foi capturado separadamente em `tela-composta\audio.wav`, estéreo a 48 kHz. |
| `memoria-carga\memoria.csv` e `boot.err.log` na mesma pasta | Referência antes da correção HDR. A taxa caiu de 28 para 1,1 FPS. Na última amostra antes do erro havia 0,50 GiB de RAM disponível, 27,05 de 34,85 GiB de memória comprometida e 4,53 GiB de memória compartilhada da GPU. Houve leituras de páginas. O erro terminal foi `DXGI_ERROR_DEVICE_REMOVED` com motivo `DXGI_ERROR_INVALID_CALL`. |
| `validacao-nativa\boot.err.log` | Mensagens 599 e 38 que identificam o formato HDR. A última mensagem aponta a chamada que derrubou o dispositivo. |
| `hdr-verificado\boot.err.log` e `resultado.json` na mesma pasta | Após a correção, o teste atravessou esse ponto e terminou pelo limite de tempo. Surgiu a mensagem 728 sobre dimensões de cor e profundidade. |
| `hdr-carga-gradual\frames\frame-2528.png` e `frame-2752.png` na mesma pasta | Imagens originais, 1920×1080. A primeira mostra créditos e legenda sobre preto. A segunda mostra créditos sobre arte colorida da abertura. |
| `hdr-carga-gradual\boot.err.log`, `memoria.csv` e `resultado.json` | Primeiro quadro com pelo menos 500 desenhos em 2392. O teste terminou por tempo aos 348,9 s, sem nova remoção do dispositivo. Houve janelas de 0,3 e 2,1 FPS. O uso de memória comprometida atingiu 30,88 GiB, o processo chegou a 16,21 GiB privados e a GPU a 6,04 GiB compartilhados. Os créditos avançaram. A jogabilidade segue em aberto. |
| `testes-hdr.log`, `build-hdr.log`, `release-hdr.log` e `ferramentas-graficas-resultado.json` | Suíte, compilações e término da instalação do componente do Windows. |

A passagem completa de shaders está em `D:\Leonida\victory-work\execucoes\jogo-completo-20261126-015414\shaders-v7.log`. O cache compartilhado está em `D:\Leonida\victory-work\cache\shaders`. A mudança de formato dos alvos atua no host gráfico. O teste reaproveitou o cache v7.

## Hipóteses registradas antes do piloto da rua

O [comparativo dos forks AMD](comparativo-forks-rx580.md) identifica quais mudanças de memória, cópias e shaders podem ser testadas em cada etapa na RX 580.

1. **Localizar onde some a imagem da cena.** Capturar, no mesmo quadro, a cor da cena antes da apresentação, o plano de interface com seu alfa e o resultado composto. Usar os créditos e a legenda como referência de sincronismo. O utilitário experimental `medir-camadas.exe` e seu roteiro `observar-camadas.py` ficaram no diretório de referência. Foi compilado, mas sua medição continua pendente. Se a cor já estiver preta antes da composição, seguir pelos alvos de profundidade, cor e iluminação até o primeiro passe que perde informação.
2. **Corrigir a ligação entre cor e profundidade.** No log `hdr-verificado`, procurar `id=728`. O alvo de cor ativo mede 1920×1080 e o de profundidade mede 1280×720. Em `crates/victory-gpu/src/draw.rs`, identificar o passe, o mip, a fatia e o viewport de `OMSetRenderTargets`. Verificar se o passe realmente lê ou escreve profundidade. O critério de aceite é executar o passe com anexos compatíveis, manter o conteúdo de profundidade utilizado pelo passe seguinte e eliminar a mensagem 728.
3. **Medir a falta de geometria por tipo de pipeline.** Contabilizar os motivos de descarte no primeiro quadro do mundo. Separar PSOs ainda em compilação, PSOs recusados e draws indiretos. A depuração também registrou rasterização conservadora indisponível, mensagem 647. Para mesh shaders, começar por uma família comprovadamente necessária nesse quadro e comparar uma implementação por compute/vertex com a saída esperada.
4. **Tratar a pressão dos 16 GiB por consumidor.** Comparar a mesma sequência e perfil, alterando uma variável por execução. Usar RAM disponível, bytes privados, commit do Windows, leituras de páginas, memória dedicada e compartilhada da GPU e tempo de cópias por quadro. O log mostrou janelas de centenas de milissegundos preparando cópias no host. Priorizar uploads e buffers temporários que permanecem vivos por vários quadros e medir o efeito do número de compilações de PSO simultâneas. O perfil gradual serve como ponto reproduzível. Sua superioridade em FPS ainda requer uma comparação controlada com a mesma build.
5. **Aceite para a fase de jogo.** Preservar abertura, menu, áudio e legenda. Salvar quadros consecutivos da saída final com geometria reconhecível e mudança de câmera ou personagem, avançar até o primeiro controle interativo e verificar estabilidade. Registrar o FPS e a memória nesse trecho antes de iniciar o polimento de texturas, iluminação e shaders.

Os controles que desativaram seis shaders de culling ou o carregamento antecipado de todas as texturas continuaram a falhar antes do ajuste HDR. Ambos ficaram restritos às pastas experimentais. O caminho normal mantém esses recursos ligados. Para depuração pontual, `VICTORY_D3D12_DEBUG=1` ativa a validação nativa no binário `diag`. A comparação de desempenho deve usar a mesma configuração de diagnóstico e captura nos dois lados.

### Reprodução exata da medição gradual

O comando abaixo corresponde às opções do teste documentado. O roteiro requer um nome de pasta novo e encerra seu próprio processo de jogo ao atingir o limite de tempo. O CSV usa UTC. Para o uso interativo, o lançador no início do documento deixa a sessão sob controle do usuário.

```powershell
$execucao = 'D:\Leonida\victory-work\execucoes\game-init-20261126-030222'
$nome = 'hdr-retomada-' + (Get-Date -Format 'yyyyMMdd-HHmmss')
$env:LEONIDA_TEST_SECONDS = '340'
python (Join-Path $execucao 'medir-memoria.py') $nome `
    'TEXTURE_STAGE_MB=32' 'TEXTURE_STAGE_MS=16' 'TEXTURE_CATCHUP=0' `
    'BAKE_TEXTURES_MS=32' 'EARLY_TEXTURES_MS=8' 'CAPTURE_WORLD=1' `
    'CAPTURE_WORLD_ALSO=0,1,3,4,10,15,20,40,60,100' `
    'CAPTURE_FRAMES=2000,2100,2200,2250,2300,2350,2400,2450,2500,2550,2600,2650,2700,2750,2800,2850,2900,2950,3000,3050,3100,3200'
```

### Primeira legenda e geometria na RX 580 — 26 de novembro de 2026

O jogo e os RPFs desta série de testes ficam em `E:\build-phase1`. O diagnóstico usa o perfil Series S, o Xeon e a RX 580 do usuário, com 15,845 GiB físicos disponíveis para o Windows. O laboratório desta rodada fica em `D:\Leonida\victory-work\execucoes\rx580-polimento-20261126-0911`. Cada execução possui perfil, log, amostras de memória e capturas próprios. O cache de shaders é compartilhado. Os números de quadro mudam com o tempo de entrada e a compilação dos pipelines.

| Execução | Evidência observada |
| --- | --- |
| `game-init-20261126-030222\rx580-planos-20261126-090026` | No quadro 2153, os 2.073.600 pixels do plano da cena estavam com RGB zero. A legenda aparece no plano 4K de interface. Os PNGs dos dois planos e o quadro composto estão em `frames`. |
| `passes-3d` | O quadro 2403 apresentou 1.381 chamadas mesh descartadas. Noventa usavam o mesmo alvo de profundidade 1280×720. A família mesh `9214ed391b7f8483` com pixel `b8e4a3f98d0d271e` apareceu em 23 delas. A leitura da profundidade retornou zero. O arquivo `analise-passos.json` associa alvos e chamadas. |
| `familia-9214` | O validador oficial aceitou compute e vertex SM 6.5. O driver criou o PSO compute e o PSO gráfico com o pixel shader original. No quadro 2765, o registro contém 22 chamadas indiretas encaminhadas para a família. A profundidade capturada continuou zerada. Esta execução usou a cópia isolada do código de teste e a instrumentação de alvos. |
| `sonda-tres-familias` | O driver aceitou também `38ad582f523fd7cf` e `45f081396c2c59ba`. No quadro 2676, o alvo principal de 1280×720 passou a ter 447 pixels com profundidade diferente de zero, dos 921.600, com máximo de 0,001087. O quadro composto mostra créditos sobre fundo preto. Houve 115 registros indiretos das três famílias ligados a esse alvo e ainda havia outros shaders em compilação ou recusados. A execução alcançou o limite de tempo do roteiro. |
| `sonda-sete-familias` | No quadro 2647, os alvos de cor de 1280×720 já mostram estruturas do cenário. O maior valor lido na profundidade foi 0,907438 e 3,028% dos pixels superaram o mínimo. O quadro apresentado contém a legenda sobre fundo preto. Das 32 chamadas amostradas, 17 diretas e oito indiretas produziram triângulos com índices distintos na amostra. Sete indiretas não emitiram grupos. O maior desenho amostrado teve 26.112 índices reservados. Os arquivos `producao-mesh.json` e `passes-2647.jpg` preservam as leituras e a comparação visual. |
| `mesh-completo` | O driver criou 486 pipelines emulados durante a execução, abrangendo 344 shaders mesh. No quadro 2614, cor e profundidade mostram prédios, calçada e postes a 1280×720. O alvo RGBA16F da cena chegou a 1,333 em ponto flutuante. Os dois alvos RGBA16F capturados a 1920×1080 saíram pretos, e a composição mostrou a legenda. A sequência e os alvos estão em `passes-2614.jpg`, `passes-cor-2614.jpg` e `sequencia-apresentada.jpg`. O log do título registra que o carregamento dos pipelines pré-compilados do FSR4 caiu no caminho alternativo NewBE. Esse registro por si só não identifica qual passe perdeu a cor. |
| `hdr-apresentacao-fila` | A ampliação espacial da cor linear RGBA16F do jogo colocou o cenário na saída a 1920×1080. Em `frames\frame-2635.png` aparecem o prédio, os créditos e a legenda. O produtor estava associado à mesma apresentação, `frame=2635 rendered=Some(2635)`. A rua permanece escura. A captura veio da saída efetivamente apresentada. |

**Memória e custo no Xeon.** Na comparação inicial, reduzir a janela de espelhamento de 4 MiB para 1 MiB levou o pico observado de memória privada de 16,60 para 15,51 GiB. A memória física livre caiu para cerca de 0,01 GiB em ambas. O volume mediano copiado nas janelas de relatório entre 90 e 160 segundos após o marcador subiu de 67,3 para 168,5 MB. As execuções podem estar em pontos distintos do diálogo. O tamanho padrão foi preservado.

O experimento `VICTORY_PARTIAL_REFRESH=1` usa o histórico de escrita do Windows para reaproveitar trechos de páginas já sincronizados. Na execução `copias-com-entrada`, o contador acumulou 7.771,9 MB de cópias evitadas. A memória privada chegou a 15,56 GiB e a memória de GPU compartilhada a 6,38 GiB. A memória física disponível chegou a menos de 0,01 GiB. O contador mede tráfego acumulado. Resultados de FPS exigem controle com a mesma versão, entrada e instrumentação. A execução `copias-parciais` ficou no seletor de conta e deve ser excluída dessa comparação.

**Implementação local.** O caminho de mesh por software executa a lógica do shader original em compute, grava atributos e índices em buffers limitados e os consome em um desenho indexado com o pixel shader do jogo. A conversão preserva o caminho nativo nas placas com suporte. Para a RX 580, uma lista explícita de famílias ativa o piloto. `VICTORY_MESH_EMUL=1` habilita todas para diagnóstico e `VICTORY_MESH_EMUL=0` desativa a conversão. A leitura dos planos em `VICTORY_CAPTURE_PLANES=1` usa o mesmo quadro selecionado para os alvos e registra a identidade de cada superfície. As suítes integradas desta etapa registraram 232 testes de shaders e 130 de GPU aprovados, com seis ignorados.

**Apresentação espacial experimental.** O perfil usa `VICTORY_SPATIAL_SCENE_PS=1fc275e1f758fde5,b37565055f2f7d3b`. Esses dois pixel shaders escreveram no alvo RGBA16F identificado no quadro 2614. O runtime guarda a referência ao alvo enquanto a lista está em uso. No envio das listas para a fila da GPU, ele associa a última escrita à apresentação. Quando recebe a imagem do mesmo quadro, o compositor amostra essa textura com filtro bilinear, converte a cor linear para SDR e combina a interface original. Na ausência do produtor, ele usa os planos normais do título. A origem depende dos passes identificados nesta build. Outros ângulos e transições precisam de validação visual. Para investigar a saída original, executar sem essa opção e seguir o primeiro consumidor de cor HDR que produz preto a 1080p. Entre as rodadas descartadas, `hdr-espacial` encontrou uma falha de compilação HLSL corrigida e `hdr-espacial-verificado` selecionava a textura tarde em parte dos quadros. O compilador HLSL do próprio runtime agora tem um teste de regressão.

**Reprodução.** O roteiro `medir-rodada.py` no laboratório grava o perfil de cada execução. O arquivo `perfil.json` registra as opções exatas e `resultado.json` distingue término pelo limite de tempo de uma saída do jogo. Para comparar o mesmo passe, selecionar `VICTORY_DUMP_TARGETS=world+12` e `VICTORY_DUMP_EXTENTS=1280x720,1920x1080`. O marcador `world` é o primeiro quadro a alcançar 500 desenhos e não identifica por si só o início do controle pelo jogador. Para isolar uma família em GPUs sem mesh nativo, usar `VICTORY_MESH_EMUL_ONLY=9214ed391b7f8483` e `VICTORY_VALIDATE_MESH=1`. Para inspecionar o que a GPU realmente escreveu, `VICTORY_MESH_OUTPUT_PROBE=1` salva os argumentos indiretos e uma amostra dos índices e vértices associados a até 32 chamadas no quadro selecionado. Gravar um nome de pasta novo por rodada. A compilação e os artefatos auxiliares ficam no D:.

### Medições a partir da primeira apresentação da cena

O arquivo `quadros.csv` guarda o intervalo entre chamadas de apresentação do título com `VICTORY_FRAME_TIMES`. A marca no log `presenting the rendered HDR scene` inicia a janela. O percentil 95 indica o tempo abaixo do qual ficaram 95% dos intervalos medidos. O seletor de conta ficou perto de 30 FPS e está fora dessas janelas. A entrada automática usada na medição exige o recurso Cargo `victory-hle/scripted-input`. A validação nativa isolada exige `victory-gpu/d3d12-debug` e `VICTORY_D3D12_DEBUG=1`. As medições de desempenho rodam com a camada de depuração desligada.

As primeiras versões leves saíram após 96,4 s em `medida-720` e 94,2 s em `medida-1080`. Em `validacao-leve-1080`, a camada nativa registrou `DispatchMesh` com o PSO de vertex, mensagem 951, imediatamente antes de `Close` retornar `E_FAIL`. A decisão entre mesh nativo e emulado agora consulta uma vez o PSO publicado pelo compilador assíncrono. O caminho nativo também verifica se o PSO recebido é emulado. Em `despacho-1080` e `despacho-720` a execução ultrapassou esse ponto e apresentou o cenário.

| Execução | Primeiros 90 s desde a cena | RAM privada máxima / física disponível mínima | Saída observada |
| --- | --- | --- | --- |
| `despacho-1080` | 86 quadros em 89,73 s, 0,96 FPS, mediana 1.021 ms, P95 2.532 ms | 15,08 / 0,26 GiB | Cena 1280×720, primário 1920×1080 e UI 3840×2160. Na janela seguinte de 70 s houve 1,08 FPS. |
| `despacho-720` | 78 quadros em 89,75 s, 0,87 FPS, mediana 936 ms, P95 3.036 ms | 15,10 / 0,03 GiB | Mesmo tamanho das três superfícies, apesar da alteração na cópia de `settings.xml` e do modo de exibição anunciado ao jogo. |

O compositor pode limitar a altura de sua saída com `VICTORY_COMPOSE_HEIGHT` e conserva a proporção, as coordenadas das superfícies do título e a resolução interna de renderização. O cache experimental `VICTORY_MESH_PROGRAM_CACHE=1` armazena o par compute/vertex em uma entrada específica para essa conversão, sob o cache configurado no D. A chave inclui as opções de tradução, o conteúdo do mesh original e o DXIL do pixel shader vinculado. O runtime verifica a integridade e o tipo dos dois estágios na leitura. As traduções nativas v7 continuam com suas chaves anteriores.

| Execução com saída real a 1280×720 | Tempo desde o início do processo até a primeira cena apresentada | Primeiros 90 s de cena | Memória privada máxima / RAM disponível mínima nesse intervalo |
| --- | --- | --- | --- |
| `cache-frio-720` | 150,7 s | 1,35 FPS, mediana 700 ms, P95 1.332 ms | 14,80 / 0,42 GiB |
| `cache-quente-720` | 116,1 s | 1,07 FPS, mediana 767 ms, P95 2.206 ms | 15,15 / 0,05 GiB |
| `rehash-720`, agrupar verificações de memória como no 7900 XTX | 111,4 s | 0,85 FPS, mediana 938 ms, P95 3.513 ms | 15,38 / 0,23 GiB |
| `janelas-2m-720`, janelas de 2 MiB com `VICTORY_WINDOW_TAILS=1` | 108,1 s | 0,82 FPS, mediana 834 ms, P95 3.739 ms | 15,39 / 0,06 GiB |
| `confirmacao-piloto`, repetição do perfil manual após o teste de iluminação | 113,5 s | 0,74 FPS, mediana 796 ms, P95 4.129 ms | 14,46 / 0,17 GiB |

Os nomes frio e quente descrevem apenas o cache novo dos pares de mesh. A biblioteca de PSOs e os shaders nativos já existiam nos dois ensaios. A conferência dos arquivos pelo horário e formato encontrou 194 pares (4.463.528 bytes) gravados na primeira abertura e mais 11 na segunda. O log da segunda confirmou ao menos 192 pares reutilizados. As sessões seguintes encontraram outras combinações de shaders, portanto o conteúdo do cache evoluiu entre ensaios. Houve uma antecipação de 34,6 s até a marca da cena nesta repetição. O resultado por quadro variou, com mais paginação e cópias nas janelas lentas. A captura `cache-quente-720\janela-110439534.png` veio diretamente da área cliente do processo e mostra a arte animada dos créditos durante a introdução. A imagem da rua com a geometria e a legenda está em `hdr-apresentacao-fila\frames\frame-2635.png`.

O piloto manual usa a configuração `cache-quente-720`. O agrupamento de verificações reduziu a mediana das passagens de hash da GPU de 248 para 234,5 por quadro entre as amostras do log, enquanto o P95 do quadro aumentou nesta rodada. Com janelas de 2 MiB, o censo aos 150 s contou 1.331 janelas com 3.231 MiB, diante de 694 com 2.988 MiB na referência quente. Janelas de tamanhos diferentes podem cobrir a mesma memória do título. O perfil preserva a grade de 4 MiB e os intervalos de cópia parcial validados. Para repetir os cálculos, usar `resumir-ritmo.py` e `contadores-cena.py` no laboratório do D.

No teste anterior com depuração completa, `debug-lista-1080`, ocorreu também `DrawInstanced` com PSO `D32_FLOAT_S8X24_UINT` e DSV ausente (mensagem 615). O log registrou um alvo de cor 1920×1080 vinculado com profundidade 1280×720. Para corrigir a profundidade, identificar o PSO e o retângulo da chamada específica e preservar as leituras e escritas do desenho. A mensagem 615 ocorreu depois de aparecer a cena nesse teste. É uma investigação distinta da chamada de mesh na entrada.

### Compartilhamento de memória no driver da RX 580

Em `cache-frio-720`, a sonda com recursos próprios confirmou que a GPU lê os bytes de uma seção criada com `SEC_COMMIT` e que a CPU vê a escrita de volta. A criação de um heap com `OpenExistingHeapFromAddress1` para um subintervalo privado retornou `0x80004002`. O driver aceitou abrir uma alocação privada inteira pela interface antiga. `OpenExistingHeapFromFileMapping` recusou a seção reservada usada pelo jogo. A sonda trabalhou em 4 MiB e os ensaios rodaram com o caminho normal de cópia para a memória do jogo. A chamada antiga envolve a região inteira de `VirtualAlloc`. [Documentação do Direct3D](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device3-openexistingheapfromaddress)

O censo dessa execução encontrou 667 janelas de memória somando 2.856 MiB na entrada da cena. Havia 1.632 MiB em janelas com páginas sem mapeamento, 636 MiB em memória privada parcialmente comprometida ou protegida e 36 MiB em janelas contíguas de uma seção. Nos buffers do título havia mais 144 MiB contíguos em seções. As categorias descrevem intervalos endereçados pelo runtime e têm tamanhos diferentes da RAM física residente. Para o próximo ajuste, medir quais páginas dessas janelas são efetivamente lidas e preservar todas as páginas que os shaders possam acessar por endereçamento indireto.

**Teste físico de uma alternativa do Belobug.** Em `prova-alias-fisica.log`, o teste `inplace::tests::native_reserved_section_alias` criou uma seção reservada própria, comprometeu só duas páginas de 64 KiB e criou uma segunda vista do mesmo trecho. A interface `ID3D12Device3` abriu um heap de exatamente 131.072 bytes sobre essa vista. A GPU leu o padrão escrito pela CPU e gravou novos bytes que apareceram na outra vista. A sonda liberou o recurso, o heap e as vistas. Esse resultado valida o mecanismo com dados controlados. Para usá-lo no jogo, o próximo teste precisa remapear uma página entre a gravação e a execução de uma lista, conferir qual recurso cada descritor vê e reter a vista antiga até a conclusão da GPU. Aplicar um limite aos bytes retidos. O perfil do piloto continua usando cópias nesse caso.

Na segunda prova física, em `prova-remapeamento-fisico.log`, a fila recebeu uma cópia presa a uma fence. O teste trocou as páginas do endereço virtual simulado, manteve a vista antiga viva, liberou a fila e leu o resultado. O comando em voo viu o padrão antigo e um comando novo viu o padrão substituto no mesmo endereço do título. A invalidação da tabela do runtime agora considera todas as janelas sobrepostas, inclusive as que começam a mais de 4 MiB do remapeamento e buffers-pai com mais de 256 registros intermediários. A próxima integração precisa verificar a troca do descritor no heap persistente do jogo, o tempo de vida de cada vista e o orçamento total. Os números de RAM e FPS do jogo foram medidos usando o caminho de cópia.

**Referência visual para iluminação.** A captura direta da janela em `rehash-720\janela-110915200.png` mostra cabelo e olhos no rosto de um personagem, com quase toda a pele em preto. A captura de cerca de sete segundos antes, `janela-110908439.png`, mostra outro enquadramento com os créditos. Nesse ensaio a luz ambiente substituta estava ativa e recebeu profundidade a 1280×720. A presença dessa mensagem, sozinha, não comprova que a iluminação chega ao material da pele. Para localizar a perda, comparar a cor do material, a iluminação difusa e o HDR final no mesmo desenho do personagem.

Em `luz-original-720`, o ensaio com `VICTORY_BVH_BUILDER=1` e `VICTORY_AMBIENT=off` terminou aos 135,6 s com exceção de acesso `0xC0000005` no título, antes do marcador de apresentação da cena. O relatório registra uma escrita em endereço nulo. O log também contém o fallback FSR4 já visto nas execuções que apresentaram imagem. A causa desta exceção continua sem atribuição. O piloto manual preserva a luz ambiente e o caminho estável usado na captura do rosto.

Em `confirmacao-piloto`, o primeiro HDR apresentado foi o quadro 2757. A fonte e a saída mediam 1280×720. O log confirmou ao menos 576 reutilizações do cache de pares de mesh. O piloto chegou ao limite programado de 257,2 s. As capturas `janela-111859359.png`, `janela-111929956.png`, `janela-111956496.png` e `janela-112020954.png` mostram, em ordem, o personagem de costas na rua, outro enquadramento com diálogo, os créditos animados e um rosto. A sequência está em `confirmacao-piloto/sequencia.jpg`. O roteiro só enviou confirmação do menu até 94 s. Essas mudanças de enquadramento ocorreram durante a sequência automática. Nos primeiros 90 s desde o HDR, a mediana das amostras do log foi 655,5 ms na preparação de 121,3 MB de cópias, 237 ms na GPU e 287,9 ms na devolução de 31,9 MB. A mediana de páginas lidas do disco no sistema foi 7.239 por segundo. Atribuir o custo total ao processamento de shaders esconderia a pressão de memória observada.

**Interação e trecho após os créditos.** Em `controle-cena`, as quatro entradas XInput estavam desconectadas. O controle virtual recebeu um roteiro com movimento para frente, rotação para a direita e confirmação prolongada. A saída 1280×720 apresentou o primeiro HDR no quadro 2758. O processo permaneceu ativo até o encerramento pelo monitor aos 372,2 s. A janela mostrou uma personagem com pele e roupa de cor uniforme, outra com cabelo detalhado e rosto escuro e, em seguida, uma rua iluminada com uma torre ao fundo. Os originais são `controle-cena/janela-112843591.png` e `controle-cena/janela-112937187.png`. O roteiro já alcança esses enquadramentos, mas não há um marcador do modo de controle nem uma trajetória que se possa atribuir à entrada.

O arquivo `controle-cena/percurso.json` separa apresentações de créditos e quadros com pelo menos 500 desenhos. Nos primeiros 90 s desde o HDR houve 99 apresentações, 97 com pelo menos 500 desenhos. Entre 160 e 250 s houve 43 apresentações (0,48 por segundo de relógio), 41 densas, e um intervalo de 35,5 s entre quadros. O pico privado do processo em toda a rodada foi 18,18 GiB e a RAM física livre chegou a 0,074 GiB. O pico privado inclui memória paginada. Para comparar perfis, usar `comparar-percurso.py`, que conta cada apresentação no intervalo e inclui na duração o tempo parado nas respectivas bordas. `resumir-ritmo.py` calcula percentis de intervalos terminados na janela. A taxa que ele calcula sobre a soma desses intervalos pode superestimar o ritmo quando uma pausa longa atravessa a borda.

**Primeiro ensaio de texturas reduzidas.** `texturas-1mip` usou o mesmo binário, perfil inicial e roteiro de controle de `controle-cena`, com uma mudança, `VICTORY_TEXTURE_DROP_MIPS=1`. A opção reduz um nível de texturas 2D elegíveis com ambos os lados de pelo menos 512 texels e mais de um nível. A saída permanece 1280×720. O pico privado passou de 18,18 para 16,62 GiB. Nos primeiros 90 s desde o HDR, a taxa passou de 1,10 para 0,80 FPS. No intervalo de 160 a 250 s passou de 0,48 para 1,38 FPS, com uma pausa de 26,8 s. O mínimo de RAM física livre foi 0,016 GiB. Nos primeiros 90 s, a mediana das amostras com contadores foi de 99,6 MB de cópias por quadro e 25,5 MB de retorno, ante 105,2 e 34,5 MB no controle. As cenas não avançam em sincronia entre execuções. A montagem `texturas-1mip/sequencia.jpg` mostra as personagens e o cenário diurno, incluindo defeitos no rosto, no chão e no veículo.

Nesse ensaio, o código de cópia em `crates/victory-gpu/src/list.rs` também registrou que ignorava cópias ao encontrar uma textura com níveis omitidos. O código local passou a traduzir o índice de cada subrecurso preservado, inclusive na leitura de volta para buffer. A região mantém as coordenadas do nível original. A cópia integral é permitida quando as duas texturas têm os mesmos níveis preservados e layouts compatíveis. A suíte inclui um teste das bordas entre níveis omitidos, presentes e o início do próximo plano.

Em `mip-copias-corrigidas`, o jogo solicitou os níveis 0 e 1 de uma textura com dez níveis mantidos. O runtime identificou o primeiro como omitido e traduziu o segundo para o nível zero do host. A rodada alcançou o quadro HDR 2760 e terminou pelo monitor aos 374,3 s. O pico privado foi 16,38 GiB. Nos primeiros 90 s, 46 das 223 apresentações tinham pelo menos 500 desenhos. Nesses 46 quadros, a mediana foi 1.206 ms e o P95, 4.737 ms. A captura da janela mostrou silhuetas e um céu quase branco após as legendas, enquanto o ensaio anterior mostrava rostos, roupa e rua com mais variação de cor. A comparação não isola a causa da diferença visual. Para reproduzir o caminho novo em uma recompilação atual, usar `VICTORY_RETAINED_MIP_COPIES=1` com `VICTORY_TEXTURE_DROP_MIPS=1`. A conversão de cópias ficou experimental e desligada no lançador manual. O próximo teste desta opção é identificar o destino de cada cópia, confrontar o conteúdo do nível preservado antes e depois e verificar a exposição do HDR no mesmo quadro.

**Validação da entrega local.** As suítes de biblioteca passaram com 232 testes de shaders e 135 testes de GPU aprovados. Quatro testes de shaders e três de GPU são ignorados na execução padrão. A prova física de remapeamento, um dos três últimos, também passou quando executada explicitamente. Os registros são `verificacao-entrega.log`, `testes-mip-opcional.log` e `prova-remapeamento-fisico.log`. A checagem `cargo xtask policy` aceitou 179 arquivos. As duas opções de 720p do lançador tiveram a criação do perfil manual conferida sem entrada automática e sem captura ligada. A execução final `verificacao-opcao-mip`, com o binário recompilado e a opção experimental explicitamente ligada, confirmou a tradução do nível 1 para 0 e apresentou o HDR no quadro 2727. O monitor encerrou a rodada aos 154,1 s.

### Próximos ajustes a partir desta medição

1. **Rosto escuro.** Capturar no mesmo quadro o G-buffer de cor do material da pele, a luz difusa e o alvo HDR levado ao compositor. Identificar o primeiro passe que perde a cor. Comparar pele, cabelo e tecido separadamente, pois nesta cena já há cabelo e olhos visíveis. A captura de janela serve para conferir o resultado final de qualquer ajuste.
2. **Cópias e RAM.** No pior trecho, correlacionar bytes lidos por intervalo com as janelas que contêm páginas ausentes. A redução global de janelas aumentou a duplicação de intervalos. A sonda já verificou o remapeamento de uma lista em voo. O próximo ensaio é ligar uma vista de leitura pequena a um descritor persistente no runtime, remapear o intervalo e confirmar a substituição da entrada em submissões posteriores. Medir bytes efetivamente evitados e pico de páginas presas sob um orçamento pequeno, mantendo a cópia para intervalos inelegíveis.
3. **Validar interação.** Com a pele e a rua visíveis, registrar a passagem da cutscene ao controle, aplicar movimento e rotação de câmera e repetir o mesmo percurso. Guardar o vídeo da janela e os intervalos de apresentação para ao menos cinco minutos. Menu, crédito animado e movimento de câmera dirigido pela cutscene correspondem a marcos anteriores ao controle do personagem.
