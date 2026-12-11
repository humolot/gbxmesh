# Playground

*Versão em inglês: [`README.md`](README.md). Esta é o original.*

A página roda o motor **no navegador**, por WebAssembly. Nada sobe para
servidor nenhum: a fonte, a geometria e o PNG ficam na aba.

## Construir

```sh
rustup target add wasm32-unknown-unknown        # uma vez
cargo build --release -p gbx-wasm --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/gbxmesh_wasm.wasm playground/gbxmesh.wasm
```

Depois é só servir a pasta por qualquer servidor estático:

```sh
python -m http.server -d playground 8080
```

## O que a página faz

- **Visor 3D** com órbita e zoom, lendo o **mesmo GLB** que o botão Baixar
  entrega. O visor não tem rota própria: o que aparece na tela é o arquivo, e
  não uma segunda implementação que poderia divergir dele. De quebra, ele é
  uma terceira conferência da exportação, depois do Blender e do programa em C.
- **Render do motor** no outro botão, com oclusão de ambiente e sombra. É mais
  lento e é o acabamento que o motor promete; o visor é para navegar.
- **Abrir e arrastar** um `.gbx`, **gravar** o texto e **baixar** o `.glb`.

Sem WebGL2 o visor some e o render do motor assume, com um aviso no
cabeçalho — melhor que uma tela preta sem explicação.

## Sem `wasm-bindgen`, de propósito

`wasm-bindgen` exigiria `cargo install wasm-bindgen-cli`, e um projeto cuja
promessa é "sem instalar 1000 coisas" não devia começar pedindo a instalação
de uma ferramenta **para gerar cola**. A ABI do módulo é crua — ponteiro e
tamanho — e a cola são as 98 linhas legíveis de `gbxmesh.js`.

O preço: strings e vetores atravessam como par ponteiro/tamanho, e cabe ao JS
liberar o que recebeu. `gbxmesh.js` encapsula isso; é a mesma disciplina do
`gbx-ffi`, pelas mesmas razões.

## Uma thread, e isso não custa nada aqui

A build para o navegador é **serial** por padrão. Thread no navegador exige
`SharedArrayBuffer`, que exige cabeçalhos COOP/COEP no servidor — e exigir
configuração de servidor contradiz "abrir sem instalar nada".

O que normalmente seria um sacrifício, aqui não é: medido na máquina de
desenvolvimento, com 16 núcleos, a build serial **empata** com a paralela, e
num render de 2400 px é 4% mais rápida. O trecho que o motor paraleliza é por
vértice; o laço que domina um render grande é por pixel, em série. Está em
`docs/external-validation.md`.

## Medido no navegador — 11 de dezembro de 2026

O módulo tem **1,08 MB**, ou **413 KB comprimido**, que é o que viaja. Para
comparar, o executável da linha de comando tem 3,32 MB.

Construir e renderizar, numa aba, com uma thread, render de 560 px:

| caso | triângulos | construir | renderizar |
| --- | ---: | ---: | ---: |
| árvore do exemplo | 124 | 1 ms | 184 ms |
| corpo paramétrico | 1 168 | 4 ms | 158 ms |
| terreno 40 m, célula 0,5 | 12 800 | 8 ms | 280 ms |
| esfera subdividida 5× | 20 480 | 10 ms | 746 ms |
| corpo por SDF | 56 292 | 501 ms | 2 013 ms |

Exportar GLB do terreno: 314 KB em 16 ms.

Construir é rápido; **renderizar é o que custa**, e isso bate com a medição da
parte 1 da fase: o laço que domina um render é por pixel e está em série, com
ou sem thread. Para um playground, meio segundo num modelo de vinte mil
triângulos é confortável; dois segundos num de cinquenta e seis mil já pede
paciência.

### O primeiro erro, que só aparece no navegador

O módulo carregava, dizia a versão, e trapava com `unreachable` na primeira
construção — sem pista nenhuma, porque no wasm um pânico vira exatamente isso.

A causa: `Instant::now()` **entra em pânico** em `wasm32-unknown-unknown`. A
plataforma não tem relógio e o alvo não finge que tem. O grafo cronometrava a
avaliação para o relatório.

O conserto está em `gbx-graph`: um cronômetro com `cfg`, que no navegador
devolve zero. O relatório diz zero, e o campo documenta que é por falta de
relógio e não por velocidade — número inventado seria pior que número
ausente.
