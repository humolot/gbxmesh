# Validação externa

*Versão em inglês: [`external-validation.md`](external-validation.md). Esta é o original.*

O relatório do motor descreve **o que ele escreveu**, não o que o outro lado
leu. Um importador aceita calado muita coisa incompleta, e nenhuma quantidade
de teste próprio cobre essa diferença. Este documento registra o que foi
verificado por ferramenta de fora, quando, e o que continua sem verificação.

## Como repetir

```sh
blender --background --python tools/inspecionar_glb.py -- \
  out/val/relatorio.json out/val/faisca.glb out/val/morfos.glb
```

O script grava o relatório em **arquivo**, não na saída padrão: o Blender
escreve o próprio log nela, intercalado, e separar os dois depois falha de
formas interessantes.

## O que ele checa, e por quê

Não é "o arquivo abre". É se o que o motor prometeu está lá **e funciona**:

- Osso com o nome declarado, e nenhum vértice sem peso. Vértice sem peso não
  deforma: fica parado enquanto o resto do corpo se move, e ninguém vê isso
  num import bem-sucedido.
- Animação aplicada num quadro do meio, medindo **quanto a malha se moveu**.
  Canal que existe e não move é canal morto, e a contagem de canais sozinha
  não distingue os dois.
- Cada alvo de morph com peso cheio, um a um, medindo o deslocamento.
- Textura ligada ao material, com o tamanho da imagem.

## Resultado — Blender 5.3.0, 10 de dezembro de 2026

Quatro modelos, importados sem ajuste manual nenhum.

| arquivo | o que foi conferido | resultado |
| --- | --- | --- |
| `faisca.glb` | 10 malhas, 13.090 vértices, 26.000 triângulos | bate com o relatório do motor |
| | 12 ossos, nomes preservados | `raiz`, `tronco`, `cabeca`, `orelha_L`… |
| | vértices sem peso | **zero** |
| | influências por vértice | 2,935 de média |
| | animação `acena`, 16 canais, quadros 0–36 | **move a malha 9,65 cm** |
| `morfos.glb` | 5 alvos com os nomes declarados | todos presentes |
| | deslocamento de cada um | 0,074 / 0,050 / 0,086 / 0,269 / 0,188 m |
| `rosto.glb` | textura ligada ao material | `pele_atlas`, 768×768 |
| | UV | em todas as 5 malhas |
| `elenco.glb` | 6 malhas, cor por vértice | todas |

Os deslocamentos dos morphs batem **com três casas** com o que o manifesto do
motor declarou antes de exportar (0,074 / 0,05 / 0,086 / 0,269 / 0,188). Duas
ferramentas independentes chegaram ao mesmo número.

## Uma hipótese errada que a validação quase produziu

A primeira versão do script acusou **42 vértices sem peso** no personagem —
contra o `orphans: 0` do motor. Parecia defeito do exportador.

Não era. O importador do Blender cria uma icosfera de 42 vértices como
**forma de exibição dos ossos**, oculta, na coleção `glTF_not_exported`.
Contá-la como geometria do modelo é erro do instrumento, não do arquivo. O
script agora ignora essa coleção, e o comentário no código explica por quê —
senão alguém a remove daqui a seis meses.

A lição vale além deste caso: ferramenta externa também mede errado, e a
primeira discordância entre duas medidas não diz qual das duas está errada.

## O que continua SEM verificação

- **Unity e Godot.** Não estão instalados nesta máquina. O portão da fase 7
  dizia "abrindo em Unity, Godot e Blender sem ajuste manual": **um terço
  está cumprido**, e os outros dois não foram tentados.
- **glTF-Validator oficial da Khronos.** Não rodou. O Blender é um consumidor
  rigoroso, mas não é o validador do formato: ele aceita arquivos que violam a
  especificação em pontos que o importador não usa.
- **Motor de jogo em execução.** Importar não é rodar. Nada aqui diz como o
  personagem se comporta num jogo.

## C ABI chamada de C — 11 de dezembro de 2026

Teste em Rust prova que a fronteira funciona do lado de Rust, que é o lado
fácil. O que importa é chamar de C, com o cabeçalho escrito à mão, ligando
contra a biblioteca compartilhada.

