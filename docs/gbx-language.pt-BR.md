# A linguagem `.gbx`

*Versão em inglês: [`gbx-language.md`](gbx-language.md). Esta é o original.*

Formato declarativo, orientado a linha, para montagem estática. Cada linha é uma
instrução completa: um erro aponta para uma linha, e editar uma linha não pode
quebrar outra. Comentário é `//`. O recuo é estético e não muda significado.

Não há fórmula, laço nem importação — isso é trabalho do `.gbxs`, na fase
seguinte. O que `.gbx` não expressa fica honestamente de fora: o modelo
`terreno` segue em Rust (`gbxmesh demo terreno`) porque precisa de ruído por
vértice.

Há três tipos de bloco, irmãos entre si: `part` (montagem de primitivas),
`field` (campo de distância) e `voxel` (grade de blocos).

## Estrutura

```gbx
meta title "Mascote"
meta note "blockout: cápsula e esferas"
meta expect height 0.70 0.80

palette pelo    #7D5A3C
palette barriga #F4EDC4

part tronco
  capsule r=0.16 h=0.14 seg=32 rings=10 color=pelo
  scale 1 1 0.85
  move 0 0.30 0
  paint barriga where ellipsoid 0,0.30,0.05 0.125,0.145,0.15 and above z 0.01

part orelha_L
  sphere r=0.052 seg=18 rings=10 color=pelo
  move 0.085 0.690 -0.01

mirror orelha_L as orelha_R

model standing
```

Uma `part` começa por **uma** primitiva e segue com modificadores. As partes
entram no modelo na ordem em que aparecem.

## Cabeçalho

| Instrução | Efeito |
| --- | --- |
| `meta title "texto"` | Título do modelo |
| `meta note "texto"` | Nota; pode repetir |
| `meta expect <dim> <min> <max>` | Contrato numérico em metros. `dim` é `width`, `height` ou `depth` (ou `x`, `y`, `z`). O relatório compara com o medido e o processo sai com código 1 se falhar |
| `palette <nome> #RRGGBB` | Nomeia uma cor. Qualquer `color=` aceita o nome ou o hexadecimal direto |

## Primitivas

Toda primitiva nasce **centrada na origem**. Apoiar é a operação `ground`.

| Instrução | Parâmetros (padrão) |
| --- | --- |
| `cube` | `w=1 h=1 d=1` |
| `plane` | `w=1 d=1` |
| `grid` | `w=1 d=1 nx=8 nz=8` |
| `sphere` | `r=0.5 seg=32 rings=16` |
| `icosphere` | `r=0.5 sub=2` |
| `cylinder` | `r=0.5 h=1 seg=32` |
| `cone` | `r=0.5 h=1 seg=32` |
| `frustum` | `r0=0.5 r1=0.3 h=1 seg=32` |
| `capsule` | `r=0.2 h=0.5 seg=24 rings=8` — altura total é `h + 2r` |
| `torus` | `major=0.5 minor=0.15 seg=32 sides=12` |
| `lathe raio,altura ...` | `seg=32 cap=true` — perfil revolvido em Y, dois pontos no mínimo |
| `tube x,y,z ...` | `r=0.05 sides=12` — dois pontos no mínimo |
| `roof` | `w=1 d=1 h=0.6 curve=2 lift=0.12 flare=0.1 tip=4 along=6 rings=5` — telhado de quatro águas com **beiral virado** |

O `lathe` de quatro lados dá a pirâmide de perfil côncavo, mas superfície de
revolução tem o mesmo perfil em toda volta — e o beiral virado é exatamente a
diferença entre a quina e o meio do lado. `lift` levanta a quina, `flare` a
avança para fora, e `tip` diz o quanto isso fica concentrado na ponta: a dois o
lado inteiro sobe e o telhado lê como pano caído.

Todas aceitam `color=`. **Parâmetro desconhecido é erro**, não aviso: um `segs=`
escrito em vez de `seg=` e ignorado em silêncio deixaria o modelo diferente do
que o autor leu.

## Modificadores

| Instrução | Efeito |
| --- | --- |
| `move x y z` | Translada |
| `scale s` ou `scale x y z` | Escala; normais usam a inversa transposta |
| `rotate <eixo> <graus>` | Rotação; `about x,y,z` gira em torno de um ponto |
| `mirror <eixo>` | Reflete (inverte o sentido das faces automaticamente) |
| `material <slot>` | Slot de material; partes com o mesmo slot compartilham o material no glTF |
| `paint <cor>` | Pinta todos os vértices |
| `paint <cor> where <região>` | Pinta só os vértices na região |
| `drop where <região>` | Remove os triângulos cujo centróide cai na região |
| `ground` / `center` / `standing` | Apoia em y=0 / centra na origem / centra em X,Z e apoia |
| `flip` / `outward` | Inverte o sentido / orienta para fora |
| `weld [tol]` | Solda vértices coincidentes |
| `flat` / `smooth [graus]` | Normais planas / suaves com limite de quina (45 por padrão) |
| `pivot x,y,z [parent <nome>]` | Ponto de articulação e pai, para hierarquia rígida |
| `displace amp= freq= ...` | Desloca vértice por ruído: pedra, casca, veio |
| `array radial n=` / `array line n=` | Repete a peça em roda ou ao longo de uma direção |

### `displace`: a variação que primitiva nenhuma tem

Uma esfera é uma esfera; uma esfera deslocada por ruído é um matacão.

```gbx
part pedra
  icosphere r=0.42 sub=1 color=rocha
  displace amp=0.1 freq=1.9 oct=3 seed=6 bias=0.25 along=radial
  flat
```

`along` escolhe a direção: `normal` (o caso geral), `radial` (para fora do
centro — melhor em casca fina e matacão) ou um eixo (`x`, `y`, `z`), para onda
no chão e veio na parede. `bias` empurra o ruído para um lado: positivo só
levanta, que é o que pedra quer, porque pedra é feita de bossa e não de
cratera.

**Vértice coincidente anda junto.** Malha de face viva guarda vários vértices
na mesma posição, cada um com sua normal; deslocar cada um pela própria normal
abriria a malha em todas as quinas. Aqui a direção é decidida por POSIÇÃO, uma
só por lugar — é o mesmo cuidado que a pesagem do esqueleto precisou, pela
mesma causa.

O relatório traz `move_vs_edge`, o deslocamento máximo sobre a aresta mediana.
Acima de uns **0,7** a superfície começa a dobrar sobre si mesma: o
deslocamento passou a ser maior que o detalhe que a malha consegue
representar. O remédio é malha mais fina ou amplitude menor, e o número diz
qual dos dois está faltando.

### `array`: um verticilo a partir de uma folha

```gbx
sweep franja hidden color=folha
  profile ribbon 0.09
  at 0,0,0
  at 0.52,-0.04,0
  smooth 4
  scale 1 0.06
  array radial n=14 tilt=-40 radius=0.03 start=13
  array line n=9 step=0,0.145,0 scale=0.12 twist=230
```

