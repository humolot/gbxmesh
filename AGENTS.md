# gbxmesh — ponto de entrada para agentes

Motor de geometria como código, em Rust. Leia `GBXMESH.md` para o plano completo
e os portões por fase; leia este arquivo antes de escrever código.

## Estado real

Fase 0 de 10: `gbx-core`, `gbx-mesh`, `gbx-io` e `gbxmesh-cli`. **Não existe
ainda**: linguagem de modelo (`.gbx`/`.gbxs`/`.gbxg`), grafo com cache, campo de
distância, renderizador, MCP, UV, rig, entrada por imagem. Não escreva código
como se existissem, e não documente capacidade que o checkout não tem.

## Primeiros comandos

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo run --release -p gbxmesh-cli -- list
cargo run --release -p gbxmesh-cli -- build mascote --out out --formats glb
```

## Regras de código

- **Convenções de espaço**: metro, Y para cima, frente em +Z, `.L` em +X.
  Primitiva nasce centrada; apoiar é `.on_ground()`.
- **`f64` na autoria, `f32` no armazenamento.** Não guarde `f64` na malha e não
  calcule geometria em `f32`.
- **Nada de aleatoriedade implícita.** Semente sempre explícita, fluxo sempre
  nomeado (`Rng::stream`).
- **Cópia sob escrita.** Não adicione método de `Mesh` que clone os dados sem
  necessidade; use o padrão `fn x(mut self, ...) -> Mesh` com `self.edit()`.
- **Cor por vértice**, nunca por face. Mancha, listra e marcação são
  `painted_where`, não volume separado atravessando o corpo.
- **Todo atributo novo na malha** entra no `hash()` e nas funções que copiam
  fluxo (`subset_tris`, `join`, `weld`, normais). Esquecer uma delas produz
  bug silencioso.
- **Teste de forma nova** verifica topologia *e* volume assinado, como os
  existentes em `crates/gbx-mesh/src/lib.rs`. Volume negativo é normal apontando
  para dentro.
- **Compare float com tolerância declarada**, nunca por igualdade. Em `Hasher`,
  `-0.0` é `0.0` e todo `NaN` é o mesmo padrão.
- **Nenhum `unwrap` em caminho de erro de usuário**: `anyhow::Context` no CLI,
  `thiserror` nas bibliotecas. `assert!` só para invariante de programação, com
  mensagem que diz o que foi violado.
- **Malha vazia é entrada válida** em toda função pública. Sem pânico, sem caixa
  envolvente inventada na origem: `Option`.

## Procedência

O GeoMeshy (MIT © Lucas Luchetta) foi **estudado**, não copiado: método,
convenções e limites medidos. Nenhum arquivo, função ou trecho de documentação
vem de lá. Não introduza identificador `geomeshy`, `meshcraft` ou `.geo`, e não
leia esses formatos.

Imagem de referência tem dono: quando a entrada por imagem entrar (fase 5),
hash e origem vão no relatório de auditoria, sem exceção.

## Honestidade de relatório

Relate o que foi executado, o que falhou e o que não foi coberto. "Os testes
existem" não é "os testes passaram". Portão de fase é número verificável, não
impressão.