```sh
cargo build --release -p gbx-ffi
gcc -O2 -I crates/gbx-ffi/include crates/gbx-ffi/examples/demo.c \
    -L target/release -lgbxmesh_c -o out/tmp/demo
PATH="$PWD/target/release:$PATH" ./out/tmp/demo
```

Com gcc 16.2 (MinGW-W64) e o toolchain `x86_64-pc-windows-gnu`:

```
gbxmesh 0.1.0
triangulos: 720
vertices:   475
glb: 23476 bytes, assinatura glTF
png: 21280 bytes
erro esperado: linha 2: a parte `x` precisa começar por uma primitiva; …
ok
```

O programa em C constrói o modelo, exporta GLB, renderiza PNG, grava os dois
em disco e recebe a mensagem de erro **legível** quando a fonte está errada.
A biblioteca compartilhada tem 2,8 MB.

Há ainda um teste que compara os símbolos exportados pelo `lib.rs` com o que
o cabeçalho declara. Cabeçalho escrito à mão sai de sincronia em silêncio, e
o sintoma — um símbolo que não resolve ao ligar — aparece longe da causa.

## Módulo Python e wheel — 11 de dezembro de 2026

```sh
cargo build --release -p gbx-py
cp target/release/gbxmesh.dll out/py/gbxmesh.pyd      # .so no Linux e no macOS
python crates/gbx-py/examples/elenco.py
python tools/empacotar_wheel.py
pip install --no-deps --no-index --target out/wheeltest dist/gbxmesh-0.1.0-*.whl
```

O exemplo gera cinco corpos variando só números, e confere a propriedade que
o morph usa:

```
gbxmesh 0.1.0 — paralelo: True
  guarda       888 tri  altura medida 1.88 m  7.4 cabeças
  corredora    888 tri  altura medida 1.65 m  7.4 cabeças
  contador     888 tri  altura medida 1.71 m  7.4 cabeças
  garoto       888 tri  altura medida 1.33 m  6.2 cabeças
  gigante      888 tri  altura medida 2.17 m  8.5 cabeças

5 corpos, 540 vértices cada — a mesma malha
```

Os números batem com os do elenco feito em `.gbx`, o que era de esperar: é o
mesmo núcleo.

A wheel sai com 835 KB, instala por `pip` sem rede e sem dependências, e o
módulo importado dela constrói, exporta GLB e renderiza. A instalação do
teste foi em `--target out/wheeltest`, para não mexer no ambiente Python da
máquina.

**O que a wheel NÃO resolve:** ela serve a plataforma que a construiu, e só.
Distribuição de verdade — Windows, macOS, Linux manylinux, várias
arquiteturas — é maturin com uma matriz de CI, e este repositório não tem CI
nenhum. O empacotador aqui usa só a biblioteca padrão do Python, de propósito:
seria estranho que a ferramenta de empacotar quebrasse a promessa de não
instalar nada.

## Editor de nós — 11 de dezembro de 2026

```sh
gbxmesh edit models/natureza.gbx          # abre o navegador em 127.0.0.1:8787
```

Conferido no navegador com `models/natureza.gbx`: 22 nós em colunas de
dependência, com arestas, prévia renderizada ao lado, `14.492 triângulos, 8
partes`. Trocando `array line n=7` por `n=3` no texto, a árvore encolheu na
imagem e a contagem caiu para `14.436` — o ciclo editar → avaliar → ver fecha.

### Por que sobre a FONTE e não sobre o `.gbxg`

O roteiro dizia "editor de nós sobre o `.gbxg`". Medindo antes de escrever:

| arquivo | o que o autor escreveu | o que o grafo tem |
| --- | --- | --- |
| `robot.gbx` | 53 linhas, **16 blocos** | **38 nós**, 27 deles `name`/`transform`/`material`/`pivot` |
| `faisca.gbx` | 156 linhas, duas esculturas por SDF | **2 nós `field`** opacos, cada um uma fita |

O grafo é ótimo para a máquina avaliar e péssimo para a pessoa editar: 71% de
encanação num caso, e no outro sessenta linhas de autoria viradas duas caixas
sem conteúdo visível. Um editor sobre ele mostraria uma vista **pior** do
modelo do que o próprio arquivo.