Duas linhas: a primeira faz um verticilo de catorze franjas, a segunda empilha
nove verticilos subindo. `scale` é a escala da ÚLTIMA cópia e a rampa
interpola — **sem ela nove camadas empilhadas são um cilindro de folhas, não
um pinheiro**. `start` desencontra os verticilos entre si.

**A peça é construída ao longo do RAIO**, e o raio é o primeiro eixo que não é
o de rotação: com `axis=y` a peça aponta para +X, com `axis=x` para +Y, com
`axis=z` para +X. `tilt` negativo sempre a deita contra o eixo.

Essa convenção está escrita porque a primeira versão não a tinha: o
perpendicular saía de uma fórmula genérica, com `axis=y` o raio caía em −Z, a
peça construída em +X ficava **em cima** do eixo de inclinação e `tilt` não
fazia absolutamente nada. O render não denunciou, porque a queda que eu via
vinha da curva da própria folha.

`array` não substitui `scatter`: espalhamento pousa por raio sobre um alvo, o
que é colocação no chão. `array` repete a própria peça, sem alvo.

### `hidden`: o `prop` dos blocos geradores

```gbx
sweep franja hidden color=folha
```

`field`, `voxel`, `terrain`, `sweep`, `plant`, `cloth`, `tiles` e `city` criam
peça que entra no modelo. Quando a peça é só matéria-prima — uma franja que
vira copa, um perfil que vira tronco — `hidden` a mantém fora do modelo sem
tirá-la do alcance pelo nome. É o que `prop` é para `part`.

Sem isso a franja aparece **duas vezes**: dentro da copa e sozinha na origem.

## Regiões

Máscara de posição, usada por `paint ... where` e `drop where`. É **dado**, não
closure: por isso entra no hash, vai para o cache, aparece no `.gbxg` e pode ser
descrita no relatório.

| Forma | Escrita |
| --- | --- |
| tudo | `all` |
| esfera | `sphere x,y,z raio` |
| elipsoide | `ellipsoid x,y,z rx,ry,rz` |
| caixa | `box x,y,z x,y,z` |
| fatia | `slab <eixo> min max` |
| semiespaço | `above <eixo> valor` / `below <eixo> valor` |
| cilindro infinito | `cylinder <eixo> x,y,z raio` |

Combinadores: `and`, `or`, `not` e parênteses. `or` liga mais fraco que `and`,
então `a and b or c` é `(a and b) or c`. Cantos trocados em `box` e `slab` são
normalizados, porque uma caixa vazia não pinta nada e não avisa.

## Blocos `field`: corpo orgânico

Um campo de distância é a forma de fazer um corpo que é **uma malha fundida**.
Esferas e cápsulas encostadas umas nas outras deixam costura visível em cada
junta; no campo, `blend` cola tudo num volume só.

```gbx
field corpo res=0.012 blend=0.035
  ellipsoid 0,1.05,0      0.17,0.26,0.12   color=pano
  capsule   0,1.44,0 0,1.52,0      0.055   color=pele
  tapered   0.19,1.38,0 0.33,1.05,0.02  0.058 0.045  color=pele
  cut sphere 0,1.5,0.2 0.05
  shell 0.01
smooth 55
```

| Parâmetro de `field` | Padrão | Efeito |
| --- | --- | --- |
| `res` | 0.012 | Tamanho da célula em metros |
| `blend` | 0 | Raio de fusão. **0,03 a 0,05 deixa pescoço e cintura visíveis; acima de 0,06 tudo derrete num volume só.** Zero é união dura |
| `sharp` | true | Posiciona o vértice por mínimos quadrados sobre as normais, preservando quina viva |
| `block` | 8 | Células por aresta de bloco de poda. Só estratégia: não muda a malha |

Formas, acumuladas da esquerda para a direita:

| Forma | Escrita |
| --- | --- |
| esfera | `sphere x,y,z r` |
| elipsoide | `ellipsoid x,y,z rx,ry,rz` |
| caixa | `cube x,y,z hx,hy,hz [round=]` |
| cápsula | `capsule ax,ay,az bx,by,bz r` |
| cápsula que afina | `tapered ax,ay,az bx,by,bz ra rb` |
| tronco de cone | `cone x,y,z r0 r1 h` |
| toro | `torus x,y,z major minor` |
| semiespaço | `below_y valor` |

Prefixos e operações unárias:

- `cut <forma>` subtrai; `isect <forma>` interseciona.
- `shell <t>` troca o sólido por uma casca de espessura `2t`.
- `offset <d>` dilata (`d > 0`) ou corrói (`d < 0`).

`color=` em cada forma pinta a região dela: cada vértice recebe a cor da
primitiva mais próxima. O bloco termina na primeira linha que é um modificador
de malha — `smooth 55` acima já está operando sobre a malha pronta.

## Blocos `voxel`: estilo blocado

Não é um campo em resolução grossa. O malhador de voxel emite só as faces de
fronteira, com as quinas exatamente nos cantos da célula; um campo em célula
grande sairia chanfrado, nunca quadrado.

```gbx
voxel boneco cell=0.0625 anchor=standing greedy=false
  pal b #4A3528
  pal c #33406B
  layer ........ ..bbbb.. ..bbbb.. ........
  layer ........ ..cccc.. ..cccc.. ........
```

Uma camada por andar, **de baixo para cima**. Dentro da camada, uma linha por
fatia em Z, **de trás (−Z) para a frente (+Z)**. Cada caractere é uma célula em
X. `.` e espaço são vazio. `row <texto>` acrescenta uma fatia à última camada,
para quem prefere uma linha por fatia.

| Parâmetro | Padrão | Efeito |
| --- | --- | --- |
| `cell` | 0.0625 | Tamanho da célula em metros |
| `anchor` | standing | `standing` centra em X,Z e apoia em y=0; `center`; `corner` |
| `greedy` | false | Funde faces coplanares da mesma cor |

**Sobre `greedy`:** corta os triângulos para uma fração, e **cria junta em T** —
a malha passa a contar arestas abertas, porque um retângulo grande encosta no
meio da aresta de um pequeno. Serve para render e exportação; não serve quando a
malha precisa ser estanque. A contagem de topologia mostra isso em vez de
esconder.

Regras de ofício do formato, que o motor não impõe mas o resultado cobra:

- Separe volumes vizinhos por **cor**, não por espaço: tronco e manga da mesma
  cor e da mesma largura leem como um bloco único.
- Uma célula é o menor detalhe possível. Olho, boca e fivela ocupam uma célula.
- Grade pequena: 8 a 16 células de largura já dá um personagem.

## Blocos `terrain`: relevo

A primeira ilha deste motor era um disco perfeitamente plano, e isso não era
estilo — era falta de ferramenta. A altura de cada ponto é uma **pilha de
camadas** aplicadas em ordem.

