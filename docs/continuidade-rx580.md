# Continuidade da RX 580 — 26 de novembro de 2026

**O menu, a abertura, o áudio, os créditos animados e as legendas em português funcionam nesta máquina.** A build passou pelo ponto em que o Direct3D perdia o dispositivo ao iniciar a cena. O quadro 2528 mostra créditos e legenda sobre fundo preto. O quadro 2752 já mostra arte colorida da abertura. A geometria da primeira cutscene, o mundo 3D reconhecível e o controle do personagem continuam sem confirmação visual.

O ponto de retomada é a árvore de trabalho local da branch `amd-rx580`, sobre `c679539`. Há mudanças locais de vários colaboradores. O arquivo novo `crates/victory-gpu/src/host/display.rs` faz parte da build. Um checkout limpo desse commit, sozinho, perde o compositor e as demais correções locais. Os resultados de NVIDIA no README referem-se a outra máquina.

## Máquina, arquivos e fases

| Item | Estado verificado |
| --- | --- |
| Host | Windows 10 22H2, build 19045. Xeon E5-2666 v3. RAM física utilizável de 15,85 GiB. |
| GPU | Radeon RX 580 2048SP, driver `31.0.21924.61`. O driver informa **8 GiB de VRAM** no campo de 64 bits. Shader Model 6.5, Wave64 e ausência de suporte nativo a mesh shaders. |
| Fases 1 a 4 | O pacote Xbox `1.0.2.1` está integrado em `E:\build-phase1`. As 108 entradas do manifesto estão presentes com os tamanhos esperados, incluindo áudio, animações, dados, packs, navmeshes e levels. Os dois arquivos adicionados por último também tiveram SHA-256 conferido com o manifesto. |
| Arquivos finais | `gameos.xvd` tem 348.069.888 bytes e `Update.alignmentchunk` tem 1 byte. O menu já funcionava antes da chegada dos dois. O caminho testado usa a plataforma HLE no Windows. |
| Discos | Build do jogo e fases no E. Binário de release em `E:\victory-work\target\release\victory.exe`. Binário de diagnóstico em `D:\Leonida\victory-work\target\diag\victory.exe`. Cache, perfil de teste, temporários, logs e capturas ficam no D quando se usa o lançador. |
| Paginação e depuração | Arquivo de paginação observado em `D:\pagefile.sys`, com 19 GiB alocados. As Ferramentas Gráficas opcionais do Windows foram instaladas com autorização. O DISM retornou 0 e a API nativa de depuração passou a responder. |

## Como retomar na mesma máquina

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

## Próximos ajustes em ordem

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
