# gbxmesh

**Motor de geometria como código.** Modelos 3D descritos em código, medidos por
números, exportados em formato que uma engine carrega. Sem GPU obrigatória, sem
navegador, sem Python, sem Blender.

> Estado: **fases 0 e 1 de 10** — fundação de malha e exportação, mais o grafo
> de operações com cache e a linguagem `.gbx`. O plano completo, com portão
> numérico por fase, está em [`GBXMESH.md`](GBXMESH.md).

## O que já funciona

```sh
cargo run --release -p gbxmesh-cli -- build models/mascote.gbx --out out --formats glb,obj
cargo run --release -p gbxmesh-cli -- inspect models/torre.gbx
cargo run --release -p gbxmesh-cli -- graph models/robot.gbx -o out/robot.gbxg
cargo run --release -p gbxmesh-cli -- cache stats --dir models/.gbxcache
cargo run --release -p gbxmesh-cli -- prim capsule --radius 0.2 --height 0.6 -o out/membro.glb
```

O modelo é um arquivo [`.gbx`](docs/gbx-language.md): declarativo, uma instrução
por linha, com contrato numérico (`meta expect`) que o relatório confere e que
faz o processo sair com código 1 quando falha.

`build` e `inspect` imprimem JSON: triângulos, vértices, partes, tamanho em
metros, área, volume, topologia (componentes, arestas abertas, não-manifold,
invertidas, Euler), contrato `expect` medido, custo do grafo e bytes por
triângulo de cada artefato.

## Medições

Nesta máquina, binário `--release`. `aval` é o tempo de avaliação do grafo;
`recalc` é quantos nós foram realmente calculados, o resto veio do cache.

| Modelo | Tris | Partes | Nós | GLB | B/tri | aval frio | aval quente | recalc quente |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `cube` | 12 | 1 | 4 | 2,1 KB | 175,0 | 1,31 ms | 1,61 ms | 4/4 |
| `robot` | 2.360 | 7 | 34 | 73 KB | 32,4 | 9,40 ms | **3,12 ms** | 29/34 |
| `torre` | 2.448 | 11 | 46 | 83 KB | 35,5 | 10,82 ms | **2,94 ms** | 40/46 |
| `mascote` | 6.220 | 13 | 44 | 177 KB | 29,8 | 15,42 ms | **3,20 ms** | 34/44 |
| `denso` | 170.568 | 6 | 17 | 3,97 MB | 24,4 | 114,58 ms | **16,24 ms** | 13/17 |

Binário: **1,3 MB**. Dependências diretas: 10 crates.

**Portão da fase 0** — no máximo 4 MB para cerca de 100 mil triângulos: uma grade
de 230² dá 105.800 triângulos em **2,44 MB**. A linha de base que isto substitui
(malha sem índice, posição+normal+cor em `f32`, 108 B/tri) daria 10,9 MB: são
**4,47× menos bytes**, por indexação, soldagem, índice de 16 bits e cor em quatro
bytes normalizados.

**Portão da fase 1** — rebuild depois de trocar uma peça em no máximo 100 ms:
editar a coluna do `denso` e reconstruir custa **26,9 ms** de avaliação, com 3 de
17 nós vindos do disco. Build quente sem edição: **16,2 ms**, 7,1× mais rápido
que o frio. O `denso` também mostra a deduplicação por conteúdo: suas quatro
esferas idênticas são **um** nó, e as três inserções repetidas aparecem no
relatório como `deduped_inserts: 3`.

## Convenções

- **Metro**, **Y para cima**, **frente em +Z**.
- Personagem encara +Z, então a esquerda dele é **+X**: peça e osso `.L` em +X.
- **Toda primitiva nasce centrada na origem.** Apoiar é explícito:
  `.on_ground()`, `.standing()`, `.centered()`. Não existe primitiva que nasce
  apoiada e outra que nasce centrada — essa inconsistência é um erro silencioso
  por uso.
- Autoria em `f64`, armazenamento em `f32`. Precisão onde se calcula, memória
  onde se guarda.
- Aleatoriedade sempre com semente explícita, e por **fluxo nomeado**:
  `Rng::stream(semente, "braco.L")` devolve sempre a mesma sequência, qualquer
  que seja a ordem das chamadas. Inserir uma peça nova no meio do modelo não
  desloca o resto.

## Estrutura

| Crate | Responsabilidade |
| --- | --- |
| `gbx-core` | Vetor, transformação afim, caixa envolvente, RNG PCG64 com fluxo nomeado, ruído, cor, hash de conteúdo |
| `gbx-mesh` | Malha indexada com atributos por vértice, cópia sob escrita, partes nomeadas, adjacência sob demanda, soldagem, primitivas |
| `gbx-graph` | Grafo de operações hash-consed, regiões como dado, avaliação paralela por nível, cache de memória e disco |
| `gbx-lang` | A linguagem `.gbx` |
| `gbx-io` | glTF/GLB indexado, OBJ, STL, PLY |
| `gbxmesh-cli` | A linha de comando |

## Verificação

```sh
cargo test --workspace     # 132 testes
cargo clippy --workspace --all-targets
```

Os testes de primitiva verificam, para cada forma: topologia fechada, nenhuma
aresta não-manifold, orientação coerente, componente único e **volume assinado
positivo**. Uma primitiva com sentido de triângulo trocado não passa, e foi assim
que o bug do polo da cápsula apareceu — `cos(π/2)` em `f64` vale 6,1e-17, e um
anel de raio "quase zero" gerava 32 faixas degeneradas.

O cache de disco tem teste de regressão próprio por um motivo: a chave de um nó
é o hash da sua operação com as entradas, e **não** o hash da malha resultante.
Validar um pelo outro fazia o cache gravar certo e recusar tudo na leitura — zero
acertos, sempre, sem nenhum sintoma além de lentidão.

## Licença

MIT.