```gbx
terrain ilha w=92 d=92 res=0.62 seed=7 color=grama
  add 1.4 disc 0,0 40.5 4          // patamar largo
  add 4.0 disc 0,0 32 25           // morro central
  noise amp=1.25 freq=0.030 oct=4
  noise amp=0.48 freq=0.092 oct=3 ridged
  scale 0 not disc 0,0 41.5 3.2    // cai a zero na borda
  flatten auto disc 0,2 15 7       // platô do templo
  clip disc 0,0 42 0
  skirt -4.6
  tint areia below 0.30
  tint rocha slope 34 90
```

| Camada | Efeito |
| --- | --- |
| `add <h> <máscara>` | Soma altura. Com disco de borda macia, **o peso é o perfil do morro** |
| `noise amp= freq= oct= gain= lac= damp= ridge= warp= warpfreq= [ridged\|eroded] <máscara>` | Soma ruído fractal, centrado em zero |
| `scale <f> <máscara>` | Multiplica o acumulado. Com fator 0 é a queda que leva a borda ao mar |
| `flatten <h>\|auto <máscara>` | Platô. `auto` mede a cota que já existe no centro |
| `terrace <degrau>` | Corta a altura em patamares |
| `erode droplets= seed= steps= radius= rate= deposit= maxcut= ...` | **Erosão hidráulica.** Daqui para baixo o terreno é uma grade |
| `clip <máscara>` | Célula com peso abaixo de meio é descartada |
| `skirt <h>` | Parede vertical da borda recortada até essa altura |
| `tint <cor> [below h] [above h] [slope a b] [where <máscara>]` | Regra de cor; valem em ordem, a última que casa vence |

### As três formas de ruído

| Palavra | O que dá |
| --- | --- |
| (nenhuma) | fBm comum: colina redonda e isótropa |
| `ridged` | Cristas, com o detalhe concentrado nelas (`ridge=` controla quanto) |
| `eroded` | fBm amortecido pela própria inclinação: crista limpa, encosta lisa |

`warp=` distorce o ponto de amostragem com outro ruído. Colina de fBm puro não
tem direção e lê como cobertor amassado; distorcida, a crista torce.

**`eroded` não é erosão.** É uma função de (x,z) que imita o resultado visual.
Não move material, não cava vale com fundo e não tem rio. A faixa de saída dele
é mais estreita que a do fBm comum, então `amp` precisa ser maior.

### `erode`: a camada que muda o regime

Tudo o mais é função pura de (x,z) — pode-se perguntar a altura de qualquer
ponto a qualquer hora. Erosão não: ela **move material**, e onde ele para
depende do caminho que a água fez. Quando ela entra, o terreno passa a ser
calculado sobre uma grade, e a normal sai da grade em vez da derivada.

```gbx
  erode droplets=34000 seed=3 steps=38 radius=3 rate=0.11 deposit=0.25 maxcut=0.10
```

As gotículas correm **em sequência**, uma lendo o que a anterior escreveu. Em
paralelo o resultado dependeria da ordem de chegada, e um terreno que muda a
cada execução não serve ao cache por conteúdo.

A altura é **normalizada para [0,1] antes de erodir**. Os parâmetros clássicos
pressupõem isso; em metros, com célula de meio metro, o declive por célula fica
cem vezes maior que o previsto, a capacidade explode e a erosão cava
estalactites.

`maxcut` trava o quanto um ponto pode baixar, como fração do relevo. O
relatório traz `clamped_fraction`: se passar de poucos por cento, a trava
deixou de ser rede de segurança e virou a forma do terreno.

**Erosão precisa de relevo para trabalhar.** Numa ilha de seis metros ela
basicamente achata; o que ela dá — canal de drenagem, divisor, sedimento no pé
da encosta — só aparece onde há montanha. Veja `models/montanha.gbx`.

**`flatten auto` existe porque altura absoluta não funciona.** Quem põe um
templo num morro não sabe de cabeça a cota do morro — ela sai do ruído e muda
quando a semente muda. Escrever um número ali produz uma cratera quando o
chute erra para baixo.

### Máscaras não são regiões

| Forma | Escrita |
| --- | --- |
| tudo | `all` |
| disco | `disc x,z raio macio` |
| anel | `ring x,z interno externo macio` |
| retângulo | `rect x0,z0 x1,z1 macio` |

Com `not`, `and`, `or`; `or` liga mais fraco que `and`.

Uma **região** responde sim ou não; uma **máscara** responde quanto, de 0 a 1.
Para terreno isso é a diferença entre um platô e um degrau: achatar o chão sob
um templo com teste binário cria uma parede vertical na borda do círculo. Por
isso o `macio` é obrigatório em toda forma — deixá-lo opcional convidaria a
esquecê-lo justo onde ele importa.

**O que um campo de altura não faz:** caverna, arco, balanço. Ele é uma função
de (x,z), e dizer isso é melhor que descobrir depois.

## Peças compostas e espalhamento

`.gbx` não tem laço, e um mundo tem trezentas árvores. Escrever trezentas
linhas de `copy` daria um arquivo que ninguém lê nem edita, e esconderia que o
motor não sabia povoar uma superfície.

| Instrução | Efeito |
| --- | --- |
| `prop <nome>` | Abre uma parte que **não entra no modelo**: existe só para ser espalhada |
| `prop <nome> from a b c` | O mesmo, juntando partes já escritas numa peça composta |
| `group <nome> from a b c` | Junta partes numa só, e esta **entra** no modelo |
| `scatter <nome> from <peça> on <alvo>` | Abre um bloco de espalhamento |
| `place <nome> from <peça> on <alvo>` | O mesmo bloco, com os pontos escolhidos à mão (`at x,z [giro]`) |

Árvore é tronco mais copa, e `part` começa por **uma** primitiva — por isso a
peça composta existe. O espalhamento recebe um nó, não uma lista.

```gbx
prop pin_tronco
  cylinder r=0.17 h=1.1 seg=6 color=tronco
  move 0 0.55 0
prop pin_copa
  cone r=1.45 h=1.9 seg=7 color=pinho
  move 0 1.75 0
prop pinheiro from pin_tronco pin_copa

scatter mata from pinheiro on ilha
  count 78
  seed 11
  spacing 3.3
  size 0.62 1.05
  sink 0.10
  slope 28
  tilt 4
  area cylinder y 0,0,0 38 and not cylinder y 0,0,0 10
```

| Parâmetro | Padrão | Efeito |
| --- | --- | --- |
| `count` | 50 | Quantas cópias se quer. O relatório diz quantas couberam |
| `seed` | 1 | Mesma semente, mesmo mundo, sempre |
| `spacing` | 0 | Distância mínima entre centros, em metros |
| `size a b` | 1 1 | Faixa de escala por cópia |
| `yaw` | ligado | Giro aleatório em torno de Y |
| `sink` | 0 | Quanto afundar a peça, para a base não flutuar |
| `slope` | 90 | Inclinação máxima do chão que aceita a peça, em graus |
| `tilt` | 0 | Inclinação aleatória da peça, em graus |
| `area` | tudo | Recorte, testado no ponto onde a peça **pousou** |
| `at x,z [giro]` | — | Ponto escolhido. Uma linha por ponto; com eles, não há sorteio |

