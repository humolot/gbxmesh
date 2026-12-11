# gbxmesh — ponto de entrada para agentes

Motor de geometria como código, em Rust. Leia `GBXMESH.md` para o plano completo
e os portões por fase; leia este arquivo antes de escrever código.

## Estado real

**Fases 0 a 10, todas com portão medido.** Vinte e um crates. O que existe, em
grupos:

| área | crates | o que dá para fazer |
| --- | --- | --- |
| núcleo | `gbx-core`, `gbx-mesh`, `gbx-graph`, `gbx-par` | malha com atributos e cópia-ao-escrever, grafo endereçado por conteúdo com cache em disco, paralelismo que liga e desliga |
| geração | `gbx-field`, `gbx-voxel`, `gbx-terrain`, `gbx-curve`, `gbx-grammar`, `gbx-cloth`, `gbx-wfc`, `gbx-city`, `gbx-body` | campo de distância em tape, voxel com greedy meshing, relevo com erosão, varredura e loft, L-system, pano por Verlet, kit modular por encaixe, cidade por subdivisão, corpo humanoide paramétrico |
| saída | `gbx-remesh`, `gbx-uv`, `gbx-bake`, `gbx-io` | decimação QEM com orçamento por parte, LOD com desvio medido, colisão, desdobramento LSCM, atlas e decalque, glTF com skin, textura e morph |
| visão | `gbx-render`, `gbx-ref` | renderizador CPU determinístico com AO e sombra, entrada por imagem de referência com IoU |
| superfícies | `gbxmesh-cli`, `gbx-mcp`, `gbx-ffi`, `gbx-py`, `gbx-wasm` | linha de comando, MCP por stdio, ABI C, módulo Python, WebAssembly |

A linguagem `.gbx` tem os blocos `part`, `prop`, `group`, `field`, `voxel`,
`terrain`, `sweep`, `plant`, `cloth`, `tiles`, `city`, `body`, `texture`,
`skeleton`, `clip`, `rig`, `place`, `scatter`, `lod`, `collision` e `model`.
Leia `docs/gbx-language.md` antes de escrever um modelo: ele traz a sintaxe E
o que cada número quer dizer.

**Não existe ainda**: `.gbxs` (script com fórmula, laço e importação), render
em GPU, transporte MCP por HTTP/SSE, resolução adaptativa do campo,
decomposição convexa aproximada (V-HACD), pacote nativo de engine, e leitura
do `.gbxg` de volta — ele continua de mão única, um resumo para inspeção e
não um formato de intercâmbio. Não escreva código como se existissem, e não
documente capacidade que o checkout não tem.

**O que não funciona junto**: `texture` com `morph`. O desdobramento de UV
parte vértice na costura, o delta de morph deixa de valer, e o motor os
descarta dizendo por quê. Está em `docs/validacao-externa.md`.

**O que foi conferido por ferramenta de fora**, com números, em
`docs/validacao-externa.md`: Blender 5.3 importando rig, animação, morph e
textura; um programa em C ligando contra a biblioteca; `pip install` de uma
wheel; e o motor rodando numa aba por WebAssembly. **Unity, Godot e o
glTF-Validator da Khronos não foram testados** — o portão da fase 7 pedia os
três motores e só um foi.

## Primeiros comandos

```sh
cargo test --workspace            # 520 testes
cargo clippy --workspace --all-targets
cargo run --release -p gbxmesh-cli -- build models/mascote.gbx --out out
cargo run --release -p gbxmesh-cli -- sheet models/faisca.gbx -o out/f.png
```

Como **agente**, o caminho normal não é a linha de comando: é o MCP.

```sh
gbxmesh mcp --workspace .          # leitura; acrescente --allow-write para gravar
```

Dezesseis ferramentas, e as de imagem **devolvem a imagem** junto com o JSON,
com o custo aproximado em tokens declarado. `list_api` devolve a linguagem
inteira como dado, que é por onde começar. Veja "Distribuição" no `README.md`.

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
- **Nenhuma redução acontece em silêncio.** Toda função que reduz devolve o que
  fez: orçamento pedido, resultado, recusas por motivo, desvio em metros. Baixar
  o orçamento sem avisar ou declarar atingido o que a topologia não permitiu são
  as duas piores saídas, e as mais tentadoras.
- **Campo de relatório que não foi medido é `None`, não zero.** Um número
  fabricado no manifesto é pior que a ausência dele: quem lê não tem como saber
  que não vale.
