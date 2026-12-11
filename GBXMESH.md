# gbxmesh — análise do GeoMeshy e arquitetura do motor próprio

**Produto e CLI: `gbxmesh`.** O GeoMeshy entra neste documento como **objeto de
estudo** — técnicas, convenções, método e limites medidos — não como base de
código. Nenhum identificador `geomeshy` no produto. Regras em §2.0.

Base da análise: checkout `main` do GeoMeshy em `6c61080`, Windows 11,
16 núcleos, binário `--release` compilado desse checkout. Números marcados como
**medido** foram obtidos aqui; os do motor novo são **estimativas** de projeto,
cada uma com portão de verificação no roteiro (§2.5).

---

# Parte 1 — O que o GeoMeshy é hoje

## 1.1 Tamanho e forma

| Fato | Valor (medido) |
| --- | --- |
| Rust | 11.745 linhas, 11 crates, 33 arquivos |
| Dependências (árvore inteira) | 83 crates — `rhai`, `serde`, `serde_json`, `png`, `sha2`, `font8x8` |
| `unsafe` | 1 ocorrência |
| Testes | 93 `#[test]` |
| Python experimental | 4.193 linhas (`experiments/anatomy-library`) |
| Exemplos | 28 arquivos `.geo`/`.rhai` |
| Licença | MIT © Lucas Luchetta (reuso exige manter o aviso) |

Estrutura: `core` (math/RNG/noise, zero deps) → `mesh` (malha + primitivas +
modificadores + topologia) → `sdf` (campos de distância) → `procedural`
(cenário/arquitetura) → `lang` (Rhai + `.geo`) → `render` (CPU) →
`validation` → `export` → `workflow` → `cli` / `mcp`.

## 1.2 O que vale copiar — o ativo real não é o código

1. **O método** (`METHOD.md`): plan → build → look → measure → critique → fix.
   Câmeras fixas, escala fixa, régua na imagem, `EXPECT` como contrato numérico.
   Isso é o que faz um agente conseguir modelar sem ver. É a propriedade
   intelectual do projeto e deve ser preservada integralmente.
2. **Determinismo bit-a-bit.** PCG64 reimplementado compatível com NumPy
   (`core/src/lib.rs:214`), noise com hash fixo, mesma seed = mesma malha.
   Testes travam valores literais. Sem isso não existe "comparar iteração".
3. **Renderizador CPU como olhos do agente.** Ortográfico, contornos de tinta,
   folha de contato com 4 vistas, sem GPU e sem dependência externa. Barato,
   determinístico, comparável entre revisões.
4. **O modelo de run com portão.** Revisões imutáveis, ponteiro `accepted` que
   só muda por decisão explícita, `compare` por componente nomeado com
   fingerprint. É versionamento de geometria, e funciona.
5. **Duas linguagens.** `.geo` declarativa (164 bytes para o robô de 3 caixas,
   85% menor que o Rhai equivalente) para montagem estática; Rhai para
   geometria computada. A separação está certa.
6. **Honestidade documental.** `ROADMAP.md` e os docs separam "implementado" de
   "verificado". Raríssimo, e deve ser política no motor novo.

## 1.3 Onde ele trava — medições deste checkout

Build completo (`geomeshy build`), binário release:

| Exemplo | Tempo total | Triângulos | Artefatos gerados |
| --- | ---: | ---: | ---: |
| `robot_detail.geo` | 1,16 s | 4.728 | — |
| `iter_04_glow.rhai` (crab) | 3,12 s | 3.396 | — |
| `guardiao.rhai` | 1,01 s | 33.352 | — |
| `diorama.rhai` | 1,50 s | 73.868 | — |
| `island.rhai` | 9,72 s | 920.928 | **410 MB** |
| `paladin.rhai` | 27,68 s | 1.107.752 | **488 MB** |

Decomposição do paladino (medido, isolando por tamanho de render):

| Fase | Tempo |
| --- | ---: |
| Avaliação do modelo (Rhai + malhagem SDF) | **8,9 s** |
| Rasterização de 1 vista a 840 px | 0,4 s |
| Folha de 4 vistas + checks + GLB + OBJ + STL + HTML | **~15 s** |
| **Total** | **25–28 s** |

Artefatos de um único paladino (medido):

```
paladin.glb    114,1 MB
paladin.html   152,2 MB      (o GLB inteiro em base64 dentro do HTML)
paladin.obj    168,7 MB      (texto)
paladin.stl     52,8 MB
paladin.png      0,3 MB
                -------
                488,1 MB
```

Um personagem estilizado com 1,1 milhão de triângulos e 114 MB de GLB não entra
em engine nenhuma. Isso não é "falta de otimização": são três decisões de
arquitetura se multiplicando.

## 1.4 Os seis tetos arquiteturais

### T1. A malha é sopa de triângulos sem atributos

`Mesh { v: Vec<Vec3>, f: Vec<[u32;3]>, c: Vec<Rgb>, groups, smooth/metal/glow: BTreeSet<String> }`
(`mesh/src/lib.rs:27`). `Vec3` é **f64**. Cor é **por face**. Não existe:

- UV (zero ocorrências de `TEXCOORD` no código) → impossível texturizar
- normal armazenada (recalculada a cada uso)
- joints/weights → impossível skinning esquelético
- tangente, segunda UV, atributos customizados
- **nenhuma estrutura de adjacência** (sem half-edge, sem vizinhança)

Consequência direta: sem adjacência não há decimação, não há retopologia, não há
unwrap de UV, não há boolean de malha, não há seleção por loop. Todas as
capacidades ausentes da lista 1.5 derivam deste único fato.

### T2. Toda operação clona a malha inteira

Toda assinatura é `&self -> Mesh` com `self.clone()` dentro: `move_by`, `scale`,
`rotate`, `paint`, `named`, `glowing`, `metallic`, `shade_smooth`... Uma cadeia
`.move().scale().rotate().named()` em malha de 200k triângulos faz **quatro
cópias completas** de vértices + faces + cores + três `BTreeSet<String>`.
`Mesh::join` já foi corrigido para uma passada (o comentário no código admite o
`add` quadrático anterior), mas o padrão permanece em toda a API.

### T3. SDF é árvore de closures boxeadas, amostrada em grade densa

`Sdf { f: Rc<dyn Fn(Vec3) -> f64> }` (`sdf/src/lib.rs:16`). Cada `union`,
`smooth`, `cut` embrulha os filhos em outro `Rc<dyn Fn>`. Avaliar um ponto
percorre a árvore inteira com **uma chamada virtual por nó**.