Num terreno com relevo, `place` não é conveniência: a cota sai do ruído e muda
com a semente, então escrever a altura de um templo à mão é um número que para
de valer na primeira mexida.

Cada cópia é **pousada por raio vertical** no alvo e herda dali a altura e a
inclinação do chão — por isso a entrada são duas malhas e não uma lista de
coordenadas.

**O que ele não faz, e o relatório não esconde:** não evita que duas peças se
cruzem (só mantém a distância entre os CENTROS), não sabe o que é um caminho
(quem quer árvore fora da trilha recorta a área), e dois espalhamentos
diferentes não enxergam um ao outro. E ele joga dardo: pedir 120 pinheiros com
distância mínima de 3,3 m numa área que comporta 80 rende 80. O relatório traz
`asked`, `placed` e `complete` para cada um — pedir o que não cabe e o motor
calar seria o defeito.

## Blocos `sweep`: varrer um perfil por um caminho

Varredura é como se fazem corda, cano, tronco, corrimão, trilho e tentáculo:
uma forma plana percorre uma curva e deixa a casca atrás de si.

```gbx
sweep corda color=fibra
  profile circle 0.03 8
  at 0,0,0
  at 0.4,0.9,0.2
  at 1.1,1.2,-0.3
  smooth 12
  scale 1 0.6
  twist 180
  caps true
```

`to` acrescenta um ponto do caminho; `smooth n` interpola entre eles com uma
Catmull-Rom centrípeta, que é a variante que não dá laço em curva fechada.
`profile` aceita `circle`, `polygon`, `star` e `ribbon`. `scale a b` afina do
começo ao fim, `twist` gira o perfil ao longo do caminho, `close` fecha o
caminho em anel.

O referencial é transportado paralelamente ponto a ponto, não recalculado por
produto vetorial com um eixo fixo: um caminho que suba na vertical não tem
referencial degenerado, e o perfil não dá um giro súbito no meio da curva.

`loft` costura perfis diferentes em vez de repetir um só, e serve para uma
seção que muda de forma, não só de tamanho.

## Blocos `plant`: gramática que vira galho

Uma L-system reescreve uma palavra repetidas vezes e uma tartaruga 3D anda
sobre o resultado. É a forma barata de ter uma árvore que não é a mesma
árvore.

```gbx
plant arvore seed=4 color=casca
  axiom A
  rule A -> !F[&>B]/////[&>B]///////[&>B]
  rule B -> !F[-FL][+FL]>A
  iterations 5
  angle 24
  step 0.42
  radius 0.09
  thin 0.78
  shorten 0.88
  gravity 0.06
  leaf 0.13 color=verde
  sides 7
```

`F` anda desenhando, `+ - & ^ \ /` giram, `[` e `]` guardam e devolvem a
posição, `!` afina, `<` e `>` encurtam e alongam, `L` deixa uma folha.

Duas coisas valem saber:

- `rule A -> X | Y` escolhe entre alternativas pela semente, e é isso que faz
  duas árvores da mesma gramática diferirem.
- Há um teto de símbolos. Uma gramática que cresça exponencialmente estoura a
  memória antes de estourar a paciência, e o relatório diz quando o teto
  cortou — número pequeno demais de galhos quase sempre é isto.

Cuidado com a regra do tronco: `F -> FF[...]` dobra o **tronco** a cada
iteração, e cinco iterações dão um poste de sete metros. Quem deve crescer é a
ponta, não o caminho até ela.

## Blocos `cloth`: pano por simulação

O pano é simulado por Verlet com relaxação de restrições e o resultado é
**assado**: sai uma malha parada. Pano que balança no jogo é outra coisa, e o
motor não promete isso.

```gbx
cloth bandeira w=1.1 d=0.8 nx=26 nz=20 seed=3 color=tecido
  upright
  pin -x
  height 2.9
  wind 9,0,5
  gust 0.5
  steps 420
  relax 32
```

- `pin` escolhe o que fica preso: `-x`, `+x`, `-z`, `+z`, `corners-x`,
  `corners-z`, `gathered:n` ou `none`.
- `upright` faz o pano nascer **em pé**, no plano XY. Deitado, prender uma
  borda dá toalha ou bandeira de varal; cortina, estandarte e capa precisam
  nascer na vertical, porque a dobra de um pano em pé é outra. Girar o
  resultado depois não resolve: daria um pano deitado virado de lado.
- `gather` comprime a borda presa. É o que faz a prega existir: cortina só tem
  prega porque o tecido é mais largo que o trilho. Com `gather 0.72` sobram 28%
  de pano para dobrar.
- `wind` é **velocidade do ar em m/s**, não aceleração: 5 é brisa, 15 é
  vendaval. O ar empurra o que está parado em relação a ele e larga o que já o
  acompanha, e resiste sempre — sem ar o pano cairia como pedra.
- `sphere c r` põe obstáculo, `floor y` põe chão, `friction` é o que segura o
  pano em cima do obstáculo em vez de deixá-lo escorregar todo para o chão.

### Como ler o relatório do pano

O manifesto traz, por pano:

| campo | o que diz |
| --- | --- |
| `stretch_p99` | estiramento estrutural do percentil 99 — **este é o número** |
| `max_stretch` | a pior aresta estrutural |
| `max_shear`, `max_bend` | diagonais e dobra, separadas |
| `clamped_steps` | passos em que o teto de deslocamento agiu |
| `settled` | se o pano parou de se mexer |

Acima de uns 10% de `stretch_p99` o tecido está elástico demais e parece
borracha. O **máximo** pode passar disso sem que o pano esteja errado: franzir
é comprimir, e tecido comprimido flamba, o que concentra tensão em poucas
arestas. Um pano de mil e quinhentas arestas com uma esticada 40% numa prega
está certo; julgá-lo pelo máximo seria julgá-lo por uma aresta.

`clamped_steps` alto quer dizer que as forças são grandes para o espaçamento e
que o resultado é o que o teto deixou passar, não o que a física diria.

### A geometria importa mais que o parâmetro

Uma bandeira presa em duas quinas enrola e pende, por mais que se mexa em
`relax`, `stiffness` e `damping` — foram quatro rodadas de ajuste até medir.
Presa na adriça inteira, a borda junto ao mastro, o mesmo pano passou de 8,4%
para 3,2% de `stretch_p99`. Quando o número não melhora com parâmetro, o
errado costuma ser a montagem.

## Blocos `tiles`: kit modular por encaixe

O autor não escreve o mapa. Escreve os ENCAIXES — quem pode ficar ao lado de
quem — e a grade deduz o resto por colapso de função de onda. Trocar a semente
dá outro mapa sem que uma regra mude.