Então os nós são os blocos de topo da fonte, e as arestas vêm de `from`, `on`,
`parent` e `rig`. Isso também resolve de graça o problema de ida e volta: a
fonte **é** o formato, então gravar não perde nada.

A posição dos nós fica fora do arquivo de propósito. O grafo é endereçado por
conteúdo: se arrastar um cartão mudasse a fonte, mudaria o hash, e o cache
reconstruiria o modelo inteiro porque alguém moveu uma caixa.

## Playground em WebAssembly — 11 de dezembro de 2026

```sh
rustup target add wasm32-unknown-unknown
cargo build --release -p gbx-wasm --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/gbxmesh_wasm.wasm playground/gbxmesh.wasm
python -m http.server -d playground 8080
```

Conferido numa aba de verdade. O módulo tem **1,08 MB** (413 KB comprimido) e
o motor roda inteiro ali: construir, renderizar e exportar GLB, sem servidor.

| caso | triângulos | construir | renderizar 560 px |
| --- | ---: | ---: | ---: |
| árvore do exemplo | 124 | 1 ms | 184 ms |
| corpo paramétrico | 1 168 | 4 ms | 158 ms |
| terreno 40 m | 12 800 | 8 ms | 280 ms |
| esfera subdividida 5× | 20 480 | 10 ms | 746 ms |
| corpo por SDF | 56 292 | 501 ms | 2 013 ms |

GLB do terreno: 314 KB em 16 ms, com a assinatura certa.

**Um número desconfiado que valeu conferir:** o primeiro teste deu um terreno
de 2 triângulos. Rodei a mesma fonte nativamente — também 2. Logo wasm e
nativo concordavam, e o errado era meu teste: `res` no `terrain` é o tamanho
da célula em metros, não a contagem de células. Discordância entre duas
medidas não diz qual das duas está errada, e desta vez não era o motor.


## Visor 3D no playground, e dois defeitos que ele revelou — 11 de dezembro de 2026

O visor lê o GLB que o motor exporta e desenha em WebGL2, sem biblioteca. Ele
é, portanto, uma **terceira conferência da exportação**, depois do Blender e do
programa em C — e foi assim que apareceram dois defeitos que nenhum teste
pegava.

### 1. Três das quatro superfícies descartavam metade do modelo

O pipeline de textura, esqueleto, animação e morph vivia **dentro da CLI**. O
navegador, o Python e o C chamavam `to_glb` direto sobre a malha crua.
Resultado: nesses três, um modelo com `texture` saía **sem textura e sem UV**;
um com `rig` saía sem esqueleto; um com `morph` saía sem alvo. Sem erro. O
modelo construía, o arquivo saía, e o rosto não tinha olho.

Quatro superfícies montando a mesma coisa à mão é a garantia de que três ficam
para trás. Agora há um `Model::assemble` em `gbx-lang`, e as quatro o chamam.

### 2. Textura e rig não podiam coexistir

O desdobramento de UV **parte vértice na costura** — uma esfera de 273 vira
302. A pesagem do esqueleto vinha antes dele, então um modelo com os dois
recusava a exportação:

```
o rig tem pesos para 468 vértices e a malha tem 730
```

Alto, pelo menos. Mas significava que personagem texturizado e animado não
existia. Na montagem compartilhada a ordem está certa: desdobrar, pintar,
**depois** pesar.

Conferido nas quatro superfícies com um modelo que tem textura e rig:

| superfície | triângulos | texturas | skin | UV |
| --- | ---: | ---: | ---: | --- |
| CLI | 748 | 1 | 1 | sim |
| Python | 29 488 | 1 | — | sim |
| C | 29 488 | 1 | — | sim |
| navegador | 26 288 | 1 | — | sim |

### O que ainda não funciona junto

**Textura e morph.** Pelo mesmo motivo: o desdobramento parte vértice e o
delta deixa de valer. A guarda detecta e **descarta os morphs dizendo por
quê** — delta aplicado ao vértice errado não dá erro em lugar nenhum, o modelo
abre e o personagem se contorce. Há teste fixando esse comportamento.