- **Decimação trabalha sobre a malha soldada por posição.** Soldar por chave
  completa deixa a costura de UV como duas bordas coincidentes, e o algoritmo as
  colapsa independentemente: a saída vem com arestas de três faces, e o defeito
  só aparece no relatório de topologia do resultado.
- **Proxy de colisão nunca pode ficar menor que o objeto.** O casco calculado de
  pontos extremos é inscrito; a margem de segurança que o corrige é geométrica e
  provada, não um fator escolhido a dedo.
- **Distância ponto-geometria tem teste por região**, conferida contra força
  bruta. Cada ramo dessas rotinas devolve valor plausível quando está errado.
- **Render é determinístico até o byte.** Nada de amostragem aleatória em tempo
  de execução: a oclusão usa direções derivadas de semente fixa. Ruído de
  renderizador contamina toda comparação entre revisões.
- **Anotação na imagem tem de ser verdadeira ou não existir.** Régua de altura
  parte da base do modelo e só aparece em vista sem inclinação; numa vista
  inclinada ela mediria outra coisa. Escala, cota e rótulo errados são piores
  que ausentes, porque parecem medição.
- **Olhe a imagem.** Os dois defeitos de anotação desta fase passariam por
  qualquer teste de unidade. Depois de mexer no renderizador, abra o PNG.
- **Ferramenta de MCP que produz imagem devolve imagem**, não caminho de
  arquivo: o agente não consegue abrir arquivo. E reporta o custo aproximado em
  token junto, porque esse é o limite real de quem consome.
- **Imagem de referência tem dono.** Nenhum caminho aceita referência sem
  `source` declarado, e o SHA-256 de cada arquivo vai para o registro de
  auditoria. SHA-256 e não BLAKE3 aqui de propósito: procedência precisa ser
  conferível contra o mundo.
- **Nada aqui é image-to-3D.** Nenhum passo usa modelo treinado, e o aviso sai
  no registro de auditoria. Não documente de outro jeito.
- **Extração de máscara reporta a própria confiança.** Máscara ruim é pior que
  máscara nenhuma: o agente passa a perseguir uma silhueta errada sem saber.
- **Semeadura de agrupamento não pode vir de regra de índice.** Pixels chegam em
  ordem de linha; espaçamento regular numa imagem de três faixas verticais põe
  as três sementes na primeira faixa. Use ponto mais distante.
- **Distorção de UV é teorema, não defeito.** Superfície curva não tem
  desdobramento isométrico. Não prometa zero: escolha onde a distorção cai,
  meça, e declare o limite.
- **LSCM não garante injetividade.** Um chart côncavo pode dobrar sobre si
  mesmo. Sobreposição de texel é medida e limitada, nunca prometida como zero.
- **Separe o que a implementação controla do que o método impõe.** A dispersão
  de densidade entre charts é consequência da normalização e tem de ser pequena;
  a dispersão dentro de um chart é inerente ao mapa conforme. Reportar as duas
  somadas esconde qual é qual.
- **Meça antes de ajustar.** Quatro rodadas mexendo em `falloff` e `ratio`
  olhando o render não acharam nada; a primeira medida — triângulos invertidos
  por pose — mostrou a causa num experimento. Um defeito que o olho vê é um
  defeito; um número diz quantos, onde, e se melhorou.
- **Métrica errada é pior que nenhuma.** A primeira versão da medida comparava
  triângulo a triângulo usando a lista de índices da malha de REPOUSO, e a
  posada tinha outra porque recalcular normais divide vértice: ela acusou 47%
  de triângulos invertidos que não existiam.
- **Tuning contra UMA amostra conclui errado.** Medindo só em `acena@0.75`,
  skinning rígido parecia melhor que suave. Em cinco poses, suave ganha em
  quatro e com um quinto da distorção de área.
- **Teste de "ponto dentro da malha" por paridade exige volumes fechados que
  não se sobrepõem.** Personagem é o contrário: corpo e cauda se
  interpenetram, olho e boca são sólidos soltos. A resposta vira ruído.
- **Um padrão escrito em dois lugares vai discordar.** O padrão em Rust dizia
  "desligado" e o da linguagem dizia "ligado"; quem mandava era a linguagem, e
  a medida não mexia.
- **Campo de peso descontínuo RASGA a malha ao posar.** Visibilidade binária
  liga e desliga de um vértice para o vizinho; a fenda aparece só na pose e
  parece defeito de geometria quando é defeito de peso. Suavize os pesos, e
  faça vértices COINCIDENTES concordarem — a malha tem duplicado em toda quina
  viva, e dois duplicados com ossos diferentes abrem ao longo de cada quina.