```gbx
prop laje
  cube w=1.96 d=1.96 h=0.2 color=pedra
  move 0 0.1 0

tiles ruina w=16 d=16 cell=2 seed=9 attempts=60
  tile vazio   empty        sockets=f,f,f,f weight=0.5
  tile piso    from laje    sockets=a,a,a,a weight=5
  tile parede  from parede  sockets=p,p,f,a weight=2.4
  tile esquina from esquina sockets=f,p,f,p weight=1.6
  edge macico
  fix 8,8 torre
```

Os quatro encaixes vão na ordem **-x, +x, -z, +z**. Duas peças encostam quando
o encaixe que uma mostra numa direção casa com o que a outra mostra na direção
oposta.

- Nome igual casa com nome igual: `a` com `a`.
- `x>` casa com `x<` e nunca consigo. É o encaixe DIRECIONAL, para a peça que
  tem frente e verso — sem ele dois degraus ficariam de frente um para o outro.
- `tile <nome> empty` é peça sem geometria. Espaço aberto é peça como
  qualquer outra, com encaixe e peso; sem ela o kit preencheria tudo de parede.
- `rotate=false` é para a peça que tem frente. Um trono virado para a parede é
  pior que um trono a menos.
- `edge <peça>` fecha o anel de fora. Sem isso a borda fica com encaixe aberto
  para o nada e a grade escolhe o que quiser ali.

A peça precisa ser `prop`, não `part`: `prop` não entra no modelo sozinha. Com
`part`, o kit inteiro apareceria empilhado na origem, além do mapa.

E toda peça precisa caber na célula. Uma que vaze invade a vizinha, e aí o
encaixe deixa de valer — o motor não tem como saber disso.

### Encaixe que mente não dá erro, dá mapa vazio

A primeira versão da ruína declarava `a` (aberto) no lado onde o muro está. O
solucionador obedeceu: entregou um mapa só de maciço, com zero paredes e zero
pisos. Válido, resolvido na primeira tentativa, e inútil.

Por isso o relatório conta o uso por peça. Peça com zero no `usage` é a
primeira coisa a olhar — ela não está no mapa porque nada casa com ela.

| campo | o que diz |
| --- | --- |
| `variants` | peças × rotações distintas: o que a grade escolhe de verdade |
| `attempts` | tentativas gastas; uma é o esperado |
| `contradictions` | quantas se encurralaram — muitas é encaixe apertado, não azar |
| `collapsed` / `propagated` | sorteadas contra deduzidas pela regra |
| `usage` | quantas vezes cada peça entrou |

`propagated` alto é sinal de kit bem amarrado: a regra está fazendo o trabalho.

## Blocos `city`: cidade por subdivisão recursiva

Nenhuma rua é escrita. O terreno inteiro é cortado ao meio por uma avenida,
cada metade é cortada de novo, e assim até o pedaço virar quadra. Cada quadra
vira lotes, cada lote vira prédio recuado da divisa.

```gbx
city cidade w=320 d=320 seed=12
  avenue 16
  alley 5.5
  block 44
  lot 17
  setback 1.4
  floor 3.3
  floors 1 4
  downtown 4.5
  empty 0.09
  landmark 0.05
  road     #33343A
  pavement #6D6A63
  wall     #B0A697 #8A7D70
  roof     #4A4E57
```

A hierarquia das ruas sai do método, não de um parâmetro: o primeiro corte
atravessa tudo e por isso é avenida; o último só separa duas casas e por isso
é viela. Uma malha de ruas todas iguais parece tabuleiro, e nenhuma quantidade
de ruído conserta isso — o que falta ali é ordem, não desordem.

- `downtown` é quanto o centro cresce. Um é cidade plana. O impulso vale num
  PLATÔ no miolo, não num ponto: queda lisa desde a origem faria o impulso
  cheio valer para um lote só, e o resultado seria cidade plana com um prédio
  alto perdido no meio.
- `landmark` é a fração de prédios que destoam, e só acontece onde já é alto.
  Uma torre de quarenta andares num subúrbio não é referência, é erro.
- `empty` deixa lotes sem prédio: praça, pátio, terreno baldio.
- `floors a b` é a faixa de andares na BORDA; o centro multiplica.

### O que este gerador não faz

Terreno, curva de nível, rio, praça desenhada, rua diagonal, rotunda. Tudo é
paralelo aos eixos: é cidade de planície e malha ortogonal. O relatório não
finge o contrário, e `city` não é o bloco para uma cidade medieval de ruas
tortas.

| campo | o que diz |
| --- | --- |
| `coverage` | fração do terreno com pegada de prédio |
| `too_small` | lotes que o recuo engoliu |
| `empty_lots` | vazios sorteados mais os engolidos |
| `tallest`, `mean_height` | a silhueta em dois números |

`coverage` entre 0,2 e 0,4 é cidade. Muito abaixo é subúrbio; muito acima é
maciço sem rua. `too_small` alto não é cidade com praça: é `setback` grande
para o `lot_max`.

## Blocos `texture`: desenho autoral no atlas

A cor de vértice não desenha sobrancelha. Para uma linha de dois milímetros num
rosto de dezoito centímetros seria preciso malha densa o bastante para segurar
a borda — e aí o orçamento se foi para pintar um traço.

```gbx
texture pele_atlas res=768 padding=5
  decal olho_E   at=-0.034,1.632,0.078 dir=-0.25,0.05,1 size=0.030,0.022 color=branco
  decal iris_E   at=-0.032,1.630,0.082 dir=-0.25,0.05,1 size=0.014,0.016 color=verde soft=0.2
  decal sobranc_E at=-0.035,1.654,0.076 dir=-0.25,0.15,1 size=0.034,0.008 rot=7 shape=rect round=0.8 color=cabelo
  decal boca     at=0,1.580,0.084 dir=0,-0.15,1 size=0.040,0.009 shape=rect round=1 color=boca
```

### O decalque é dito em metros, no mundo

Esta é a decisão que define o bloco. Depois do desdobramento, a UV de uma
cabeça é um retalho sem relação óbvia com o rosto: pedir ao autor que escreva
"elipse preta em u=0,37 v=0,62" é pedir que ele leia o atlas e adivinhe — e
mudar o desdobramento faria o rosto inteiro escorregar.

Cada texel do atlas já sabe sua posição e sua normal no mundo. O decalque é
testado contra o mundo e pintado no atlas. **O autor nunca toca numa
coordenada de textura, e redesdobrar não move nada de lugar.**

| parâmetro | o que faz |
| --- | --- |
| `at=x,y,z` | centro, em metros |
| `dir=x,y,z` | a normal que a superfície precisa ter ali |
| `size=w,h` | largura e altura, em metros |
| `shape=` | `ellipse`, `rect` (com `round`) ou `ring` (com `inner`) |
| `rot=` | giro em torno de `dir`, em graus |
| `soft=` | borda macia, de 0 a 1 |
| `facing=` | cosseno mínimo entre a normal do texel e `dir` |
| `depth=` | meia-espessura da caixa de projeção, em metros |