A malhagem (`sdf/src/lib.rs:370`) amostra **a grade densa completa**:

```rust
for i in 0..nx { for j in 0..ny { for k in 0..nz {
    d[idx(i,j,k)] = f.eval(Vec3::new(ax[i], ay[j], az[k]));
}}}
```

Um humano em caixa 2,0 × 2,15 × 1,0 m a `res = 0.01` são **4,3 milhões de
amostras**, cada uma atravessando dezenas de closures — e a superfície ocupa
~2% desse volume. Mais `bounds_of` (uma pré-varredura inteira), mais `relax`
com 2 projeções × gradiente (6 `eval` por vértice), mais `gradient` por face
para orientar. É daí que vêm os 8,9 s e os 1,1 M de triângulos.

### T4. Zero paralelismo

Nenhuma ocorrência de `rayon`, `std::thread`, `spawn` ou `simd` no workspace
inteiro. Dezesseis núcleos, um usado. A malhagem SDF, a rasterização, a
decomposição em componentes e a exportação são todas embaraçosamente
paralelizáveis e todas seriais.

### T5. Exportação sem indexação nem compressão

`to_glb` (`export/src/lib.rs:172`) não emite `indices`. Escreve 3 vértices por
triângulo, cada um com POSITION + NORMAL + COLOR_0 em f32 = 36 bytes/vértice,
108 bytes/triângulo. 1,1 M triângulos = 114 MB, exatamente o medido. Sem
`KHR_mesh_quantization`, sem meshopt, sem Draco, sem soldagem no caminho flat.
O `viewer.html` incorpora o GLB em base64 (+33%), gerando 152 MB. O OBJ é texto
com cor por vértice não soldado.

### T6. Rhai é interpretador de árvore

O script do modelo roda interpretado. Em modelos com laços (ilha, diorama,
scatter de vegetação) o custo do interpretador entra no caminho crítico junto
com a geometria. `set_max_call_levels(256)` e o limite de 900 s
(`workflow/src/lib.rs:21`) são sintomas de que isso já incomodou.

## 1.5 Capacidades ausentes (inventário)

**Geometria**
- UV unwrap, atlas, packing — nada
- Texturas: só fatores PBR no GLB (`metallic`/`roughness`/`baseColor`/`emissive`); nenhum mapa
- Baking (AO, curvatura, normal de high-poly, projeção de imagem) — só no Python experimental
- Skinning esquelético com pesos — não existe; o `RIG` é hierarquia rígida com pivô e trilhas de rotação
- Boolean/CSG em malha de triângulos — não existe; `sdf::cut` só opera em campo
- Decimação, LOD automático, retopologia — não existe; `build_lods()` é autoral e manual
- Quads, subdivisão Catmull-Clark — `subdivide` é split de triângulo
- Curvas como primeira classe (sweep, loft, revolve em trilho) — só `lathe` e `tube`
- Bevel/chamfer/inset/bridge/loop-cut — não existe
- Detecção de auto-interseção — não existe (os docs admitem: "closed topology does not prove lack of self-intersections")

**Geração**
- Sem L-system, sem gramática de forma, sem WFC/kit modular, sem grafo→cidade
- Sem erosão hidráulica/térmica no terreno (só fBm + carve manual)
- Sem física (drapeado de pano, corda, settle) — capas são modeladas à mão
- Sem caminho voxel/greedy meshing
- Sem geração guiada por referência no caminho Rust (casco visual multi-vista, silhueta→proxy)

**Saída**
- Formatos: GLB, OBJ, STL. Sem USD/USDZ, sem FBX, sem PLY, sem glTF com textura/skin
- Sem pacote de engine (Unity/Godot/Unreal), sem colisão gerada (convex hull/decomposição)

**Ferramental / integração**
- MCP: 7 ferramentas, **todas de gestão de run**. Não existe `build`, `render`,
  `eval`, `inspect_mesh`, `list_api`. Pior: **o MCP não devolve imagem** — o
  agente dirige o loop de crítica visual por MCP sem conseguir ver o render.
- MCP só stdio; sem HTTP/SSE, sem resources, sem prompts
- CLI com parser de flags artesanal; sem completions, sem `--json` global, sem `watch`, sem modo servidor
- Sem cache incremental: cada build reavalia tudo do zero
- `beauty` exige Chrome/Edge instalado (dependência externa num projeto que se vende como sem dependências)
- Dois runtimes: Rust e Python, formatos e contratos diferentes ("Rust and the experimental Python runtime have different model formats and contracts")
- Distribuição: exige toolchain Rust (`cargo run`/`cargo install`). Sem binário pronto, sem instalador, sem wasm, sem winget/scoop/brew

## 1.6 O seu `API.md` já é meia especificação do gbxmesh

O `API.md` não versionado na raiz deste checkout está escrito como "GBX Mesh" e
documenta coisas que **não existem no código** (verificado: zero ocorrências em
`crates/`):

| Documentado no seu `API.md` | Existe em `main`? |
| --- | --- |
| `voxels(camadas, celula, paleta)`, `#{ greedy: true }` | **Não** |
| `sdf::voxelize(campo, celula)` | **Não** |
| `humanoide(altura)` com nomes do metarig do Rigify | **Não** |
| GLB com `skins`, `JOINTS_0`, `WEIGHTS_0` (skinning rígido) | **Não** |

Ou seja: você já especificou, em português e com critério de ofício, quatro das
capacidades que listei como ausentes em §1.5. Isso não é um problema do
documento — é um ativo. Duas consequências para o gbxmesh:

1. **O `API.md` entra como requisito, não como rascunho.** Voxel com greedy
   meshing, humanóide com esqueleto compatível com Humanoid da Unity e GLB
   skinado são itens de roteiro com portão, não "talvez depois".
2. **As regras de OFÍCIO viram checks numéricos.** Cada regra sua que hoje é
   texto que um agente pode ignorar deve se tornar validação que falha o portão:

| Regra de ofício sua | Check correspondente no gbxmesh |
| --- | --- |
| "Mancha de cor NÃO é volume" | detecção de interseção entre partes + aviso quando uma parte nova fica inteiramente dentro de outra |
| "Nada flutua, nada fica enterrado" | contato: distância mínima entre parte e base, e penetração máxima |
| "Corpo orgânico é UMA malha fundida" | contagem de componentes conexos por parte + relatório do `k` usado |
| "Regra do vão: o `k` que derrete as pernas" | medir o vão entre membros após a fusão e falhar abaixo de um limite |
| "Densidade" / orçamento | triângulos por parte contra orçamento declarado |
| "Separe volumes vizinhos por COR" (voxel) | contraste mínimo entre partes adjacentes na paleta |
| "Proporção de mascote" / cânone de cabeças | alturas de marcos como fração da altura total |