- **Raio que parte ao longo da NORMAL separa vértices coincidentes.** Numa
  quina viva as normais diferem, os raios vão para lados diferentes, e a
  resposta de visibilidade diverge. Parta em direção ao alvo.
- **Vértice órfão preso 100% a um osso rasga contra o vizinho** que tem peso
  repartido. Órfão precisa de peso suave tanto quanto os outros; o que ele não
  tem é a garantia de que o osso está do lado certo da carne.
- **A dose de suavização depende da densidade da malha.** Num cubo de oito
  vértices cada um tem três vizinhos, e duas passadas levam o cotovelo até o
  ombro. Teste rig em malha densa, não em caixa.
- **Peso de skin é f32 porque o glTF é f32.** A pose de repouso é identidade
  até a precisão de f32, não exata: quatro f32 que somam um em f32 somam
  1 ± 1e-7 em f64. Exigir exatidão é exigir outro formato.
- **O lexer minuscula o verbo, e às vezes o verbo é um NOME.** Dentro de um
  `clip` a primeira palavra é osso: `orelha_L` virava `orelha_l`.
- **Pesos são calculados sobre a malha FINAL**, depois do orçamento, e a solda
  é desligada: pesos são por vértice, e soldar troca a lista por baixo deles.
- **Parâmetro clássico vem com escala embutida.** O algoritmo de erosão por
  gotícula pressupõe mapa de altura em [0,1] com célula unitária. Em metros,
  com célula de 42 cm e morro de 16 m, o declive por célula passa de 2 — cem
  vezes o previsto. A capacidade explodiu, a erosão se realimentou, e o terreno
  saiu com ESTALACTITES de centenas de metros. Normalize antes, desfaça depois.
- **Contabilidade de massa tem de fechar.** A gotícula que seca ainda
  carregando sedimento o DEPOSITA; ele não evapora com a água. Sem isso o
  terreno perdia massa em silêncio e só a soma denunciava.
- **Contador sem denominador não informa.** "A trava mordeu 331 mil vezes"
  assusta até sair o "de 16,7 milhões de retiradas" — 2%, que é rede de
  segurança funcionando. Publique a fração.
- **Trava contra realimentação precisa ser reportada.** Se ela morde muito, ela
  virou a forma do terreno em vez de proteger contra o caso raro, e o número
  tem de deixar isso visível.
- **Normalizar por um divisor que varia com a posição cria o artefato que você
  queria remover.** Amortecer oitava de ruído e depois dividir pela amplitude
  amortecida devolve a oitava para cima — a aspereza SUBIU. Normalize pela
  amplitude crua e aceite a faixa mais estreita.
- **Erosão precisa de relevo.** Em seis metros ela só achata. O que ela dá —
  canal, divisor, sedimento no pé — pede montanha.
- **Raio que desce em cima da linha da grade escapa entre os dois triângulos.**
  As coordenadas baricêntricas são adimensionais, mas saem de diferenças entre
  coordenadas de dezenas de metros, e o cancelamento come os últimos dígitos.
  Com folga de 1e-9 o templo da ilha, pedido em `at 0,2`, não pousava em lugar
  nenhum — e número redondo cai em linha de grade com frequência
  desconfortável.
- **Normal e ENROLAMENTO têm de concordar.** A saia do terreno tinha a normal
  para fora e o enrolamento para dentro: o render usa a normal, então saía
  perfeito, e o descarte de face num motor de jogo apagaria a borda da ilha
  inteira. `consistently_oriented` no relatório de topologia é o teste.
- **Altura absoluta não funciona em terreno procedural.** A cota sai do ruído e
  muda com a semente. Platô com número escrito à mão vira cratera quando o
  chute erra para baixo; `flatten auto` mede a cota que encontrou.
- **Máscara é peso, região é predicado.** Recorte binário em terreno cria
  parede vertical na borda do círculo. A borda macia é o motivo de a máscara
  existir, e por isso ela é obrigatória em toda forma.
- **Vértice que nenhum triângulo usa não é geometria, é lixo com coordenada.**
  Ele não aparece, mas entra na caixa envolvente: a ilha recortada em raio 18
  media 40 de lado.
- **Busca linear por aresta de borda é custo quadrático.** Guarde o índice da
  grade, não procure o id do vértice numa lista.