`facing` e `depth` são os dois freios de projeção de adesivo. Sem o primeiro, o
olho aparece também **na nuca**, porque a nuca está dentro da caixa. O segundo
existe porque `facing` sozinho não impede que uma segunda superfície paralela,
atrás — uma mecha de cabelo — receba o mesmo desenho.

### A cor de vértice continua sendo o fundo

A textura não substitui o trabalho de cor já feito: o atlas nasce da cor de
vértice assada, e os decalques entram por cima. O que a textura acrescenta é só
o que a cor de vértice não consegue — o detalhe menor que um triângulo.

A textura é do **modelo**, não da peça: um personagem tem um atlas, não um por
parte. O PNG sai ao lado do modelo e vai também **dentro** do GLB, como
`bufferView` e `image`; arquivo solto ao lado chega quebrado em metade dos
destinos.

### Decalque com zero texel errou o alvo

```json
"missed": ["olho_D"]
```

É o sinal que importa, e o mesmo do kit modular: zero não é "pouco", é "errou".
Ou o ponto está dentro da malha, ou `dir` aponta para o lado errado, ou a peça
não tem UV ali. **Nenhum desses dá erro sozinho** — o build termina, a textura
sai, e o rosto simplesmente não tem olho.

O relatório traz ainda a cobertura do atlas e o estiramento máximo do
desdobramento, porque um decalque bem colocado num atlas mal desdobrado sai
esticado e a culpa parece ser do decalque.

### Ver é parte de fazer

`gbxmesh render` refaz a textura e a amostra na prévia. Custa caro — desdobrar
e assar a cada imagem — mas prévia que não mostra o rosto não serve para
revisar, e um recurso que o próprio motor não enxerga é um recurso que ninguém
revisa.

## Blocos `body`: corpo humanoide paramétrico

O motor já sabia fazer corpo por campo de distância, e o resultado deforma mal.
Contorno dual entrega malha **isotrópica**: triângulos do mesmo tamanho em todo
lugar, sem relação com onde o corpo dobra. Um cotovelo precisa de anéis em
volta do braço — e isso não é um ajuste do contorno dual, é outra coisa.

```gbx
body guarda hidden h=1.92 sides=12
  shoulders 1.22
  chest 1.18
  waist 1.06
  arm 1.2
  sleeve 0.3
  shirt #3B5E8C
  trousers #2B3242
  skin #D9A87C
place g1 from guarda on chao
  at -2.9,0 0
```

Todas as larguras são **multiplicadores**, não metros: `chest 1.2` quer dizer
"peito vinte por cento mais largo que o normal para esta altura". Assim a mesma
ficha serve para uma criança e para um gigante, e um elenco não perde a
coerência quando alguém muda de altura.

O bloco também registra o **esqueleto** que combina com as proporções, sob o
mesmo nome — `rig guarda` funciona direto. Um corpo paramétrico sem esqueleto
obrigaria o autor a escrever à mão um que já existe.

### A malha é construída sobre os ossos

Os membros seguem o esqueleto, não uma tabela própria. A primeira versão tinha
as duas coisas: a malha saía em pose A e o esqueleto em pose T. Nada
reclamava — o modelo abria, o render ficava bonito — e a pesagem teria amarrado
o braço a um osso que passa a trinta graus dele. **Duas fontes para a mesma
verdade é uma a mais.**

### O que ele não é

Braço e tronco são peças separadas que se interpenetram no ombro, como num
boneco de baixa contagem. Para pele contínua — ombro que amassa, axila
fechada — o caminho é outro, e este bloco não finge o contrário.

### O que a topologia de laço comprou, medido

| pose | invertidos em 888 |
| --- | --- |
| cotovelo até 70° | 0 |
| joelho até 70° | 0 |
| cotovelo 85° | 5 |
| joelho 100° | 30 |
| cotovelo 85° + ombro 40° | 36 |

E zero órfãos, zero vazamento entre membros — sem nenhum ajuste. O corpo por
campo de distância precisou de três correções seguidas para chegar perto disso.

### Uma regra de manual que não se aplicou

"Mais anéis na dobra" é o conselho padrão. Eu segui: pus dois anéis
flanqueando o cotovelo, primeiro a uma fração do osso e depois à distância do
raio. Medido contra a versão de cinco anéis, com os mesmos pesos:

| pose | cinco anéis | sete anéis |
| --- | --- | --- |
| cotovelo 85° | **5** | 10 |
| joelho 100° | **30** | 36 |
| cotovelo 85° + ombro | **36** | 45 |

Os anéis extras **pioraram** tudo, e custavam cento e noventa e dois
triângulos. A mistura linear colapsa numa faixa em volta da junta, e anel a
mais dentro dessa faixa é só mais superfície para dobrar sobre si mesma.

### `morph`: alvos de deformação no glTF

```gbx
body figura h=1.78 sides=14
  shoulders 1.04
  morph forte    shoulders=1.4 chest=1.32 arm=1.35
  morph magro    chest=0.78 waist=0.68 arm=0.74
  morph caricato head=1.9 arm=0.8 leg=0.78
```

Cada `morph` é a mesma ficha com alguns valores trocados. O que vai para o
glTF **não é uma malha por variante**: é a diferença entre cada uma e a base,
vértice a vértice, como `targets` da primitiva, com os nomes em
`extras.targetNames` e os pesos iniciais em zero — o modelo abre na forma base.

Isso só funciona porque a ordem dos vértices do corpo depende das contagens e
nunca das medidas. Dois corpos de tamanhos opostos têm a mesma malha, ponto a
ponto, e é essa propriedade que transforma "outra ficha" em "alvo de morph".

**A solda do exportador fica desligada quando há morph**, pela mesma razão que
com skin: o delta é por vértice na ordem da malha, e soldar reordenaria a
lista por baixo.

E há uma guarda antes de calcular qualquer delta: o motor reconstrói o corpo
base e confere, vértice a vértice, que ele é a malha exportada. Se alguma
operação depois do `body` mexeu nela — orçamento, outra solda, qualquer coisa
que mude a contagem — os morphs são **descartados e o manifesto diz por quê**.
Um morph a menos é um aborrecimento; um morph errado não dá erro em lugar
nenhum: o modelo abre e o personagem se contorce.

Só um corpo do modelo pode ter morphs, porque o glTF liga os alvos a uma
malha.

Para ver: `gbxmesh render modelo.gbx --morph forte@1 --morph magro@0.3`. A
prévia soma os deltas pelos pesos, que é o que um motor faz — reconstruir a
variante direto daria uma imagem mais bonita e testaria outra coisa.

### O relatório

| campo | o que diz |
| --- | --- |
| `asked_height` / `measured_height` | o que foi pedido e o que a malha mede |
| `heads_tall` | 7,5 é adulto realista; 5 é heroico; 3 é caricatura |
| `shoulder_span` | de ombro a ombro |