Isso é a diferença entre um guia que o agente lê e um contrato que o agente não
consegue violar. É o maior ganho de qualidade por linha de código do projeto.

---

# Parte 2 — O motor novo

## 2.0 Nome, identidade e a regra de sala limpa

### Nomenclatura

| Item | Valor |
| --- | --- |
| Produto e binário | **`gbxmesh`** |
| Biblioteca | `libgbxmesh` (C ABI com prefixo `gbx_`) |
| Crates | `gbx-core`, `gbx-mesh`, `gbx-graph`, `gbx-field`, `gbx-curve`, `gbx-voxel`, `gbx-grammar`, `gbx-physics`, `gbx-remesh`, `gbx-uv`, `gbx-bake`, `gbx-rig`, `gbx-ref`, `gbx-render`, `gbx-validate`, `gbx-io`, `gbx-mcp`, `gbx-server`, `gbxmesh-cli` |
| Extensões | `.gbx` (declarativa), `.gbxs` (script), `.gbxg` (grafo serializado) |
| Servidor MCP | `gbxmesh` |
| Variáveis de ambiente | `GBXMESH_*` |
| Pacotes | `gbxmesh` (winget/scoop/brew), `@gbxmesh/cli` (npm), `gbxmesh` (PyPI) |
| Diretórios de saída | `out/`, cache em `.gbxcache/` |

Nada de `geomeshy`, `geo`, `meshcraft` ou `rhai` na superfície do produto.
`.geo` **não** é lido: é o formato de outro projeto.

### Sala limpa — o que se pega e o que não se pega

O GeoMeshy é MIT © Lucas Luchetta. MIT permitiria copiar mantendo o aviso, mas
copiar é a pior opção disponível: você herdaria exatamente os seis tetos da
§1.4, que é o motivo de existir um motor novo.

| Pode | Não pode |
| --- | --- |
| **O método** (plan→build→look→measure→critique→fix) — processo, não expressão | Copiar arquivo `.rs`, trecho de função, ou prosa de doc |
| **Convenções**: metros, Y para cima, frente em +Z, `.L` em +X | Copiar o texto de `METHOD.md`/`SKILL.md` |
| **Conjunto de câmeras nomeadas** e a ideia de escala fixa com régua | Carregar `.geo` ou os 28 exemplos como se fossem seus |
| **A lista de checks** (tamanho, partes, arestas abertas, não-manifold, penetração) — fatos de geometria | Reaproveitar fingerprint/formato de relatório byte a byte |
| **Medições** deste documento, como linha de base externa | Apresentar o GeoMeshy como origem do gbxmesh |
| Algoritmos públicos: surface nets, dual contouring, QEM, LSCM, PCG64, fBm | — |

Técnicas e algoritmos não são propriedade de ninguém. O que é propriedade é a
escrita. Então: **lê-se para entender, escreve-se do zero.**

### Como medir sem herdar

Minha proposta anterior era importar os 28 exemplos como suíte de regressão.
Com a decisão de sala limpa, isso sai. No lugar:

- **Suíte própria**: 10–15 modelos `.gbx`/`.gbxs` escritos para o gbxmesh,
  cobrindo as mesmas famílias (prop mecânico, criatura orgânica, personagem com
  rig, terreno semeado, kit modular, voxel).
- **Linha de base externa**: rodar o CLI do GeoMeshy e o `gbxmesh` em modelos
  *equivalentes mas independentes* e comparar triângulos, tempo e bytes. É
  comparação entre produtos, como qualquer benchmark — e os números da Parte 1
  já são o ponto de partida.
- O oráculo de correção passa a ser **invariante geométrica**, não igualdade de
  saída: volume fechado, Euler, simetria, IoU de silhueta contra a referência
  do próprio modelo. Mais forte que comparar com outro motor.

## 2.1 Decisão de linguagem: Rust, e o motivo

Você perguntou se existe algo mais rápido. Para este problema, não — e o ponto
é que **a linguagem não é o gargalo**. A decomposição acima mostra onde estão os
8,9 s do paladino: árvore de closures virtuais, grade densa, um núcleo,
f64 escalar. Reescrever isso em C++ ou Zig daria talvez 1,2×. Corrigir as
quatro decisões em Rust dá 30–100×.

| Opção | Veredito |
| --- | --- |
| **Rust** | Escolha. Binário estático sem runtime, `rayon` trivializa paralelismo, `std::simd`/`wide` dão vetorização, ecossistema de geometria/glTF/wgpu maduro, wasm de primeira classe, FFI em C para Python/C#/Node |
| C++ | Mesmo desempenho, pior distribuição (runtime/ABI), pior segurança, sem ganho que justifique |
| Zig | Binário ótimo, ecossistema de geometria inexistente — você escreveria glTF, PNG, unwrap e BVH do zero |
| Mojo / Julia | Runtime pesado, fere o requisito de zero instalação |
| C# / Node | Runtime obrigatório na máquina do usuário; descartado pelo mesmo requisito |
| GPU (wgpu compute) | **Sim, mas como caminho opcional**, não como base. Malhagem SDF e baking em GPU dão 10–50× adicionais; o caminho CPU determinístico continua sendo a verdade para checks e CI |

## 2.2 "Sem instalar 1000 coisas" — o plano concreto

O requisito é de distribuição, não de linguagem. Cinco medidas:

1. **Um executável estático por plataforma.** `x86_64/aarch64` × `windows/linux/macos`.
   Linux com musl. Alvo: 8–15 MB, sem DLL, sem runtime, sem PATH mágico.
2. **Instalação em um comando.** GitHub Releases + script (`irm ... | iex`,
   `curl | sh`) + `winget`, `scoop`, `brew`, e `cargo-binstall` para quem tem Rust.
3. **Pacotes de conveniência que só baixam o binário.** `npx @motor/cli`,
   `pipx install motor` e um pacote `motor-bin` para quem vive em Node/Python.
   Nenhum deles compila nada.
4. **Build `wasm32` do núcleo.** Visualizador, playground e os checks rodam no
   navegador sem instalar absolutamente nada. Também resolve "mostrar o modelo
   para alguém" sem servidor.