- **Relatório calculado e não entregue é relatório que não existe.** O motor
  media quantas árvores plantou e qual orçamento atingiu, e `Op::eval` devolvia
  só a malha — os dois relatórios morriam ali, e a seção `budget` do manifesto
  nunca era preenchida. "Nada em silêncio" é encanamento, não intenção.
- **O QEM é cego para a COR do vértice.** Num terreno plano pintado, todo
  colapso custa zero — o plano é o mesmo — então a decimação apaga as trilhas
  de graça e abre leques de dezenas de metros. Aresta que separa duas cores não
  colapsa; região de cor uniforme colapsa à vontade.
- **Espalhar é sortear onde pode dar certo.** Sorteando na caixa do terreno
  inteiro, uma área de 27 m numa ilha de 90 aceita um dardo em dez e as
  tentativas acabam antes das árvores. A caixa da região recorta o sorteio;
  `Region::bounds` é conservadora, então o recorte de verdade continua sendo o
  teste.
- **`lathe` fecha a tampa por padrão.** A tampa da falésia da ilha cobriu o
  terreno inteiro, e o mundo saiu um disco preto com a geometria correta.
- **Em `match`, o braço geral engole o específico.** `"prop"` escrito antes de
  `"prop" if ... "from"` fazia a peça composta virar "parte sem geometria".
- **Cache por conteúdo tem de versionar o ALGORITMO, não só o pedido.** A chave
  descreve o que foi pedido; trocar o malhador muda o que o motor entrega sem
  mudar a chave. Numa caça a defeito, três experimentos seguidos deram imagens
  idênticas ao byte porque o disco respondia antes do código novo rodar, e a
  conclusão de cada um estava errada. `ALGO_VERSION` entra no caminho do blob;
  suba em toda mudança que altere geometria. **Ao investigar, limpe o cache
  primeiro** — o do modelo E o da pasta de rascunho.
- **Iluminação por vértice precisa de vértice onde a luz muda.** Um cone tem
  dois anéis: base e ponta. Com a base enterrada na aba do chapéu e a ponta sob
  a estrela, nenhum vértice fica livre e a peça sai PRETA com a geometria
  perfeita. `lathe` com seis anéis resolve. Nenhuma heurística substitui ter
  amostra onde a resposta varia.
- **Oclusão de ambiente é contato, não ambiente global.** Alcance a 25% do
  modelo faz toda junta virar buraco preto. 10% marca onde as peças se tocam.
- **Limiar de profundidade do contorno tem de ser proporcional à inclinação.**
  Fixo, ele marca superfície rasante como silhueta e risca de traços finos uma
  tampa cilíndrica — com a malha estanque e zero aresta aberta.
- **Orçamento proporcional pune a peça que já está na densidade certa.** Uma
  moeda de 40 triângulos num asset de 280 mil recebia 12 e deixava de ser
  cilindro, economizando 0,01% do custo. Parte abaixo de 0,5% do total passa
  intacta, e o relatório marca quais.
- **Decimação é local: ela NÃO evita auto-interseção.** Em parede fina
  decimada demais, a face de dentro atravessa a de fora e a superfície fica
  pontilhada de z-fighting. **O desvio não denuncia isso** — ele deu 0,4 mm,
  porque os vértices continuam no plano da parede. Desvio mede distância, não
  cruzamento. Meça o orçamento olhando a imagem, não só o número.
- **Hipótese errada custa caro: meça antes de consertar.** Supus que o defeito
  era triângulo-lasca e implementei a recusa de colapso por qualidade de forma.
  Piorou muito, e foi revertida. O que achou a causa foi bissecção — tirar uma
  peça por vez, com o cache limpo a cada passo.
- **Duas peças nunca são cortadas no mesmo plano.** Faces exatamente coplanares
  brigam pelo pixel e aparece mancha pontilhada, em algumas câmeras só. Dê 6 mm
  de diferença e o problema não existe.
- **Dobradiça fica acima e atrás do canto, não no canto.** No canto exato a
  tampa varre a própria madeira pela parede ao girar.
- **Cor de campo vem da primitiva mais próxima, e perto da fusão ela alterna.**
  Ponta de orelha sai listrada, pé sai borrado. `paint ... where <região>` é
  posição pura: borda limpa e previsível.
- **Ordem de iteração de `HashMap` não pode vazar para a geometria.** Ordene
  listas de adjacência antes de usá-las: sem isso os charts mudam entre
  execuções, mesma malha, atlas diferente.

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
