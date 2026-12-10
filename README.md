# gbxmesh

**Motor de geometria como código.** Modelos 3D descritos em código, medidos por
números, exportados em formato que uma engine carrega. Sem GPU obrigatória, sem
navegador, sem Python, sem Blender.

> Estado: **fase 0 de 10** — fundação de malha, exportação e CLI. O plano
> completo, com portão numérico por fase, está em `GBXMESH.md`.

## O que já funciona

```sh
cargo run --release -p gbxmesh-cli -- list
cargo run --release -p gbxmesh-cli -- build mascote --out out --formats glb,obj,stl,ply
cargo run --release -p gbxmesh-cli -- inspect robot
cargo run --release -p gbxmesh-cli -- prim capsule --radius 0.2 --height 0.6 -o out/membro.glb
```

`build` e `inspect` imprimem um relatório JSON: triângulos, vértices, partes,
tamanho em metros, área, volume, topologia (componentes, arestas abertas,
não-manifold, invertidas, Euler), endereço de conteúdo e bytes por triângulo de
cada artefato.

## Medições desta fase

Nesta máquina, binário `--release`:

| Modelo | Triângulos | GLB | B/triângulo |
| --- | ---: | ---: | ---: |
| `cube` | 12 | 2,1 KB | 175,0 |
| `robot` | 2.360 | 74,7 KB | 32,4 |
| `torre` | 2.448 | 85,0 KB | 35,6 |
| `mascote` | 6.220 | 181,2 KB | 29,8 |
| `terreno` | 19.874 | 493,1 KB | 25,4 |
| grade 230² (portão) | 105.800 | **2,44 MB** | 24,2 |

Binário: **1,0 MB**. Dependências: 10 crates diretos.

O portão da fase 0 pedia no máximo 4 MB para um modelo de cerca de 100 mil
triângulos. A linha de base que isto substitui — malha sem índice com posição,
normal e cor em `f32`, 108 bytes por triângulo — daria 10,9 MB para o mesmo
modelo. São **4,47× menos bytes**, por indexação, soldagem, índice de 16 bits e
cor em quatro bytes normalizados.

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
| `gbx-core` | Vetor, transformação afim, caixa envolvente, RNG PCG64, ruído, cor, hash de conteúdo |
| `gbx-mesh` | Malha indexada com atributos por vértice, cópia sob escrita, partes nomeadas, adjacência sob demanda, soldagem, primitivas |
| `gbx-io` | glTF/GLB indexado, OBJ, STL, PLY |
| `gbxmesh-cli` | A linha de comando e os modelos embutidos |

## Verificação

```sh
cargo test --workspace     # 74 testes
cargo clippy --workspace --all-targets
```

Os testes de primitiva verificam, para cada forma: topologia fechada, nenhuma
aresta não-manifold, orientação coerente, componente único e **volume assinado
positivo**. Uma primitiva com sentido de triângulo trocado não passa, e foi assim
que o bug do polo da cápsula apareceu — `cos(π/2)` em `f64` vale 6,1e-17, e um
anel de raio "quase zero" gerava 32 faixas degeneradas.

## Licença

MIT.