5. **Eliminar as duas dependências externas de hoje:**
   - `beauty` → render PBR **in-process** com `wgpu` (Vulkan/Metal/DX12), com
     fallback no rasterizador CPU quando não há GPU. Chrome/Edge sai da equação.
   - Runtime Python → bindings `pyo3` para o **mesmo núcleo**. A biblioteca de
     anatomia deixa de ser um segundo motor com formato próprio.

## 2.3 Arquitetura

```
   imagens de referência ──────────────┐
   (1..N vistas, ângulo declarado)     │   gbx-ref: máscara, paleta,
                                       │   landmark, casco visual, ajuste
                                       ▼   de template, projeção
                         ┌──────────────────────────────────────┐
   .gbx  .gbxs  .gbxg ──►│  frontends  (parse → grafo)          │
                         └──────────────────┬───────────────────┘
                                            ▼
                         ┌──────────────────────────────────────┐
                         │  gbx-graph: DAG hash-consed          │
                         │  + cache endereçado por conteúdo     │
                         └──────────────────┬───────────────────┘
                                            ▼ avaliação paralela por níveis
   ┌──────────┬──────────┬──────────┬───────┴────┬──────────┬──────────┐
   │ gbx-mesh │ gbx-field│ gbx-curve│ gbx-voxel  │gbx-gramm.│gbx-physic│
   │ (COW,    │ (tape    │ (sweep,  │ (greedy    │ (L-sys,  │ (pano,   │
   │ half-edge│ SIMD,    │ loft,    │ meshing)   │ WFC,     │ corda,   │
   │ sob      │ banda    │ revolve) │            │ shape    │ settle)  │
   │ demanda) │ estreita)│          │            │ grammar) │          │
   └──────────┴──────────┴──────────┴────────────┴──────────┴──────────┘
                                            ▼
   ┌─────────────────────────────────────────────────────────────────┐
   │ saída: weld → gbx-remesh (QEM/LOD) → gbx-uv → gbx-bake → gbx-rig│
   └─────────────────────────────────────────────────────────────────┘
                                            ▼
   ┌────────────┬────────────┬────────────┬───────────┬──────────────┐
   │ render CPU │ render GPU │ gbx-validate│ gbx-io   │ engine packs │
   │ (verdade,  │ (wgpu fora │ (checks,   │ glTF/USD/ │ Unity/Godot/ │
   │  CI)       │  de tela)  │  critic)   │ OBJ/STL   │ Unreal       │
   └────────────┴────────────┴────────────┴───────────┴──────────────┘
                                            ▼
   ┌─────────────────────────────────────────────────────────────────┐
   │ superfícies: gbxmesh (CLI) · MCP (stdio + HTTP/SSE) · REST      │
   │ libgbxmesh (C ABI, pyo3, wasm, node) · viewer WebSocket         │
   └─────────────────────────────────────────────────────────────────┘
```

### 2.3.1 Malha com atributos reais e copy-on-write

```rust
pub struct MeshData {
    pos:      Vec<[f32; 3]>,     // f32 no armazenamento; f64 só na avaliação
    idx:      Vec<u32>,
    normal:   Option<Vec<[f32; 3]>>,
    uv:       [Option<Vec<[f32; 2]>>; 2],
    color:    Option<Vec<[u8; 4]>>,   // por VÉRTICE, não por face
    joints:   Option<Vec<[u16; 4]>>,
    weights:  Option<Vec<[u8; 4]>>,
    parts:    Vec<Part>,              // nome, faixa, slot de material, pivô, LOD, colisão
    adjacency: OnceCell<HalfEdge>,    // construída sob demanda, cacheada
    hash:     Blake3,                 // identidade de conteúdo
}
pub struct Mesh(Arc<MeshData>);       // clonar é incrementar refcount
```

O que isso desbloqueia, em ordem: soldagem/indexação (−3× no arquivo),
decimação QEM, LOD automático, unwrap, baking, skinning, boolean, bevel,
detecção de auto-interseção. Nada disso é possível sobre a malha atual.

Cor **por vértice** com interpolação resolve a técnica `paint_where` do método
atual sem o custo de 1 cor por face, e sobrevive à soldagem.

### 2.3.2 O modelo é um grafo, não uma pilha de clones

Esta é a mudança de maior alavancagem e não existe no GeoMeshy.

O script não produz malhas; produz um **DAG de operações hash-consed**. A
avaliação é separada da descrição. Consequências:

- **Cache endereçado por conteúdo.** `blake3(op, params, hashes dos inputs) → blob`.
  O método do GeoMeshy manda cada iteração importar a anterior e trocar só o que
  a crítica apontou — hoje isso **reavalia tudo**. Com cache, `iter_05` que troca
  a mão reusa o corpo SDF inteiro. Rebuild de 8,9 s vira ~0,2 s.
- **Paralelismo grátis.** Níveis topológicos independentes vão para `rayon`.
- **Deduplicação grátis.** Vinte pinheiros com a mesma seed avaliam uma vez.
- **Proveniência grátis.** Cada triângulo sabe de qual nó veio → diagnóstico por
  componente fica exato, e o `critic` pode dizer *qual operação* causou o defeito.
- **Editor de nós depois, de graça.** O grafo já é o documento.
- Determinismo preservado: a seed entra na identidade do nó.

### 2.3.3 Campo de distância: tape + banda estreita + SIMD

Quatro mudanças sobre o `sdf` atual, multiplicativas:

1. **Compilar o campo para uma tape plana** de instruções em registradores
   (nada de `Rc<dyn Fn>`). Interpretar a tape, com JIT opcional depois.
   Elimina a chamada virtual por nó. *~3–5×*
2. **Avaliar 8 pontos por instrução** com `std::simd`/`wide`. *~4–6×*
3. **Banda estreita com poda por intervalo.** Aritmética intervalar sobre a
   tape descarta blocos inteiros que não cruzam a superfície; refina só o que
   cruza. A superfície é ~2% do volume de um humano. *~20–40× em contagem de amostras*
4. **`rayon` por blocos.** *~10–14× em 16 núcleos*

Mais: **dual contouring com QEF** no lugar de surface nets (arestas vivas
preservadas, menos triângulos) e **resolução adaptativa** por octree — mão a
3 mm, tronco a 2 cm. O paladino sai de 1,1 M triângulos para ~120 k com
silhueta igual ou melhor.

Estimativa combinada para a avaliação do paladino: **8,9 s → 0,1–0,3 s**.

### 2.3.4 Pipeline de saída que produz asset usável

Hoje não existe pipeline: o resultado da avaliação vai direto para o disco.
A proposta é uma cadeia explícita, cada estágio com relatório numérico:

```
weld/index → decimate(orçamento) → LOD0..3 → unwrap → bake → rig → export
```