`measured_height` é separado de propósito: sapato e cabelo somam, e um corpo de
1,80 pedido que mede 1,84 não é erro, mas também não é o que o autor escreveu.

### `gbxmesh fit`: ajustar o corpo contra silhuetas

```sh
gbxmesh fit --image front=ref/frente.png --image right=ref/perfil.png \
            --height 1.78 --source "foto propria, 2026" --out corpo.gbx
```

O motor gera um corpo, desenha a silhueta nas mesmas vistas das referências,
mede a sobreposição e mexe num número de cada vez. **Não é inferência de forma
a partir de foto**: não há modelo treinado em lugar nenhum. É busca.

A saída é o bloco `body` pronto para colar — o que o autor passa a manter é
texto, não um binário.

#### Duas coisas que o teste com gabarito revelou

O único jeito honesto de testar um ajuste sem fotos é gerar o alvo com o
próprio motor, porque aí existe gabarito. Fiz isso.

**Primeira:** a sobreposição não chega a 1 nem com o modelo certo. O alvo
pontuou **0,959** contra a própria silhueta — a referência passa por extração
de máscara e por registro, e isso custa alguns centésimos. O ajuste chegou a
**0,954**, a cinco milésimos do atingível. Leia a sobreposição contra esse
teto, não contra 1.

**Segunda, e mais importante:** sobreposição ótima **não quer dizer parâmetros
certos**. No mesmo teste, `shoulders` e `chest` ficaram 0,2 longe do gabarito
com a silhueta praticamente perfeita. Com o braço em pose T cobrindo o ombro,
a diferença que esses dois fazem na silhueta é menor que o ruído do registro.
Os dois corpos são visualmente o mesmo; os números não são os mesmos.

O que este comando entrega é **um corpo que cobre as referências**. Isso é
outra coisa, e vale dizer qual das duas você precisa.

#### O relatório

| campo | o que diz |
| --- | --- |
| `views` | IoU, falta e sobra por vista |
| `sensitivity` | quanto a nota piora ao mexer em cada parâmetro |
| `not_identified` | parâmetros que quase não mudam a silhueta |

`sensitivity` existe porque dez números com três casas parecem todos
igualmente apurados, e não são. Foi ele que separou dois diagnósticos que
pareciam o mesmo: quando ombro e peito erravam, a explicação óbvia seria "a
silhueta não os distingue" — mas a sensibilidade deles era alta. Logo não era
vale plano, era ótimo local, e o conserto estava na busca. (Insistir no mesmo
passo enquanto está ganhando, em vez de encolher a cada rodada.)

## Reaproveitamento

| Instrução | Efeito |
| --- | --- |
| `copy <parte> as <nova>` | Reusa **o mesmo nó** da parte original; o grafo deduplica, então cem cópias avaliam uma vez |
| `mirror <parte> as <nova> [eixo]` | Espelha a parte (padrão `x`) |

As duas abrem um bloco: as linhas seguintes modificam a nova parte.

## Esqueleto, pesos e animação

Hierarquia rígida com `pivot` basta para braço de robô: cada peça inteira gira
em torno de um ponto. Não serve para criatura — num cotovelo rígido a malha
abre uma fenda, e nenhum ajuste de pivô fecha. Skinning liga cada **vértice** a
vários ossos com peso, e o cotovelo dobra porque os vértices perto dele são
puxados pelos dois lados.

```gbx
skeleton ossos
  joint raiz     0,0.115,0   0,0.210,0
  joint tronco   0,0.210,0   0,0.300,0   raiz
  joint cabeca   0,0.300,0   0,0.360,0   tronco

rig ossos influences=4 falloff=4.5 smooth=1
rigid olho_L cabeca

clip acena
  frame 0.0
    cabeca 0,0,0
  frame 0.6
    cabeca 0,0,12
```

| Instrução | Efeito |
| --- | --- |
| `skeleton <nome> [humanoid=<altura>] [naming=unity\|rigify\|mixamo]` | Abre o bloco. Com `humanoid=`, já vem pronto |
| `joint <nome> <cabeça> <ponta> [<pai>]` | Um osso. O pai tem de estar declarado **antes** |
| `rig <esqueleto> influences= falloff= reach= sight= smooth= self=` | Calcula os pesos sobre a malha final |
| `rigid <parte> <osso>` | Peça que não deforma: segue um osso inteira |
| `clip <nome>` + `frame <t>` + `<osso> x,y,z` | Animação, em graus de Euler |

```sh
gbxmesh render models/faisca.gbx -o out/pose.png --pose acena@1.0
```

### Convenção de nome de osso

Nome de osso não é enfeite: é o que faz o personagem cair num rig que já existe
sem ninguém renomear nada.

```gbx
skeleton ossos humanoid=1.8 naming=rigify
```

| | quadril | peito | braço | antebraço | dedão do pé |
| --- | --- | --- | --- | --- | --- |
| `unity` | `Hips` | `Chest` | `LeftUpperArm` | `LeftLowerArm` | `LeftToes` |
| `rigify` | `spine` | `spine.003` | `upper_arm.L` | `forearm.L` | `toe.L` |
| `mixamo` | `mixamorig:Hips` | `mixamorig:Spine1` | `mixamorig:LeftArm` | `mixamorig:LeftForeArm` | `mixamorig:LeftToeBase` |

Mesma geometria nas três, só o nome muda. 21 ossos, pose em T, `.L` em X
positivo — a esquerda de quem encara +Z.

A cadeia da coluna do metarig do Rigify tem **sete** ossos e a nossa tem cinco.
Os nomes emitidos são os semanticamente certos, não os contíguos: `spine`,
`spine.001`, `spine.003`, `spine.004`, `spine.006`. Pular o `.002` e o `.005`
parece estranho e é o que faz o retarget acertar — um subconjunto de um rig
retargeta, um osso no lugar errado não.

**Não verificado nos motores.** Os nomes vêm da documentação de cada um;
nenhum dos três existe nesta máquina para conferir.

**A ponta do osso não é enfeite.** Os pesos saem da distância ao SEGMENTO
cabeça-ponta; medir ao ponto faria o antebraço inteiro ser puxado pelo cotovelo
e o pulso ficar sem dono.

**Linha de visada está DESLIGADA por padrão, e isso foi medido.** A ideia é
certa — só por distância o peito recebe peso do braço colado. O problema é o
teste: saber se o caminho fica dentro da carne exige saber se um ponto está
dentro da malha, e isso só se responde com volumes fechados que não se
sobrepõem. Personagem de verdade não é isso: a Faísca tem corpo e cauda se
interpenetrando, mais olho e boca soltos. A resposta vira ruído e a malha vira
do avesso — **415 triângulos invertidos com o teste ligado contra 21 com ele
desligado**, na mesma pose. `sight=true` para malha que é um volume fechado e
único.

