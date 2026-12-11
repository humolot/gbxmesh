# gbxmesh

**Motor de geometria como código.** Modelos 3D descritos em código, medidos por
números, exportados em formato que uma engine carrega. Sem GPU obrigatória, sem
navegador, sem Python, sem Blender.

> Estado: **fases 0 a 7 de 10** — fundação de malha e exportação, grafo de
> operações com cache, linguagem `.gbx`, malhadores rápidos (campo de distância
> em banda estreita e voxel), saída pronta (orçamento, LOD com desvio medido,
> colisão, manifesto), **visão** (renderizador CPU determinístico e servidor MCP
> que devolve imagem), entrada por imagem de referência, UV com baking, terreno com
> erosão e **rig com skinning**. O plano completo, com portão numérico por fase, está em [`GBXMESH.md`](GBXMESH.md).

## Instalação

Você precisa do [Rust](https://rustup.rs) 1.80 ou mais novo; nada além disso.
Sem GPU, sem navegador, sem Python, sem Blender.

```sh
git clone https://github.com/humolot/gbxmesh.git
cd gbxmesh
cargo install --locked --path crates/gbxmesh-cli
```

Isso põe um comando `gbxmesh` no PATH, e **o resto deste README conta com
ele**. Leva cerca de um minuto compilando; o motor tem poucas dependências de
propósito.

Para experimentar sem instalar nada, rode a partir do clone e leia `gbxmesh`
como `cargo run --release -p gbxmesh-cli --` em todos os exemplos abaixo:

```sh
cargo run --release -p gbxmesh-cli -- --help
```

Para remover: `cargo uninstall gbxmesh-cli`.

Dois extras, cada um só para a sua superfície:

```sh
rustup target add wasm32-unknown-unknown    # para o playground no navegador
cargo build --release -p gbx-py             # para o módulo Python
```

**O que ainda não existe:** o gbxmesh não está no crates.io e não há binário
pronto na página de releases. Compilar da fonte é o único caminho hoje, então
todo mundo precisa da toolchain do Rust.

## O que já funciona

```sh
gbxmesh build models/mascote.gbx --out out --formats glb,obj
gbxmesh inspect models/torre.gbx
gbxmesh graph models/robot.gbx -o out/robot.gbxg
gbxmesh sheet models/criatura.gbx -o out/criatura.png
gbxmesh render models/criatura.gbx -o out/frente.png --view front
gbxmesh mcp --workspace . --allow-write
gbxmesh verify models/criatura.gbx
gbxmesh cache stats --dir models/.gbxcache
gbxmesh prim capsule --radius 0.2 --height 0.6 -o out/membro.glb
```

O modelo é um arquivo [`.gbx`](docs/gbx-language.pt-BR.md): declarativo, uma instrução
por linha, com contrato numérico (`meta expect`) que o relatório confere e que
faz o processo sair com código 1 quando falha.

`build` e `inspect` imprimem JSON: triângulos, vértices, partes, tamanho em
metros, área, volume, topologia (componentes, arestas abertas, não-manifold,
invertidas, Euler), contrato `expect` medido, custo do grafo e bytes por
triângulo de cada artefato.

## Medições

Nesta máquina, binário `--release`. `aval` é o tempo de avaliação do grafo;
`recalc` é quantos nós foram realmente calculados, o resto veio do cache.

| Modelo | Tris | Partes | Nós | GLB | B/tri | aval frio | aval quente |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `cube` | 12 | 1 | 4 | 2,1 KB | 175,0 | 1,47 ms | 1,30 ms |
| `boneco` (voxel) | 504 | 1 | 3 | 39 KB | 80,4 | 8,65 ms | **1,32 ms** |
| `robot` | 2.360 | 7 | 34 | 73 KB | 32,4 | 11,12 ms | **2,57 ms** |
| `torre` | 2.448 | 11 | 46 | 83 KB | 35,5 | 10,27 ms | **2,85 ms** |
| `mascote` | 6.220 | 13 | 44 | 177 KB | 29,8 | 12,22 ms | **3,34 ms** |
| `criatura` (campo) | 35.984 | 1 | 5 | 688 KB | 20,1 | 205,80 ms | **4,17 ms** |
| `denso` | 170.568 | 6 | 17 | 3,97 MB | 24,4 | 111,05 ms | **16,81 ms** |

Binário: **1,4 MB**. Dependências diretas: 11 crates.

**Portão da fase 0** — no máximo 4 MB para cerca de 100 mil triângulos: uma grade
de 230² dá 105.800 triângulos em **2,44 MB**. A linha de base que isto substitui
(malha sem índice, posição+normal+cor em `f32`, 108 B/tri) daria 10,9 MB: são
**4,47× menos bytes**, por indexação, soldagem, índice de 16 bits e cor em quatro
bytes normalizados.

**Portão da fase 1** — rebuild depois de trocar uma peça em no máximo 100 ms:
editar a coluna do `denso` e reconstruir custa **26,9 ms** de avaliação, com 3 de
17 nós vindos do disco. O `denso` também mostra a deduplicação por conteúdo: suas
quatro esferas idênticas são **um** nó, e as três inserções repetidas aparecem no
relatório como `deduped_inserts: 3`. Onde o cache mais rende é no campo de
distância: a `criatura` cai de 205,80 ms para **4,17 ms**, 49× mais rápido.

**Portão da fase 2** — figura orgânica em no máximo 0,5 s, até 200 mil
triângulos, e IoU de silhueta de pelo menos 0,98 contra o malhador de referência.
`gbxmesh verify models/criatura.gbx`, com 31 instruções de campo a 1,2 cm:

| | triângulos | tempo | amostras de campo |
| --- | ---: | ---: | ---: |
| rápido | 35.984 | **155,2 ms** | 296.517 |
| referência (grade densa) | 35.984 | 1.180,0 ms | 3.536.808 |

**7,6× mais rápido**, com **93,8% dos blocos podados** e **10,5× menos
amostras**. A 0,8 cm a vantagem cresce: 379 ms contra 3.559 ms, **9,4×**, com
95,3% podados e 80.920 triângulos.

O IoU é **1,0**, e vale dizer por quê: os dois malhadores produzem exatamente os
mesmos 35.984 triângulos. O rápido não é uma aproximação do lento — é o mesmo
resultado com as regiões provadamente vazias nunca amostradas. O arnês de IoU
existe para as fases em que isso **deixa** de valer (decimação, resolução
adaptativa, ajuste por referência).

**Portão da fase 3** — orçamento por parte respeitado com desvio reportado, e
artefatos de um personagem em no máximo 12 MB. A `criatura` com
`model budget 24000`, `lod 8000 3000 1000` e `collision auto`:

| saída | triângulos | arquivo | desvio máximo | relativo |
| --- | ---: | ---: | ---: | ---: |
| `model` | 24.000 | 552 KB | — | — |
| `lod1` | 8.000 | 185 KB | **1,29 mm** | 0,075% |
| `lod2` | 3.000 | 71 KB | **2,24 mm** | 0,130% |
| `lod3` | 1.000 | 27 KB | **5,50 mm** | 0,319% |
| `collision` | 866 | 94 KB | casco, inflação 2,59 | — |

**Total: 0,93 MB** contra o teto de 12 MB. No `robot`, de sete partes, o
orçamento de 900 triângulos é dividido pela contagem de cada parte e respeitado
parte por parte, com o piso de 12 triângulos (uma caixa fechada) aplicado às
peças pequenas e registrado no relatório.

O desvio é uma **cota inferior da distância de Hausdorff**, por amostragem de
área nos dois sentidos — amostrar mais pontos só pode aumentar o valor. Chamá-lo
de "Hausdorff" sem qualificar seria impreciso.

**Portão da fase 4** — um agente conclui o loop do método **só por MCP**, vendo
os renders, com a folha em no máximo 1.500 tokens e sem nenhuma dependência de
navegador. O teste `an_agent_completes_the_method_loop_over_mcp_alone` percorre
os seis passos — descobrir a API, construir, **olhar**, medir, criticar, corrigir
— e exige que `sheet` e `diff` voltem com conteúdo de imagem de verdade.

| folha de contato | pixels | tokens |
| --- | ---: | ---: |
| painel de 256 px | 1030 × 256 | **352** |
| painel de 320 px (padrão) | 1286 × 320 | **549** |
| painel de 512 px | 2054 × 512 | **1403** |

Quatro chamadas de `render` a 840 px custariam cerca de 3.800 tokens pelo mesmo
conteúdo, e sem a escala compartilhada que torna os painéis comparáveis.

**Portão da fase 5** — IoU de silhueta por vista, erro de registro reportado, e
procedência obrigatória no registro de auditoria. Quatro referências sintéticas
da `criatura`, com a altura real declarada em 1,7205 m:

| | valor |
| --- | --- |
| largura derivada | 0,9217 m (medida: 0,921) |
| profundidade derivada | 0,2827 m (medida: 0,285) |
| erro de registro | 0,0 |
| IoU por vista, modelo contra as próprias referências | 0,969 a 0,971 |
| IoU do mesmo modelo com o tronco afinado | **0,907** na vista de frente |

Nesse último caso o relatório diz onde está o erro: *falta* 0,086 contra *sobra*
0,009, e a nota sai pronta — "na vista `front` falta mais do que sobra: o modelo
está magro ou curto demais".

**Portão da fase 6** — distorção e sobreposição de UV dentro do limite
declarado, densidade de texel reportada. A `criatura` de 24.000 triângulos, em
atlas de 1024:

| | valor |
| --- | --- |
| charts | 55 |
| estiramento | médio **1,01**, máximo **1,17** |
| sobreposição | **2 de 275.042 texels** (0,0007%, limite 0,01%) |
| densidade de texel | 373/m, dispersão **entre charts 0,059** |
| ocupação do atlas | 0,586 |
| tempo | desdobrar 1,35 s, assar 0,75 s |

Duas dispersões de densidade, e a diferença importa: **entre charts** é 0,059 —
a normalização de escala funcionou, todos os charts têm a mesma resolução média.
**Por triângulo** é 0,82, e isso não é defeito: um mapa conforme preserva ângulo
e deixa a escala variar dentro do chart. É a troca do método, não um ajuste
faltando, e o relatório separa as duas em vez de somar numa só.

A sobreposição não é zero porque **o LSCM não garante injetividade** — um chart
côncavo pode dobrar sobre si mesmo. Prometer zero absoluto seria falso; o motor
aperta os charts e tenta de novo, e o limite é declarado.

E o casco visual mede, vista a vista, quanto cada foto realmente restringiu:

```
redução marginal por vista: [0.6238, 0.3728, 0.0, 0.0]
nota: a vista 2 removeu menos de 1% do volume: ela não acrescentou restrição
nota: a vista 3 removeu menos de 1% do volume: ela não acrescentou restrição
```

Frente tirou 62% do volume, lado tirou 37%, **costas e direita tiraram zero** —
porque têm a mesma silhueta das opostas. Quatro fotos axiais não são quatro
restrições, e o motor mede isso em vez de deixar supor.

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
| `gbx-field` | Campo de distância compilado em tape, poda por bola de Lipschitz, dual contouring com QEF, silhueta e IoU |
| `gbx-voxel` | Grade de voxels, malhagem de fronteira, greedy meshing, conversão de campo para voxel |
| `gbx-remesh` | Decimação QEM com orçamento por parte, desvio de superfície por BVH, cadeia de LOD, casco convexo e caixas de colisão |
| `gbx-render` | Renderizador CPU determinístico: z-buffer, oclusão de ambiente e sombra por traçado de raio, contorno de tinta, régua e cotas desenhadas, folha de contato, turntable, diff e sobreposição |
### Galeria

Três assets feitos com o motor, em `models/`, cada um exercitando um caminho
diferente — e cada um descobriu um defeito de verdade, listado em `AGENTS.md`.

| Modelo | O que exercita | Triângulos | glTF |
| --- | --- | --- | --- |
| `faisca.gbx` — criatura elétrica | corpo fundido por campo, cauda em degraus, cor por região | 26.000 | 0,61 MB |
| `bau.gbx` — baú de tesouro aberto | hard-surface, caixa oca, tampa em meio-cilindro, ferragem curva por casca | 48.000 | 1,37 MB |
| `corujo.gbx` — coruja feiticeira | campo macio com chapéu de primitivas duras, perfil por `lathe` | 24.000 | 0,59 MB |
| `ilha.gbx` — ilha do templo | **mundo**: terreno com relevo e erosão, 300 peças de vegetação espalhadas, construções pousadas por raio | 70.000 | 2,29 MB |
| `montanha.gbx` — serra erodida | erosão hidráulica por gotícula: canal de drenagem, divisor e sedimento no pé | 68.000 | — |

```sh
gbxmesh build models/bau.gbx --out out/galeria --formats glb,obj
gbxmesh sheet models/corujo.gbx -o out/corujo.png --size 520
gbxmesh render models/faisca.gbx -o out/zoom.png --view 28,-12 --zoom 2.6
```

A **ilha** é o teste que achou mais defeito: ela precisou de duas operações que
o motor não tinha. `.gbx` não tem laço, e um mundo tem trezentas árvores — daí
`scatter`, que pousa cada cópia na superfície por raio. E a primeira ilha era
um disco perfeitamente plano, o que não era estilo e sim falta de ferramenta —
daí `terrain`, que monta o campo de altura por camadas.

As duas juntas trazem uma consequência: com relevo, a cota de cada ponto sai do
ruído e muda quando a semente muda. Escrever a altura de um templo à mão é um
número que para de valer na primeira mexida, então toda construção é pousada
com `place`, pelo mesmo raio do espalhamento.

A Faísca é **original**, inspirada no gênero de monstrinho de bolso: corpo em
pera, orelha de ponta escura, bochecha elétrica, cauda em raio. O personagem da
Nintendo tem dono; o vocabulário visual, não.

| `gbx-terrain` | Campo de altura por camadas: ruído, domo, queda, platô, degrau e **erosão hidráulica**; máscaras com borda macia; cor por altura e por inclinação |
| `gbx-rig` | Esqueleto humanoide em três convenções de nome (Unity, Rigify, Mixamo), pesos por distância ao osso, pose na CPU com métrica de qualidade, e exportação de skin e animação em glTF |
| `gbx-uv` | Desdobramento: segmentação em charts, parametrização conforme por mínimos quadrados esparsos, empacotamento, distorção, sobreposição e densidade de texel |
| `gbx-bake` | Baking no atlas: albedo, oclusão de ambiente por raio, curvatura, mapa de normal e projeção de referência, com alargamento de borda |
| `gbx-ref` | Entrada por imagem: máscara com confiança reportada, registro por altura declarada, paleta, casco visual e crítica por IoU, com SHA-256 de procedência |
| `gbx-mcp` | Servidor MCP por stdio, com as ferramentas que devolvem imagem |
| `gbx-lang` | A linguagem `.gbx` |
| `gbx-io` | glTF/GLB indexado, OBJ, STL, PLY |
| `gbxmesh-cli` | A linha de comando |

## Verificação

```sh
cargo test --workspace     # 404 testes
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

O renderizador é **determinístico até o byte**: dois renders da mesma entrada
produzem o mesmo PNG. Sem isso, comparar duas revisões mediria o ruído do
renderizador junto com a mudança do modelo.

Três defeitos apareceram **olhando a imagem**, e nenhum teste que
eu escreveria antes os teria pego: a régua partia da borda da imagem em vez dos
pés do modelo, então a marca de 1,00 não ficava a um metro do chão; e uma régua
de altura era desenhada mesmo em vista inclinada, onde o eixo vertical da tela
não é a altura; e a sobreposição da crítica tingia a referência com o candidato,
o que transformava uma coincidência quase perfeita numa mancha azul uniforme —
impossível distinguir "bateu" de "a referência não carregou". Agora há teste para
os três.

A distância ponto-triângulo tem teste por **região de Voronoi** — sete regiões,
cada uma conferida contra busca por força bruta. Foi assim que um sinal trocado
no ramo da aresta apareceu: o valor era plausível e errado.

Toda forma de campo tem teste numérico de **1-Lipschitz**, porque é dessa
propriedade que a poda depende: se `|f(m)| > R` num bloco de raio `R`, nenhum
ponto do bloco está na superfície. Uma forma que viole isso abre buraco na malha,
e o buraco aparece longe da causa. É por isso que o elipsoide aqui é uma esfera
com escala não uniforme corrigida pelo menor fator, e não a aproximação analítica
conhecida — que excede 1-Lipschitz em formas alongadas.

## Licença

MIT — veja [`LICENSE`](LICENSE).