- **Weld + index** com tolerância em posição/normal/UV. −3× imediato no arquivo.
- **Decimação QEM** com orçamento de triângulos por parte e erro de Hausdorff
  medido e reportado. Nunca silencioso — o `AGENTS.md` atual proíbe elevar
  orçamento sem avisar, e isso continua sendo política.
- **Cadeia de LOD** automática com erro por nível.
- **Unwrap de UV**: segmentação em charts por curvatura/semente, LSCM/ABF,
  packing. Com relatório de distorção, overlap e densidade de texel.
- **Baking**: cores de vértice → mapa, campos de material do SDF → mapa, AO,
  curvatura, normal de high-poly, e **projeção de imagem de referência**
  (portar o `IMAGE_TO_SKIN` do Python para Rust, no mesmo núcleo).
- **Rigging**: esqueleto, pesos automáticos (difusão de calor / bounded biharmonic),
  skins + animações glTF. O caminho de pivô rígido do GeoMeshy continua, para props.
- **Colisão**: convex hull, decomposição convexa aproximada, caixas por parte.
- **Export**: glTF/GLB indexado com `KHR_mesh_quantization` + meshopt/Draco,
  USD/USDZ, OBJ/STL/PLY, FBX opcional (formato hostil — baixa prioridade),
  e pacotes prontos para Unity/Godot/Unreal.
- **Visualizador** carrega o GLB por `fetch`, não em base64 (152 MB → ~200 KB de HTML).

Efeito nos artefatos do paladino: **488 MB → ~12 MB**, com LODs e UVs que hoje
não existem.

### 2.3.5 Linguagens do modelo: `.gbx`, `.gbxs`, `.gbxg`

Três camadas, uma identidade, zero herança de formato alheio.

| Extensão | O que é | Quando |
| --- | --- | --- |
| **`.gbx`** | Declarativa, linha-orientada, sem runtime | Montagem estática, kit modular, camadas de voxel. O formato mais barato em tokens e o que um agente erra menos |
| **`.gbxs`** | Script: fórmulas, laços, importação, geração computada | Criatura orgânica, terreno semeado, qualquer coisa com repetição |
| **`.gbxg`** | O DAG serializado em JSON — representação canônica | Ferramentas, MCP, cache, editor de nós. `.gbx` e `.gbxs` compilam para cá |

Sobre o interpretador do `.gbxs`: usar um embutido pronto (Rhai é MIT e serve)
é decisão de **implementação**, não de produto — a superfície de API é 100% sua,
em vocabulário `gbx`, e o script compila para o `.gbxg` em vez de construir
malha direto. Isso mantém a porta aberta para trocar o interpretador depois sem
quebrar nenhum modelo. A armadilha que o GeoMeshy documenta (função local com
mesmo nome e aridade de uma importada quebra closures do módulo) desaparece de
graça: o DAG resolve por identidade de nó, não por nome.

O `.gbx` precisa cobrir, desde cedo, o que o seu `API.md` já pede: camadas de
voxel com paleta, esqueleto humanóide, curvas, padrões, slots de material e de
encaixe — mantendo-se declarativo.

### 2.3.6 Visão: como a API e o MCP tiram a captura

Esta é a parte que o GeoMeshy erra por completo e que decide se um agente
consegue trabalhar. Hoje o MCP dele tem 7 ferramentas, todas de gestão de run,
e **nenhuma devolve imagem** — o agente dirige um loop de crítica visual sem
poder olhar.

#### Não existe "captura de tela". Existe render fora de tela.

Não há janela, não há navegador, não há GUI para fotografar. O caminho é:

```
malha + câmera nomeada ──► rasterizador ──► buffer RGBA em memória
                                              │
                      ┌───────────────────────┼───────────────────────┐
                      ▼                       ▼                       ▼
            encode PNG em memória      grava arquivo p/ humano   cache por hash
                      │
                      ▼
      MCP: { "type": "image", "data": "<base64>", "mimeType": "image/png" }
```

Dois rasterizadores, mesmo contrato de saída:

- **CPU, determinístico** — ortográfico, contorno de tinta, sem GPU. É a
  **verdade** para checks, CI e comparação entre revisões. Mesma entrada, bytes
  idênticos, sempre.
- **GPU via wgpu, fora de tela** — PBR, sombra suave, tone mapping. É a
  **beleza**. Renderiza para textura, lê de volta, encoda PNG. Sem navegador,
  sem servidor, no mesmo processo. Substitui o `beauty` que hoje exige
  Chrome/Edge instalado.

Nenhum dos dois precisa de tela, de sessão gráfica ou de permissão de captura.
Em CI headless os dois funcionam (o wgpu cai para Lavapipe ou para o caminho CPU).

#### O que entra queimado na imagem

Texto desenhado na imagem não custa token extra e converte "olhar" em "medir".
Toda captura carrega:

- rótulo da vista e nome do modelo
- **régua** na unidade declarada e **escala compartilhada entre painéis** (é o
  que torna duas revisões comparáveis)
- caixa envolvente com cotas em metros
- marcadores de landmark nomeados, quando houver
- fundo fixo e contorno, para o diff entre revisões não captar ruído de
  iluminação

#### Orçamento de token, que é o limite real

Imagem custa contexto. Para clientes como o Claude o custo é da ordem de
`(largura × altura) / 750` tokens. Logo:

| Captura | Pixels | Custo aproximado |
| --- | --- | --- |
| 4 vistas em imagens separadas de 840×840 | 2,8 M | ~3.800 tokens |
| **1 tira de 4 painéis de 512×512** | 1,0 M | **~1.400 tokens** |
| Zoom de inspeção 512×512 | 0,26 M | ~350 tokens |

Regra do servidor: **uma tira, não quatro imagens**. `size` e `panels` são
parâmetros, o padrão é econômico, e existe `format: "url"` para devolver
`/render/<hash>.png` em vez de base64 quando o cliente prefere link — essencial
para lote (turntable de 16 ângulos) sem estourar o contexto.

#### As ferramentas de visão

| Ferramenta | O que devolve |
| --- | --- |
| `render` | Uma vista. Imagem + caminho + câmera usada |
| `sheet` | **Uma tira** com N vistas em escala compartilhada e régua |
| `zoom` | Recorte de uma região ou de uma parte nomeada, em resolução maior — é assim que o agente inspeciona uma mão |
| `turntable` | Grade de N ângulos numa só imagem |
| `diff` | Tríptico antes / depois / diferença + IoU de silhueta e lista de partes que mudaram |
| `overlay` | **Silhueta do candidato sobre a imagem de referência, em alfa** — a imagem mais útil do método inteiro |
| `beauty` | Render PBR via wgpu, mesmo contrato |