Sem ele, o que segura o vazamento é `ratio`: um osso três vezes mais longe que
o mais próximo não influencia. Nas duas orelhas de uma criatura pequena, a
orelha oposta está no alcance com caminho limpo pela cabeça, as duas giram para
lados opostos, e a silhueta sai serrilhada.

```sh
gbxmesh rig models/faisca.gbx --pose acena@1.0
```

**Escolha os parâmetros pela MEDIDA, não no olho.** O comando `rig` diz quantos
triângulos viram do avesso, quantos distorcem, onde estão e quanto peso vaza
entre membros. Ajustar olhando o render achou o defeito grande e escondeu o
pequeno por quatro rodadas; a medida achou a causa numa.

**`smooth` existe porque a visibilidade é binária.** Ela liga e desliga de um
vértice para o vizinho, o campo de peso fica descontínuo, e campo descontínuo
RASGA a malha ao posar — uma fenda que aparece só na pose e parece defeito de
geometria. Uma passada fecha. Mais que isso amolece a peça, e em malha grossa
chega a fazer o ombro acompanhar a mão.

**A pose de bind é só translação**, então girar um osso gira em torno da cabeça
dele. O preço é não haver "roll" de osso.

**O que não foi verificado:** o portão desta fase diz "abrindo em Unity, Godot e
Blender sem ajuste manual", e nenhum dos três existe nesta máquina. O que foi
verificado é a estrutura e os BYTES do glTF: `skins`, `JOINTS_0`, `WEIGHTS_0`,
`inverseBindMatrices`, `animations`, pesos somando um, índices de osso na faixa
e quatérnios normalizados.

## Orçamento, níveis de detalhe e colisão

```gbx
part bola
  sphere r=0.5 seg=48 rings=24
  budget 400           // orçamento desta parte

model budget 24000     // orçamento do conjunto, dividido entre as partes
lod 8000 3000 1000     // níveis, do mais caro ao mais barato
collision auto         // hull | boxes | auto
```

| Instrução | Efeito |
| --- | --- |
| `budget <n> [crease=45]` | Decima a parte até `n` triângulos |
| `model budget <n>` | Decima o conjunto, dividindo `n` entre as partes pela contagem de cada uma |
| `lod <n> <n> ...` | Níveis de detalhe. Orçamentos **absolutos**, em ordem decrescente |
| `collision hull\|boxes\|auto` | Proxy de colisão |

**Os orçamentos de LOD são números escritos, não frações.** Fração exigiria
avaliar o grafo para saber o orçamento final, e um número que o autor não
escreveu é um número que ele não controla.

Cada nível e o colisor são **saídas nomeadas do mesmo grafo** (`lod1`, `lod2`,
`collision`), então passam pelo cache por conteúdo como qualquer outro nó, e cada
nível é decimado a partir do original — nunca em cascata, que acumularia o erro
dos níveis acima.

Nada é reduzido em silêncio: o relatório do `build` traz o orçamento pedido, o
resultado por parte, quantos colapsos foram recusados e por qual motivo, e o
desvio medido em metros de cada nível.

### Sobre `collision auto`

Compara casco convexo e caixas por parte e escolhe **a de menor inflação** —
o quanto o proxy é maior que a malha. Numa figura em pé o casco infla cerca de
2,5× e uma caixa única 6×; a regra antiga, de limiar, escolhia a caixa.

O casco é escalado para fora pelo fator que **prova** cobertura: se cada plano de
face está a pelo menos `r` do centróide e nenhum vértice estava mais de `e` para
fora, escalar por `1 + e/r` move cada plano para fora em pelo menos `e`. Um
colisor menor que o objeto deixa coisa atravessar, e esse defeito só aparece no
jogo.

**Decomposição convexa aproximada não existe.** É o que faria uma forma côncava
virar um punhado de convexos justos; o algoritmo de referência é o V-HACD e é
trabalho de fase própria. Para forma côncava o relatório diz `tight: false`, e é
informação, não desculpa.

## Operações finais

`model <modificador>` aplica ao conjunto já montado, não a uma parte:

```gbx
model standing
model weld
```

## Referência por imagem

Não faz parte da linguagem: é um comando à parte, porque a imagem entra como
**crítica** do modelo escrito, não como fonte de geometria.

```sh
gbxmesh ref inspect --image front=ref/frente.png --image left=ref/lado.png \
    --height 1.72 --source "foto minha, CC0" -o out/mascaras.png
gbxmesh ref critic  --image front=ref/frente.png --height 1.72 \
    --source "foto minha, CC0" models/criatura.gbx -o out/critica.png
gbxmesh ref palette --image front=ref/frente.png --height 1.72 --source "..."
gbxmesh ref hull    --image front=ref/frente.png --image left=ref/lado.png \
    --height 1.72 --source "..." -o out/envelope.glb
```

`--height` e `--source` são **obrigatórios**: silhueta não tem escala, e imagem
de referência tem dono. O SHA-256 de cada arquivo vai para o registro.

Isto **não é image-to-3D**: nenhum passo usa modelo treinado. O casco visual é um
**envelope** para blockout — silhueta não enxerga concavidade, e vistas axiais
deixam as diagonais soltas. O relatório mede quanto cada vista restringiu de
fato.

## UV e textura

Também um comando à parte: o desdobramento é uma etapa de saída, não algo que o
modelo declara.

```sh
gbxmesh uv models/criatura.gbx --out out/uv --size 1024
```

Produz a malha com UV (`.uv.glb`) e os mapas assados — albedo, oclusão de
ambiente e curvatura — com a borda alargada, mais o relatório: estiramento,
sobreposição, densidade de texel e ocupação do atlas.

**Distorção é teorema, não defeito.** Superfície curva não tem desdobramento sem
distorção; o que o motor faz é escolher onde ela cai (segmentando em charts) e
medir o resultado. E a sobreposição não é prometida como zero, porque o método
conforme não garante injetividade: há um limite declarado (`--max-overlap`), e o
motor aperta os charts e tenta de novo até caber nele.

## Comandos

```sh
gbxmesh build models/mascote.gbx --out out --formats glb,obj
gbxmesh inspect models/mascote.gbx
gbxmesh verify models/criatura.gbx          # compara malhador rápido e referência
gbxmesh graph models/mascote.gbx -o out/mascote.gbxg
gbxmesh cache stats --dir models/.gbxcache
gbxmesh cache clear --dir models/.gbxcache
gbxmesh render models/ilha.gbx -o out/ilha.png --view 22,-34 --zoom 1.5 --outline false
```

`--zoom` aproxima sem gerar imagem gigante para jogar fora quase toda.
`--outline false` desliga o contorno de tinta: ele separa peça de peça numa
miniatura, mas numa cena grande cada folha ganha borda e vira ruído.

`build` e `inspect` imprimem um relatório JSON com medidas, topologia, contrato
`expect`, custo do grafo e bytes por triângulo de cada artefato. O cache fica em
`.gbxcache` ao lado do modelo; `--no-cache` desliga o de disco.
