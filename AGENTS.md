# gbxmesh — ponto de entrada para agentes

Motor de geometria como código, em Rust. Leia `GBXMESH.md` para o plano completo
e os portões por fase; leia este arquivo antes de escrever código.

## Estado real

Fases 0, 1 e 2 de 10: `gbx-core`, `gbx-mesh`, `gbx-graph`, `gbx-field`,
`gbx-voxel`, `gbx-lang`, `gbx-io` e `gbxmesh-cli`. Existe a linguagem `.gbx` com
blocos `part`, `field` e `voxel`, o grafo com cache endereçado por conteúdo, o
campo de distância compilado em tape com malhagem em banda estreita, o caminho
voxel com greedy meshing, e o dump `.gbxg` (de mão única: nada lê `.gbxg` de
volta ainda).

**Não existe ainda**: `.gbxs` (script com fórmula, laço e importação),
renderizador, MCP, decimação e LOD, UV, rig, entrada por imagem, resolução
adaptativa do campo. Não escreva código como se existissem, e não documente
capacidade que o checkout não tem.

## Primeiros comandos

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo run --release -p gbxmesh-cli -- build models/mascote.gbx --out out
cargo run --release -p gbxmesh-cli -- graph models/robot.gbx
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
- **Toda `Op` nova** precisa de quatro coisas, e esquecer qualquer uma produz bug
  silencioso: aridade em `arity()`, nome em `kind()`, campos em `hash_into()` e
  avaliação em `eval()`. O nome da variante entra no hash **primeiro e sempre**,
  senão duas operações diferentes com os mesmos números colidem e o cache serve
  a malha errada.
- **Nada de closure em `Op` nem em `Region`.** Máscara e predicado são dado: é
  isso que permite hash, cache, serialização e relatório. Precisa de um teste que
  as formas não cobrem? Acrescente uma variante de `Region`.
- **A chave de um nó não é o hash da malha.** O nó é identificado pela operação
  com as entradas; duas operações diferentes podem dar a mesma malha. Confundir
  as duas já causou um bug de cache que não dava sintoma nenhum além de lentidão.
- **Parâmetro desconhecido na linguagem é erro**, nunca aviso nem padrão
  silencioso. Um `segs=` em vez de `seg=` aceito em silêncio deixa o modelo
  diferente do que o autor leu, e nada aponta para a causa.
- **Mensagem de erro de sintaxe carrega o número da linha** e diz o que é aceito,
  não só o que está errado. Num bloco `field` ou `voxel`, só um modificador de
  malha encerra o bloco: a regra ingênua ("qualquer verbo que não é meu fecha")
  transforma todo erro de digitação dentro do bloco na mensagem errada.
- **Toda forma nova de campo precisa ser 1-Lipschitz**, com teste numérico como
  os de `gbx-field/src/shape.rs`. A poda por bola depende disso; uma forma
  frouxa abre buraco na malha longe da causa. Escala não uniforme multiplica a
  distância pelo **menor** fator de escala — subestimar é seguro, superestimar
  não é.
- **Saída de malhador é canônica**: função apenas do campo e da resolução, nunca
  da decomposição em blocos nem da ordem em que o `rayon` devolve. Ordene as
  chaves antes de numerar vértices e de emitir triângulos, senão o endereço de
  conteúdo muda sem a geometria mudar e o cache do grafo deixa de servir.
- **Otimização de malhagem se compara contra `reference`**, por IoU de silhueta,
  não por teste de unidade: contagem bate, topologia fecha, volume fica perto, e
  a forma pode estar errada.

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