Todas determinísticas e cacheadas por `hash(malha, câmera, opções)`: repetir a
chamada devolve os mesmos bytes e não recalcula.

#### As demais ferramentas MCP

| Ferramenta | O que entrega |
| --- | --- |
| `list_api` | A API registrada **como dado** — o agente não inventa função que não existe |
| `build` | Constrói, devolve relatório + caminhos + orçamento gasto |
| `eval` | Expressão avulsa → malha + medidas, sem escrever arquivo |
| `inspect_mesh` | Partes, bounds, triângulos, arestas abertas, não-manifold, auto-interseções |
| `measure` | Distância/altura entre landmarks ou partes nomeadas |
| `validate` | `EXPECT`, plano de componentes, orçamento, UV, densidade de texel, regras de ofício (§1.6) |
| `export` / `bake` | Saída com formato e orçamento explícitos |
| `reference_*` | Entrada por imagem — §2.3.7 |
| run/gate | `init`, `candidate`, `decide`, `finish`, `status` |

Mais **resources** (referência da API, catálogo de peças, exemplos) e **prompts**
(o loop do método como prompt reutilizável).

Transporte: stdio **e** HTTP streamable/SSE. O processo servidor mantém o cache
quente — editar uma linha e re-renderizar passa de 9 s (processo frio, medido no
GeoMeshy) para ~50 ms.

### 2.3.7 Geração guiada por referência: 1 a 4 imagens

Sim, é possível — e vale fazer em cinco níveis, porque cada nível entrega algo
sozinho. O que **não** é possível é chamar isso de image-to-3D: nenhum desses
níveis usa rede neural, e o documento do produto precisa dizer isso.

#### O que 4 vistas ortogonais realmente dão

Antes do desenho, a limitação honesta:

- **Front e back têm a mesma silhueta** para qualquer volume convexo no eixo Z.
  O que `back` acrescenta é **cor e detalhe de superfície**, não volume.
- Para volume, o par útil é **front + left** (ou right). As outras duas são
  redundantes em silhueta e preciosas em textura.
- A interseção de silhuetas produz um **envelope superior** do volume: captura
  o contorno, não captura concavidade. A separação entre as pernas aparece; um
  nariz não aparece.
- Uma **vista 3/4 muda o jogo**: adiciona a restrição diagonal que as axiais não
  têm. Por isso a API aceita **N vistas com ângulo declarado**, não quatro fixas.

Conclusão de projeto: as 4 imagens servem **mais para textura e crítica do que
para volume**. O volume bom vem do nível 3.

#### Nível 0 — referência passiva: a crítica automática

O mais barato e o mais valioso. As imagens são registradas como vistas de
referência nas câmeras nomeadas; o agente modela por código e o motor compara:

- IoU de silhueta por vista, a cada revisão
- erro de landmark em metros
- imagem de `overlay` e de `diff` devolvidas pelo MCP

O agente deixa de adivinhar se ficou parecido. Isso por si só já justifica a
funcionalidade e é a primeira coisa a implementar.

#### Nível 1 — extrair o que a imagem dá de graça

| Extração | Como, sem ML |
| --- | --- |
| **Máscara de silhueta** | Flood fill do fundo quando uniforme; corte por croma; limiar de alfa quando o PNG já vem recortado. Com fundo sujo, o usuário fornece o recorte |
| **Registro / escala** | O usuário declara a vista e **uma medida real** (altura total, ou dois landmarks). O motor normaliza as máscaras e **reporta o erro de registro**; discordância de altura entre vistas acima do limite recusa o ajuste |
| **Paleta** | k-means nas cores da máscara → 4–8 cores nomeadas, já no formato que o método usa |
| **Landmarks** | Heurística (topo, chão, largura máxima, mínimo de largura = cintura) ou clique no visualizador |
| **Simetria** | Compara left com right espelhada e reporta a assimetria antes de qualquer ajuste |

#### Nível 2 — casco visual: o blockout

Interseção dos prismas de extrusão das máscaras alinhadas → volume voxelizado →
convertido em SDF por distância. Honestamente: é um **envelope**, serve como
**blockout** que o agente depois substitui por geometria parametrizada limpa.
Nunca como entrega final. O relatório diz quanto do volume é "não observado".

#### Nível 3 — ajuste de template: o caminho que dá modelo bom

A técnica certa não é reconstruir, é **ajustar um modelo paramétrico às
silhuetas**. Pega-se uma base do catálogo (humanóide, quadrúpede, mascote),
que já tem topologia limpa, UV e rig, e otimiza-se o vetor de morphs:

```
minimizar  Σ_vistas (1 − IoU(silhueta_render, silhueta_referência))
         + peso · Σ erro_de_landmark
sobre      θ ∈ ℝⁿ  (n ≈ 10–40 fatores de morfologia, com limites)
```

Por que isso é viável e barato:

- cada avaliação é um render de **silhueta a 256 px** — milissegundos no
  rasterizador CPU; com `rayon`, o conjunto de vistas sai em paralelo
- otimização sem derivada (CMA-ES, Nelder-Mead, descida por coordenada) com
  algumas centenas a poucos milhares de avaliações → **segundos**
- determinístico com semente fixa do otimizador
- o resultado **já vem riggado, com UV e topologia limpa** — coisa que
  reconstrução nunca entrega

É a ideia do SMPLify sem a rede neural. É também onde a biblioteca de anatomia
do GeoMeshy (16 presets, 8 fatores contínuos) aponta sem nunca chegar: ela tem
os morphs, mas não tem o otimizador que casa com uma referência.

#### Nível 4 — textura por projeção

Com a malha ajustada e as UVs existentes, projetar as N imagens:

- peso por ângulo de visada: `w = max(0, n·v)^k`, mistura normalizada por texel
- costura por dilatação + feather nas bordas de chart
- inpaint das regiões não vistas (push-pull / difusão a partir da borda)
- saída: `baseColor`, e opcionalmente máscara de metalicidade por paleta
- relatório: fração de texels observados, por vista e no total

É o que faz o resultado **parecer** a referência. O `IMAGE_TO_SKIN` do Python
experimental é o protótipo desta ideia; aqui ela nasce em Rust, no núcleo.

#### Nível 5 — ML, e só como plugin externo

