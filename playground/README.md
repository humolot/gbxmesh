# Playground

A página roda o motor **no navegador**, por WebAssembly. Nada sobe para
servidor nenhum: a fonte, a geometria e o PNG ficam na aba.

## Construir

```sh
rustup target add wasm32-unknown-unknown        # uma vez
cargo build --release -p gbx-wasm --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/gbxmesh.wasm playground/
```

Depois é só servir a pasta por qualquer servidor estático:

```sh
python -m http.server -d playground 8080
```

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
`docs/validacao-externa.md`.

## Estado

A página e a cola estão escritas e o crate `gbx-wasm` tem a ABI testada. **O
`.wasm` ainda não foi construído nem medido** nesta máquina: falta
`rustup target add wasm32-unknown-unknown`. Tamanho do módulo e tempo de
construção no navegador são números que ainda não existem, e não vou escrevê-los
antes de medir.