Estimativa de profundidade/normal ou image-to-3D (modelos tipo TripoSR) entram
como **plugin opt-in por subprocesso ou HTTP**, nunca no binário. Motivo: ferem
os dois pilares do produto — zero instalação e determinismo. Devem ser
rotulados na saída como não determinísticos.

#### Superfície de API / MCP

| Ferramenta | Assinatura (resumo) |
| --- | --- |
| `reference_add` | `{ image, view, scale_hint }` — `image` é caminho ou base64; `view` é um nome (front, back, left, right) ou um par yaw/pitch; `scale_hint` traz a altura real em metros → id + máscara + bbox + erro de registro |
| `reference_palette` | `{ refs, n }` → paleta nomeada em `.gbx` |
| `reference_hull` | `{ refs, res }` → malha proxy + fração não observada |
| `reference_fit` | `{ refs, base, params, iters }` → vetor θ, IoU por vista, malha ajustada |
| `reference_project` | `{ mesh, refs }` → texturas + cobertura de texel |
| `reference_critic` | `{ model, refs }` → IoU por vista + imagens de overlay e diff |

Entrada por **caminho de arquivo ou base64**, as duas, porque um agente às vezes
tem a imagem em contexto e não em disco.

#### Procedência, que não é detalhe

Imagem de referência tem dono. O motor:

- grava no JSON de auditoria o **SHA-256** de cada imagem, a vista declarada e
  a origem informada
- exige um campo de origem/licença para registrar a referência
- nunca redistribui a imagem dentro do GLB ou do visualizador sem declaração
  explícita

O `AGENTS.md` do GeoMeshy já cobra procedência; aqui isso vira obrigatório no
formato.

### 2.3.8 Novas formas de geração

| Família | O que entra |
| --- | --- |
| **Gramática** | L-system (árvores, plantas, corais), shape grammar (edifícios por regra), WFC para kit modular / dungeon / tileset isométrico |
| **Grafo → geometria** | Grafo de ruas → cidade; grafo de salas → dungeon; esqueleto → membros por sweep |
| **Curvas de primeira classe** | Bezier/B-spline/Catmull-Rom, sweep com perfil, loft entre seções, revolve em trilho, perfil variável ao longo da curva |
| **Voxel** *(exigido pelo seu `API.md`)* | Grade + greedy meshing para estilo blocado e tiles iso; `voxelize` de qualquer campo; paleta por caractere |
| **Física** | Drapeado de pano (capa, bandeira, túnica), corda/corrente, settle de corpo mole, empacotamento por colisão. Hoje capas são modeladas à mão |
| **Hard-surface** | Boolean real em triângulos (BVH + classificação robusta), bevel/chamfer, inset, bridge, loop cut, greebling por campo de superfície |
| **Terreno** | Erosão hidráulica e térmica, rede de rios por acumulação de fluxo, scatter Poisson-disk por bioma, chunks multi-resolução |
| **Guiado por referência** | Silhueta de imagem → proxy extrudado/perfilado; **casco visual** por interseção de silhuetas multi-vista → volume proxy; projeção de imagem para textura. Não é image-to-3D por IA — é construtor guiado por referência, e o documento deve dizer isso |
| **Morfologia** | Catálogo de bases + morphs contínuos no núcleo Rust, com correspondência de topologia verificada antes de qualquer blend. Alimenta o ajuste por referência (§2.3.7, nível 3) |
| **Humanóide riggado** *(exigido pelo seu `API.md`)* | Esqueleto com nomes compatíveis com Humanoid da Unity, uma caixa por osso, colapso de ossos sem geometria, GLB skinado (`skins`, `JOINTS_0`, `WEIGHTS_0`) — começando por skinning rígido de peso 1 e evoluindo para pesos suaves |

### 2.3.9 Validação mais forte

Mantém o portão de revisão e acrescenta o que hoje falta:

- auto-interseção por BVH (os docs atuais admitem que topologia fechada não prova ausência)
- manifoldness e watertightness **por parte**, não só global
- overlap e distorção de UV, densidade de texel, contagem de materiais
- orçamento de triângulos por parte, com erro de decimação medido
- IoU de silhueta entre revisões em câmeras fixas + SSIM estável
- cânone de proporção (alturas de cabeça, como o `METHOD.md` descreve) como check numérico
- regressão visual como artefato de primeira classe: folha de contato de diferença por revisão
- **as regras de ofício do seu `API.md` como checks** (tabela em §1.6): mancha
  vs. volume, nada flutuando, corpo fundido em uma malha, vão entre membros,
  contraste de paleta em voxel, densidade por parte

## 2.4 Ganho estimado

| Métrica | Hoje (medido) | Motor novo (estimado) | Origem do ganho |
| --- | ---: | ---: | --- |
| Avaliação do paladino | 8,9 s | 0,1–0,3 s | tape + SIMD + banda estreita + rayon |
| Rebuild após 1 linha | 8,9 s | ~0,05 s | cache do DAG + processo quente |
| Triângulos do paladino | 1.107.752 | ~120.000 | dual contouring + resolução adaptativa + decimação |
| GLB do paladino | 114,1 MB | ~6 MB | indexação + quantização + meshopt |
| Artefatos totais | 488 MB | ~12 MB | acima + viewer por fetch |
| Build completo | 27,7 s | ~1 s | tudo acima + exportação paralela |
| Instalação para o usuário | toolchain Rust + Chrome | 1 comando, ou nada (wasm) | binário estático + wgpu + pyo3 |

Os valores do motor novo são estimativas de projeto. Cada fase do roteiro abaixo
tem um portão numérico que os confirma ou os derruba.

## 2.5 Roteiro por fases, com portão

| Fase | Entrega | Portão (numérico, verificável) |
| --- | --- | --- |
| **0. Fundação** | `gbx-core`, `gbx-mesh` (atributos + COW + half-edge sob demanda), `gbx-io` (glTF indexado/quantizado, OBJ, STL, PLY), `gbxmesh-cli`, binário estático nas 6 plataformas | Suíte própria de 10–15 modelos construindo; **GLB de um personagem de ~100 k tri ≤ 4 MB**; binário ≤ 15 MB; instalação em 1 comando |
| **1. Grafo + cache** | DAG hash-consed, cache em `.gbxcache/`, avaliação paralela, frontend `.gbx` + `.gbxs` → `.gbxg` | Rebuild após trocar **uma** parte ≤ 100 ms; saída idêntica à da fase 0 em toda a suíte |
| **2. Malhadores rápidos** | Tape SIMD, banda estreita, dual contouring QEF, resolução adaptativa, **caminho voxel + greedy meshing** | Personagem orgânico: avaliação ≤ 0,5 s **e** ≤ 200 k triângulos **e** IoU de silhueta ≥ 0,98 contra a versão de referência do próprio modelo |
| **3. Saída pronta** | Weld, decimação QEM, cadeia de LOD, colisão (hull + decomposição), pacotes Unity/Godot/Unreal | Orçamento por parte respeitado com erro de Hausdorff reportado; artefatos de um personagem ≤ 12 MB no total |
| **4. Visão e portão** | Render CPU determinístico + wgpu fora de tela, **MCP completo devolvendo imagem**, servidor stdio + HTTP/SSE, visualizador com live reload | Agente conclui um loop completo do método **só** por MCP, vendo os renders; `sheet` de 4 vistas ≤ 1.500 tokens; zero dependência de navegador |
| **5. Referência por imagem** | `reference_add/palette/hull/fit/project/critic`; níveis 0–2 de §2.3.7 | IoU de silhueta reportado por vista; erro de registro reportado; procedência (SHA-256 + origem) obrigatória no JSON |
| **6. UV e textura** | Unwrap (charts + LSCM/ABF + packing), atlas, baking (AO, curvatura, normal, projeção de referência) | Distorção e overlap de UV dentro do limite declarado; densidade de texel reportada; fração de texels observados na projeção |
| **7. Rig e deformação** | Esqueleto compatível com Humanoid da Unity, skinning rígido → pesos suaves, skins/animações glTF, morphs no núcleo | Personagem animado abrindo em Unity, Godot e Blender sem ajuste manual — **cumprido só no Blender**, ver [validação externa](docs/validacao-externa.pt-BR.md) |
| **8. Ajuste por referência** | Nível 3 de §2.3.7: otimizador sobre o vetor de morphs contra as silhuetas | Ajuste determinístico em ≤ 10 s; IoU médio ≥ 0,9 em 4 vistas num caso de teste declarado |
| **9. Geração nova** | L-system, WFC, grafo→cidade, curvas (sweep/loft/revolve), física de pano, erosão | Cada gerador com um exemplo que passa o portão de revisão |
| **10. Superfícies** | wasm, pyo3, C ABI, editor de nós **sobre a fonte**, não sobre o `.gbxg` | **Cumprido e medido**: playground em 1,08 MB rodando numa aba sem instalação, e morfologia em Python sobre o núcleo Rust. Ver [validação externa](docs/validacao-externa.pt-BR.md) |

Leitura do roteiro:

- **Fases 0–2 decidem se o projeto vale** — são elas que provam os 30–100×.
- **Fase 4 é a que destrava o agente.** Sem imagem no MCP, todo o resto é
  inútil para o loop do método. Não deve ser adiada atrás de UV ou rig.
- **Fase 5 antes da 6 e da 8 de propósito.** O nível 0 da referência (crítica
  automática por IoU) entrega valor sem unwrap, sem rig e sem otimizador — é a
  fatia mais fina que já muda o trabalho do agente.
- **Fases 6 e 8 são as genuinamente difíceis.** Unwrap robusto, pesos de
  skinning e ajuste por silhueta são meses, não semanas, e dependem de revisão
  artística, não só de teste automático.

## 2.6 Riscos e o que não prometer

- **Unwrap de UV robusto e boolean de triângulo robusto** são os dois pontos
  realmente difíceis. Existem referências (xatlas, abordagens tipo Cork/Mesh
  Arrangements), mas são meses de trabalho e casos degenerados infinitos.
  Planejar com folga, e considerar embutir implementação existente compatível
  com a licença antes de escrever do zero.
- **Pesos de skinning** passam por aprovação visual humana. Nenhum check
  numérico substitui isso.
- **FBX** é formato hostil e de licença incômoda. Priorizar glTF + USD; FBX só
  se um pipeline concreto exigir.
- **GPU é caminho opcional, não base.** A verdade para checks e CI continua no
  rasterizador CPU determinístico — é o que mantém o método funcionando.
- **f32 no armazenamento** muda bits em relação ao GeoMeshy. Os testes de
  determinismo precisam ser por tolerância declarada, não por literal, e a
  avaliação (SDF, noise, RNG) continua em f64.
- **Licença.** GeoMeshy é MIT © Lucas Luchetta. Reuso de código ou de trechos
  de doc exige manter o aviso. Ideias e arquitetura são livres; código copiado não.
- **Risco de escopo.** O inventário da fase 7 é grande o bastante para engolir o
  projeto. Fases 0–4 primeiro; nenhum gerador novo antes do portão da fase 4.

---

## Resumo

1. **O ativo do GeoMeshy é o método**, não o código: câmeras fixas, escala
   compartilhada, `EXPECT` como contrato numérico, portão de revisão,
   determinismo. Isso se estuda e se reescreve — §2.0.
2. **Os números deste checkout mostram o teto**: paladino em 27,7 s,
   1,1 M triângulos, 488 MB de artefatos, GLB de 114 MB sem índice.
3. **Quatro decisões causam tudo isso**: malha sem atributos nem adjacência,
   closures boxeadas amostradas em grade densa, zero paralelismo, exportação sem
   indexação. Nenhuma se conserta por ajuste.
4. **Rust, e o ganho é arquitetural**: grafo com cache + tape SIMD em banda
   estreita + rayon + pipeline de saída. Estimado em 30–100× em tempo e ~40×
   em disco, com portão por fase.
5. **Visão não é captura de tela, é render fora de tela** devolvido como
   `image` do MCP, em tira de 4 painéis (~1.400 tokens), com régua e cotas
   queimadas, determinístico e cacheado. É a fase que destrava o agente.
6. **Referência por imagem, sim, em cinco níveis**: crítica automática por IoU →
   extração de máscara/paleta/landmark → casco visual como blockout → **ajuste
   de template paramétrico contra as silhuetas** (o nível que dá malha limpa,
   riggada e com UV) → projeção de textura. Sem rede neural no binário.
   N vistas com ângulo declarado, não quatro fixas — e 4 vistas axiais servem
   mais à textura e à crítica do que ao volume.
7. **Nome é `gbxmesh`**, em tudo: binário, crates, extensões `.gbx`/`.gbxs`/`.gbxg`,
   servidor MCP, variáveis de ambiente. Sala limpa: lê-se o GeoMeshy para
   entender as técnicas, escreve-se do zero.
8. **O seu `API.md` já é meia especificação**: voxel com greedy meshing,
   humanóide riggado e GLB skinado não existem no código do GeoMeshy e entram
   como requisito com portão; e as suas regras de ofício viram checks que o
   agente não consegue violar.
