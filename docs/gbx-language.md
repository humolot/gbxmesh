# The `.gbx` language

*Portuguese original: [`gbx-language.pt-BR.md`](gbx-language.pt-BR.md).*

A declarative, line-oriented format for static assembly. Every line is a
complete instruction: an error points at one line, and editing one line cannot
break another. Comments start with `//`. Indentation is cosmetic and changes
nothing.

There are no formulas, loops or imports — that is `.gbxs`, a later phase. What
`.gbx` cannot express stays honestly outside it: the `terreno` model lives in
Rust (`gbxmesh demo terreno`) because it needs per-vertex noise.

## Structure

```gbx
meta title "Mascot"
meta note "blockout: capsule and spheres"
meta expect height 0.70 0.80

palette fur   #7D5A3C
palette belly #F4EDC4

part torso
  capsule r=0.16 h=0.14 seg=32 rings=10 color=fur
  scale 1 1 0.85
  move 0 0.30 0
  paint belly where ellipsoid 0,0.30,0.05 0.125,0.145,0.15 and above z 0.01

part ear_L
  sphere r=0.052 seg=18 rings=10 color=fur
  move 0.085 0.690 -0.01

mirror ear_L as ear_R

model standing
```

A `part` begins with **one** primitive and continues with modifiers. Parts
enter the model in the order they appear.

## Header

| Instruction | Effect |
| --- | --- |
| `meta title "text"` | Model title |
| `meta note "text"` | A note; may repeat |
| `meta expect <dim> <min> <max>` | A numeric contract in metres. `dim` is `width`, `height` or `depth` (or `x`, `y`, `z`). The report compares it against the measurement and the process exits with code 1 on failure |
| `palette <name> #RRGGBB` | Names a colour. Any `color=` accepts the name or the hex directly |

## Primitives

Every primitive is born **centred at the origin**. Resting on the ground is the
`ground` operation.

| Instruction | Parameters (defaults) |
| --- | --- |
| `cube` | `w=1 h=1 d=1` |
| `plane` | `w=1 d=1` |
| `grid` | `w=1 d=1 nx=8 nz=8` |
| `sphere` | `r=0.5 seg=32 rings=16` |
| `icosphere` | `r=0.5 sub=2` |
| `cylinder` | `r=0.5 h=1 seg=32` |
| `cone` | `r=0.5 h=1 seg=32` |
| `frustum` | `r0=0.5 r1=0.3 h=1 seg=32` |
| `capsule` | `r=0.2 h=0.5 seg=24 rings=8` — total height is `h + 2r` |
| `torus` | `major=0.5 minor=0.15 seg=32 sides=12` |
| `lathe radius,height ...` | `seg=32 cap=true` — a profile revolved around Y, two points minimum |
| `tube x,y,z ...` | `r=0.05 sides=12` — two points minimum |
| `roof` | `w=1 d=1 h=0.6 curve=2 lift=0.12 flare=0.1 tip=4 along=6 rings=5` — a hip roof with **upturned eaves** |

A four-sided `lathe` gives a pyramid with a concave profile, but a surface of
revolution has the same profile all the way around — and an upturned eave is
precisely the difference between the corner and the middle of a side. `lift`
raises the corner, `flare` pushes it outward, and `tip` says how concentrated
that is at the corner: at two, the whole side rises and the roof reads as
draped cloth.

All of them accept `color=`. **An unknown parameter is an error**, not a
warning: a `segs=` written instead of `seg=` and ignored silently would leave
the model different from what the author read.

## Modifiers

| Instruction | Effect |
| --- | --- |
| `move x y z` | Translates |
| `scale s` or `scale x y z` | Scales; normals use the inverse transpose |
| `rotate <axis> <degrees>` | Rotation; `about x,y,z` rotates around a point |
| `mirror <axis>` | Reflects (flips face winding automatically) |
| `material <slot>` | Material slot; parts with the same slot share the material in glTF |
| `paint <colour>` | Paints every vertex |
| `paint <colour> where <region>` | Paints only the vertices inside the region |
| `drop where <region>` | Removes triangles whose centroid falls in the region |
| `ground` / `center` / `standing` | Rests at y=0 / centres at the origin / centres in X,Z and rests |
| `flip` / `outward` | Flips winding / orients outward |
| `weld [tol]` | Welds coincident vertices |
| `flat` / `smooth [degrees]` | Flat normals / smooth with a crease limit (45 by default) |
| `pivot x,y,z [parent <name>]` | Pivot point and parent, for rigid hierarchy |
| `displace amp= freq= ...` | Displaces vertices by noise: rock, bark, grain |
| `array radial n=` / `array line n=` | Repeats the part in a ring or along a direction |

### `displace`: the variation no primitive has

A sphere is a sphere; a sphere displaced by noise is a boulder.

```gbx
part rock
  icosphere r=0.42 sub=1 color=stone
  displace amp=0.1 freq=1.9 oct=3 seed=6 bias=0.25 along=radial
  flat
```

`along` picks the direction: `normal` (the general case), `radial` (outward
from the centre — better on thin shells and boulders) or an axis (`x`, `y`,
`z`), for waves on a floor and grain on a wall. `bias` pushes the noise to one
side: positive only raises, which is what rock wants, because rock is made of
bosses and not craters.

**Coincident vertices move together.** A flat-shaded mesh keeps several
vertices at the same position, each with its own normal; displacing each by its
own normal would open the mesh at every hard edge. Here the direction is
decided by POSITION, one per place — the same care the skinning needed, for
the same reason.

The report carries `move_vs_edge`, the maximum displacement over the median
edge. Above roughly **0.7** the surface starts folding onto itself: the
displacement has become larger than the detail the mesh can represent. The cure
is a finer mesh or a smaller amplitude, and the number says which one is
missing.

### `array`: a whorl from a single leaf

```gbx
sweep frond hidden color=leaf
  profile ribbon 0.09
  at 0,0,0
  at 0.52,-0.04,0
  smooth 4
  scale 1 0.06
  array radial n=14 tilt=-40 radius=0.03 start=13
  array line n=9 step=0,0.145,0 scale=0.12 twist=230
```

Two lines: the first makes a whorl of fourteen fronds, the second stacks nine
whorls going up. `scale` is the scale of the LAST copy and the ramp
interpolates — **without it, nine stacked layers are a cylinder of leaves, not
a pine tree**. `start` offsets the whorls against each other.

**The part is built along the RADIUS**, and the radius is the first axis that
is not the rotation axis: with `axis=y` the part points to +X, with `axis=x`
to +Y, with `axis=z` to +X. A negative `tilt` always lays it back against the
axis.

That convention is written down because the first version did not have it: the
perpendicular came from a generic formula, with `axis=y` the radius landed on
−Z, the part built along +X sat **on top of** the tilt axis, and `tilt` did
absolutely nothing. The render did not give it away, because the droop I was
seeing came from the leaf's own curve.

`array` does not replace `scatter`: scattering lands copies on a target by
raycast, which is placement on the ground. `array` repeats the part itself,
with no target.

### `hidden`: the `prop` of generator blocks

```gbx
sweep frond hidden color=leaf
```

`field`, `voxel`, `terrain`, `sweep`, `plant`, `cloth`, `tiles`, `city` and
`body` create a part that enters the model. When the part is only raw material
— a frond that becomes a canopy, a profile that becomes a trunk — `hidden`
keeps it out of the model without putting it out of reach by name. It is what
`prop` is to `part`.

Without it the frond appears **twice**: inside the canopy and alone at the
origin.

## Regions

A position mask, used by `paint ... where` and `drop where`. It is **data**,
not a closure: that is why it enters the hash, goes into the cache, appears in
the `.gbxg` and can be described in a report.

| Shape | Written as |
| --- | --- |
| everything | `all` |
| sphere | `sphere x,y,z radius` |
| ellipsoid | `ellipsoid x,y,z rx,ry,rz` |
| box | `box x,y,z x,y,z` |
| slab | `slab <axis> min max` |
| half-space | `above <axis> value` / `below <axis> value` |
| infinite cylinder | `cylinder <axis> x,y,z radius` |

Combinators: `and`, `or`, `not` and parentheses. `or` binds more weakly than
`and`, so `a and b or c` is `(a and b) or c`. Swapped corners in `box` and
`slab` are normalized, because an empty box paints nothing and says nothing.

## `field` blocks: organic bodies

A distance field is how you make a body that is **one fused mesh**. Spheres and
capsules touching each other leave a visible seam at every joint; in a field,
`blend` glues everything into a single volume.

```gbx
field body res=0.012 blend=0.035
  ellipsoid 0,1.05,0      0.17,0.26,0.12   color=cloth
  capsule   0,1.44,0 0,1.52,0      0.055   color=skin
  tapered   0.19,1.38,0 0.33,1.05,0.02  0.058 0.045  color=skin
  cut sphere 0,1.5,0.2 0.05
  shell 0.01
smooth 55
```

| `field` parameter | Default | Effect |
| --- | --- | --- |
| `res` | 0.012 | Cell size in metres |
| `blend` | 0 | Blend radius. **0.03 to 0.05 keeps neck and waist visible; above 0.06 everything melts into one volume.** Zero is a hard union |
| `sharp` | true | Places the vertex by least squares over the normals, preserving hard edges |
| `block` | 8 | Cells per pruning-block edge. Strategy only: it does not change the mesh |

Shapes, accumulated left to right:

| Shape | Written as |
| --- | --- |
| sphere | `sphere x,y,z r` |
| ellipsoid | `ellipsoid x,y,z rx,ry,rz` |
| box | `cube x,y,z hx,hy,hz [round=]` |
| capsule | `capsule ax,ay,az bx,by,bz r` |
| tapering capsule | `tapered ax,ay,az bx,by,bz ra rb` |
| truncated cone | `cone x,y,z r0 r1 h` |
| torus | `torus x,y,z major minor` |
| half-space | `below_y value` |

Prefixes and unary operations:

- `cut <shape>` subtracts; `isect <shape>` intersects.
- `shell <t>` replaces the solid with a shell of thickness `2t`.
- `offset <d>` dilates (`d > 0`) or erodes (`d < 0`).

`color=` on each shape paints its region: every vertex takes the colour of the
nearest primitive. The block ends at the first line that is a mesh modifier —
the `smooth 55` above is already operating on the finished mesh.

## `voxel` blocks: blocky style

This is not a field at coarse resolution. The voxel mesher emits only boundary
faces, with the corners exactly at the cell corners; a field with large cells
would come out chamfered, never square.

```gbx
voxel doll cell=0.0625 anchor=standing greedy=false
  pal b #4A3528
  pal c #33406B
  layer ........ ..bbbb.. ..bbbb.. ........
  layer ........ ..cccc.. ..cccc.. ........
```

One layer per storey, **bottom to top**. Inside a layer, one line per Z slice,
**back (−Z) to front (+Z)**. Each character is a cell in X. `.` and space are
empty. `row <text>` appends a slice to the last layer, for those who prefer one
line per slice.

| Parameter | Default | Effect |
| --- | --- | --- |
| `cell` | 0.0625 | Cell size in metres |
| `anchor` | standing | `standing` centres in X,Z and rests at y=0; `center`; `corner` |
| `greedy` | false | Merges coplanar faces of the same colour |

**About `greedy`:** it cuts triangles to a fraction, and **creates T-junctions**
— the mesh starts counting open edges, because a large rectangle meets the
middle of a small one's edge. It is fine for rendering and export; it is not
fine when the mesh must be watertight. The topology count shows this instead of
hiding it.

Craft rules of the format, which the engine does not enforce but the result
demands:

- Separate neighbouring volumes by **colour**, not by space: a torso and a
  sleeve of the same colour and width read as one block.
- A cell is the smallest possible detail. An eye, a mouth and a buckle each
  occupy one cell.
- Small grids: 8 to 16 cells wide already gives you a character.

## `terrain` blocks: relief

This engine's first island was a perfectly flat disc, and that was not style —
it was a missing tool. Each point's height is a **stack of layers** applied in
order.

```gbx
terrain island w=92 d=92 res=0.62 seed=7 color=grass
  add 1.4 disc 0,0 40.5 4          // wide shelf
  add 4.0 disc 0,0 32 25           // central hill
  noise amp=1.25 freq=0.030 oct=4
  noise amp=0.48 freq=0.092 oct=3 ridged
  scale 0 not disc 0,0 41.5 3.2    // falls to zero at the rim
  flatten auto disc 0,2 15 7       // temple plateau
  clip disc 0,0 42 0
  skirt -4.6
  tint sand below 0.30
  tint rock slope 34 90
```

| Layer | Effect |
| --- | --- |
| `add <h> <mask>` | Adds height. With a soft-edged disc, **the weight is the hill's profile** |
| `noise amp= freq= oct= gain= lac= damp= ridge= warp= warpfreq= [ridged\|eroded] <mask>` | Adds fractal noise, centred at zero |
| `scale <f> <mask>` | Multiplies the accumulated height. With factor 0 it is the falloff that takes the rim to sea level |
| `flatten <h>\|auto <mask>` | Plateau. `auto` measures the elevation already there at the centre |
| `terrace <step>` | Cuts the height into steps |
| `erode droplets= seed= steps= radius= rate= deposit= maxcut= ...` | **Hydraulic erosion.** From here down the terrain is a grid |
| `clip <mask>` | A cell with weight below one half is discarded |
| `skirt <h>` | A vertical wall from the clipped edge down to that height |
| `tint <colour> [below h] [above h] [slope a b] [where <mask>]` | A colour rule; they apply in order, last match wins |

### The three noise shapes

| Word | What it gives |
| --- | --- |
| (none) | plain fBm: round, isotropic hills |
| `ridged` | Ridges, with detail concentrated on them (`ridge=` controls how much) |
| `eroded` | fBm damped by its own slope: clean ridge, smooth hillside |

`warp=` distorts the sampling point with another noise. A pure-fBm hill has no
direction and reads as a crumpled blanket; warped, the ridge twists.

**`eroded` is not erosion.** It is a function of (x,z) that imitates the visual
result. It moves no material, carves no valley with a floor, and has no river.
Its output range is narrower than plain fBm's, so `amp` has to be larger.

### `erode`: the layer that changes the regime

Everything else is a pure function of (x,z) — you can ask the height of any
point at any time. Erosion is not: it **moves material**, and where that
material stops depends on the path the water took. When it enters, the terrain
starts being computed on a grid, and the normal comes from the grid instead of
from the analytic derivative.

```gbx
  erode droplets=34000 seed=3 steps=38 radius=3 rate=0.11 deposit=0.25 maxcut=0.10
```

Droplets run **in sequence**, each reading what the previous one wrote. In
parallel the result would depend on arrival order, and a terrain that changes
on every run is no use to a content-addressed cache.

The height is **normalized to [0,1] before eroding**. The classic parameters
assume that; in metres, with a half-metre cell, the slope per cell is a hundred
times larger than expected, capacity explodes, and erosion carves stalactites.

`maxcut` clamps how far a point may drop, as a fraction of the relief. The
report carries `clamped_fraction`: past a few percent, the clamp has stopped
being a safety net and become the terrain's shape.

**Erosion needs relief to work with.** On a six-metre island it basically
flattens; what it gives — drainage channels, divides, sediment at the foot of a
slope — only shows up where there is a mountain. See `models/montanha.gbx`.

**`flatten auto` exists because absolute height does not work.** Whoever puts a
temple on a hill does not know the hill's elevation by heart — it comes from
the noise and changes with the seed. Writing a number there produces a crater
when the guess is low.

### Masks are not regions

| Shape | Written as |
| --- | --- |
| everything | `all` |
| disc | `disc x,z radius soft` |
| ring | `ring x,z inner outer soft` |
| rectangle | `rect x0,z0 x1,z1 soft` |

With `not`, `and`, `or`; `or` binds more weakly than `and`.

A **region** answers yes or no; a **mask** answers how much, from 0 to 1. For
terrain that is the difference between a plateau and a step: flattening the
ground under a temple with a binary test creates a vertical wall at the
circle's border. That is why `soft` is required on every shape — making it
optional would invite forgetting it exactly where it matters.

**What a height field does not do:** caves, arches, overhangs. It is a function
of (x,z), and saying so is better than finding out later.

## Composed parts and scattering

`.gbx` has no loops, and a world has three hundred trees. Writing three hundred
`copy` lines would give a file nobody reads or edits, and would hide the fact
that the engine did not know how to populate a surface.

| Instruction | Effect |
| --- | --- |
| `prop <name>` | Opens a part that **does not enter the model**: it exists only to be scattered |
| `prop <name> from a b c` | The same, joining already-written parts into a composed piece |
| `group <name> from a b c` | Joins parts into one, and this one **does** enter the model |
| `scatter <name> from <piece> on <target>` | Opens a scattering block |
| `place <name> from <piece> on <target>` | The same block, with points chosen by hand (`at x,z [yaw]`) |

A tree is a trunk plus a canopy, and `part` begins with **one** primitive —
that is why the composed piece exists. Scattering takes a node, not a list.

```gbx
prop pine_trunk
  cylinder r=0.17 h=1.1 seg=6 color=trunk
  move 0 0.55 0
prop pine_canopy
  cone r=1.45 h=1.9 seg=7 color=pine
  move 0 1.75 0
prop pine from pine_trunk pine_canopy

scatter forest from pine on island
  count 78
  seed 11
  spacing 3.3
  size 0.62 1.05
  sink 0.10
  slope 28
  tilt 4
  area cylinder y 0,0,0 38 and not cylinder y 0,0,0 10
```

| Parameter | Default | Effect |
| --- | --- | --- |
| `count` | 50 | How many copies you want. The report says how many fit |
| `seed` | 1 | Same seed, same world, always |
| `spacing` | 0 | Minimum distance between centres, in metres |
| `size a b` | 1 1 | Scale range per copy |
| `yaw` | on | Random rotation around Y |
| `sink` | 0 | How far to sink the piece, so the base does not float |
| `slope` | 90 | Maximum ground slope that accepts the piece, in degrees |
| `tilt` | 0 | Random tilt of the piece, in degrees |
| `area` | everything | A clip, tested at the point where the piece **landed** |
| `at x,z [yaw]` | — | A chosen point. One line per point; with them there is no sampling |

On terrain with relief, `place` is not a convenience: the elevation comes from
the noise and changes with the seed, so writing a temple's height by hand is a
number that stops being true at the first adjustment.

Every copy is **landed by a vertical ray** on the target and inherits the
ground's height and slope from there — which is why the input is two meshes and
not a list of coordinates.

**What it does not do, and the report does not hide:** it does not stop two
pieces from crossing (it only keeps distance between CENTRES), it does not know
what a path is (if you want trees off the trail, clip the area), and two
different scatters cannot see each other. And it throws darts: asking for 120
pines with a 3.3 m minimum spacing in an area that holds 80 yields 80. The
report carries `asked`, `placed` and `complete` for each one — asking for what
does not fit and having the engine stay quiet would be the defect.

## `sweep` blocks: sweeping a profile along a path

Sweeping is how you make rope, pipe, trunk, handrail, rail and tentacle: a flat
shape travels along a curve and leaves a skin behind it.

```gbx
sweep rope color=fibre
  profile circle 0.03 8
  at 0,0,0
  at 0.4,0.9,0.2
  at 1.1,1.2,-0.3
  smooth 12
  scale 1 0.6
  twist 180
  caps true
```

`at` adds a path point; `smooth n` interpolates between them with a centripetal
Catmull-Rom, the variant that does not loop on a tight curve. `profile` accepts
`circle`, `polygon`, `star` and `ribbon`, and its parameters are **positional**:
`circle <radius> <sides>`. `scale a b` tapers from start to end, `twist` rotates
the profile along the path, `close` closes the path into a ring.

The frame is parallel-transported point by point, not recomputed by a cross
product with a fixed axis: a path that rises vertically has no degenerate
frame, and the profile does not snap halfway along the curve.

`loft` stitches different profiles instead of repeating one, which is for a
section that changes shape, not only size.

## `plant` blocks: a grammar that becomes branches

An L-system rewrites a word repeatedly and a 3D turtle walks over the result.
It is the cheap way to have a tree that is not the same tree.

```gbx
plant tree seed=4 color=bark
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
  leaf 0.13 color=green shape=blade
  sides 7
```

`F` walks drawing, `+ - & ^ \ /` rotate, `[` and `]` push and pop the position,
`!` thins, `<` and `>` shorten and lengthen, `L` drops a leaf.

`shape=blade` makes a tapering strip instead of the default crossed quads. The
cross is fine for a full canopy where an individual leaf is not read — only the
mass is; a needle, a grass blade and a palm frond need the tip.

Two things worth knowing:

- `rule A -> X | Y` picks between alternatives by seed, and that is what makes
  two trees from the same grammar differ.
- There is a symbol ceiling. A grammar that grows exponentially exhausts memory
  before it exhausts patience, and the report says when the ceiling cut in — a
  suspiciously small branch count is almost always this.

Beware the trunk rule: `F -> FF[...]` doubles the **trunk** at every iteration,
and five iterations give a seven-metre pole. What should grow is the tip, not
the path to it.

## `cloth` blocks: cloth by simulation

Cloth is simulated with Verlet integration and constraint relaxation, and the
result is **baked**: a still mesh comes out. Cloth that moves in a game is
something else, and the engine does not promise it.

```gbx
cloth flag w=1.1 d=0.8 nx=26 nz=20 seed=3 color=fabric
  upright
  pin -x
  height 2.9
  wind 9,0,5
  gust 0.5
  steps 420
  relax 32
```

- `pin` chooses what is held: `-x`, `+x`, `-z`, `+z`, `corners-x`,
  `corners-z`, `gathered:n` or `none`.
- `upright` makes the cloth be born **standing**, in the XY plane. Lying down,
  pinning an edge gives a tablecloth or a washing-line flag; a curtain, a
  banner and a cape need to be born vertical, because the fold of a hanging
  cloth is a different fold. Rotating the result afterwards does not fix it: it
  would give a lying cloth turned on its side.
- `gather` compresses the pinned edge. It is what makes a pleat exist: a
  curtain only has pleats because the fabric is wider than the rail. With
  `gather 0.72`, 28% of the cloth is left over to fold.
- `wind` is **air velocity in m/s**, not acceleration: 5 is a breeze, 15 is a
  gale. Air pushes what is still relative to it and lets go of what already
  keeps up, and it always resists — without air the cloth would fall like a
  stone.
- `sphere c r` adds an obstacle, `floor y` adds a floor, and `friction` is what
  holds the cloth on top of the obstacle instead of letting it slide all the
  way to the ground.

### How to read the cloth report

The manifest carries, per cloth:

| field | what it says |
| --- | --- |
| `stretch_p99` | 99th-percentile structural stretch — **this is the number** |
| `max_stretch` | the worst structural edge |
| `max_shear`, `max_bend` | diagonals and bending, kept apart |
| `clamped_steps` | steps where the displacement ceiling acted |
| `settled` | whether the cloth stopped moving |

Above roughly 10% of `stretch_p99` the fabric is too elastic and looks like
rubber. The **maximum** can pass that without the cloth being wrong: gathering
is compressing, and compressed fabric buckles, which concentrates tension on a
few edges. A cloth with fifteen hundred edges and one stretched 40% in a pleat
is fine; judging it by the maximum would be judging it by one edge.

A high `clamped_steps` means the forces are large for the spacing, and the
result is what the ceiling let through, not what the physics would say.

### Geometry matters more than the parameter

A flag pinned at two corners curls and droops, however much you fiddle with
`relax`, `stiffness` and `damping` — that took four rounds of tuning before
anyone measured. Pinned along the whole hoist, the edge next to the pole, the
same cloth went from 8.4% to 3.2% of `stretch_p99`. When a number does not
improve with a parameter, what is wrong is usually the assembly.

## `tiles` blocks: a modular kit by sockets

The author does not write the map. They write the SOCKETS — who may sit next to
whom — and the grid deduces the rest by wave function collapse. Changing the
seed gives another map without a single rule changing.

```gbx
prop slab
  cube w=1.96 d=1.96 h=0.2 color=stone
  move 0 0.1 0

tiles ruin w=16 d=16 cell=2 seed=9 attempts=60
  tile empty  empty       sockets=f,f,f,f weight=0.5
  tile floor  from slab   sockets=a,a,a,a weight=5
  tile wall   from wall   sockets=p,p,f,a weight=2.4
  tile corner from corner sockets=f,p,f,p weight=1.6
  edge solid
  fix 8,8 tower
```

The four sockets go in the order **-x, +x, -z, +z**. Two tiles touch when the
socket one shows in a direction matches what the other shows in the opposite
direction.

- Equal names match: `a` with `a`.
- `x>` matches `x<` and never itself. That is the DIRECTIONAL socket, for a
  tile with a front and a back — without it two steps would face each other.
- `tile <name> empty` is a tile with no geometry. Open space is a tile like any
  other, with sockets and a weight; without it the kit would fill everything
  with wall.
- `rotate=false` is for a tile that has a front. A throne facing the wall is
  worse than one throne fewer.
- `edge <tile>` closes the outer ring. Without it the border has sockets open
  to nothing and the grid picks whatever it likes there.

The tile must be a `prop`, not a `part`: a `prop` does not enter the model on
its own. With `part`, the whole kit would appear stacked at the origin, on top
of the map.

And every tile must fit in its cell. One that spills invades its neighbour, and
then the socket stops being true — the engine has no way to know.

### A socket that lies does not raise an error, it gives an empty map

The first version of the ruin declared `a` (open) on the side where the wall
is. The solver obeyed: it delivered a map of nothing but solid blocks, with
zero walls and zero floors. Valid, solved on the first attempt, and useless.

That is why the report counts usage per tile. A tile with zero in `usage` is
the first thing to look at — it is not in the map because nothing matches it.

| field | what it says |
| --- | --- |
| `variants` | tiles × distinct rotations: what the grid actually chooses from |
| `attempts` | attempts spent; one is expected |
| `contradictions` | how many painted themselves into a corner — many means tight sockets, not bad luck |
| `collapsed` / `propagated` | drawn at random against deduced by the rules |
| `usage` | how many times each tile was placed |

A high `propagated` is a sign of a well-constrained kit: the rules are doing
the work.

## `city` blocks: a city by recursive subdivision

No street is written. The whole plot is cut in half by an avenue, each half is
cut again, and so on until the piece becomes a block. Each block becomes lots,
each lot becomes a building set back from the boundary.

```gbx
city downtown w=320 d=320 seed=12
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

The street hierarchy comes out of the method, not out of a parameter: the first
cut crosses everything and is therefore an avenue; the last one only separates
two houses and is therefore an alley. A grid of identical streets looks like a
chessboard, and no amount of noise fixes that — what is missing there is order,
not disorder.

- `downtown` is how much the centre grows. One is a flat city. The boost
  applies over a PLATEAU in the middle, not at a point: a smooth falloff from
  the origin would make the full boost apply to a single lot, and the result
  would be a flat city with one tall building lost in the middle.
- `landmark` is the fraction of buildings that stand out, and it only happens
  where things are already tall. A forty-storey tower in a suburb is not a
  landmark, it is an error.
- `empty` leaves lots with no building: a square, a yard, a vacant plot.
- `floors a b` is the storey range at the EDGE; the centre multiplies it.

### What this generator does not do

Terrain, contours, rivers, designed squares, diagonal streets, roundabouts.
Everything is axis-aligned: it is a city of the plains on an orthogonal grid.
The report does not pretend otherwise, and `city` is not the block for a
medieval town of crooked streets.

| field | what it says |
| --- | --- |
| `coverage` | fraction of the plot with a building footprint |
| `too_small` | lots the setback swallowed |
| `empty_lots` | sampled voids plus the swallowed ones |
| `tallest`, `mean_height` | the skyline in two numbers |

`coverage` between 0.2 and 0.4 is a city. Far below is a suburb; far above is a
solid mass with no streets. A high `too_small` is not a city with squares: it
is a `setback` too large for the `lot_max`.

## `texture` blocks: authored drawing on the atlas

Vertex colour does not draw an eyebrow. For a two-millimetre line on an
eighteen-centimetre face you would need a mesh dense enough to hold the border
— and then the budget is gone on painting a stroke.

```gbx
texture skin_atlas res=768 padding=5
  decal eye_L  at=-0.034,1.632,0.078 dir=-0.25,0.05,1 size=0.030,0.022 color=white
  decal iris_L at=-0.032,1.630,0.082 dir=-0.25,0.05,1 size=0.014,0.016 color=green soft=0.2
  decal brow_L at=-0.035,1.654,0.076 dir=-0.25,0.15,1 size=0.034,0.008 rot=7 shape=rect round=0.8 color=hair
  decal mouth  at=0,1.580,0.084 dir=0,-0.15,1 size=0.040,0.009 shape=rect round=1 color=lip
```

### A decal is said in metres, in world space

This is the decision that defines the block. After unwrapping, a head's UV is a
patchwork with no obvious relation to the face: asking the author to write
"black ellipse at u=0.37 v=0.62" is asking them to read the atlas and guess —
and changing the unwrap would slide the whole face.

Every texel of the atlas already knows its world position and normal. The decal
is tested against the world and painted into the atlas. **The author never
touches a texture coordinate, and re-unwrapping moves nothing.**

| parameter | what it does |
| --- | --- |
| `at=x,y,z` | centre, in metres |
| `dir=x,y,z` | the normal the surface must have there |
| `size=w,h` | width and height, in metres |
| `shape=` | `ellipse`, `rect` (with `round`) or `ring` (with `inner`) |
| `rot=` | rotation around `dir`, in degrees |
| `soft=` | soft edge, 0 to 1 |
| `facing=` | minimum cosine between the texel normal and `dir` |
| `depth=` | half-thickness of the projection box, in metres |

`facing` and `depth` are the two brakes on sticker projection. Without the
first, the eye also appears **on the back of the head**, because the back of
the head is inside the box. The second exists because `facing` alone does not
stop a second parallel surface behind — a lock of hair — from receiving the
same drawing.

### Vertex colour is still the background

The texture does not replace the colour work already done: the atlas starts as
the baked vertex colour, and the decals go on top. What the texture adds is
only what vertex colour cannot — detail smaller than a triangle.

The texture belongs to the **model**, not to a part: a character has one atlas,
not one per part. The PNG comes out next to the model and also goes **inside**
the GLB, as a `bufferView` and an `image`; a loose file alongside arrives
broken at half of its destinations.

### A decal with zero texels missed the target

```json
"missed": ["eye_R"]
```

This is the signal that matters, and it is the same as the modular kit's: zero
is not "a little", it is "missed". Either the point is inside the mesh, or
`dir` points the wrong way, or the part has no UV there. **None of those raises
an error on its own** — the build finishes, the texture comes out, and the face
simply has no eye.

The report also carries the atlas coverage and the unwrap's maximum stretch,
because a well-placed decal on a badly unwrapped atlas comes out stretched and
the decal looks like the culprit.

### Looking is part of making

`gbxmesh render` rebuilds the texture and samples it in the preview. It is
expensive — unwrapping and baking on every image — but a preview that does not
show the face is no use for review, and a feature the engine itself cannot see
is a feature nobody reviews.

## `body` blocks: a parametric humanoid

The engine already knew how to make a body out of a distance field, and the
result deforms badly. Dual contouring delivers an **isotropic** mesh:
same-sized triangles everywhere, with no relation to where the body bends. An
elbow needs rings around the arm — and that is not a tweak to dual contouring,
it is a different thing.

```gbx
body guard hidden h=1.92 sides=12
  shoulders 1.22
  chest 1.18
  waist 1.06
  arm 1.2
  sleeve 0.3
  shirt #3B5E8C
  trousers #2B3242
  skin #D9A87C
place g1 from guard on ground
  at -2.9,0 0
```

All widths are **multipliers**, not metres: `chest 1.2` means "a chest twenty
percent wider than normal for this height". That way the same sheet serves a
child and a giant, and a cast does not lose its coherence when someone changes
height.

The block also registers the **skeleton** that matches the proportions, under
the same name — `rig guard` works directly. A parametric body without a
skeleton would force the author to hand-write one that already exists.

### The mesh is built on the bones

The limbs follow the skeleton, not a table of their own. The first version had
both: the mesh came out in an A pose and the skeleton in a T pose. Nothing
complained — the model opened, the render looked fine — and skinning would have
bound the arm to a bone passing thirty degrees away from it. **Two sources for
the same truth is one too many.**

### What it is not

Arm and torso are separate parts that interpenetrate at the shoulder, as in a
low-count figure. For continuous skin — a shoulder that creases, a closed
armpit — the road is a different one, and this block does not pretend
otherwise.

### What the loop topology bought, measured

| pose | inverted out of 888 |
| --- | --- |
| elbow up to 70° | 0 |
| knee up to 70° | 0 |
| elbow 85° | 5 |
| knee 100° | 30 |
| elbow 85° + shoulder 40° | 36 |

And zero orphans, zero leakage between limbs — with no tuning at all. The
distance-field body needed three corrections in a row to get near that.

### A textbook rule that did not apply

"More rings at the bend" is the standard advice. I followed it: two rings
flanking the elbow, first at a fraction of the bone and then at the radius
distance. Measured against the five-ring version, with the same weights:

| pose | five rings | seven rings |
| --- | --- | --- |
| elbow 85° | **5** | 10 |
| knee 100° | **30** | 36 |
| elbow 85° + shoulder | **36** | 45 |

The extra rings made everything **worse**, and cost a hundred and ninety-two
triangles. Linear blending collapses in a band around the joint, and one more
ring inside that band is just more surface to fold onto itself.

### `morph`: deformation targets in glTF

```gbx
body figure h=1.78 sides=14
  shoulders 1.04
  morph strong    shoulders=1.4 chest=1.32 arm=1.35
  morph thin      chest=0.78 waist=0.68 arm=0.74
  morph cartoon   head=1.9 arm=0.8 leg=0.78
```

Each `morph` is the same sheet with a few values changed. What goes into the
glTF is **not one mesh per variant**: it is the difference between each one and
the base, vertex by vertex, as the primitive's `targets`, with the names in
`extras.targetNames` and the initial weights at zero — the model opens in the
base shape.

This only works because the body's vertex order depends on the counts and never
on the measurements. Two bodies of opposite sizes have the same mesh, point for
point, and that property is what turns "another sheet" into "a morph target".

**The exporter's welding is off when there are morphs**, for the same reason as
with skin: the delta is per vertex in mesh order, and welding would reorder the
list underneath it.

And there is a guard before any delta is computed: the engine rebuilds the base
body and checks, vertex by vertex, that it is the exported mesh. If some
operation after the `body` touched it — a budget, another weld, anything that
changes the count — the morphs are **discarded and the manifest says why**. One
morph missing is an annoyance; a wrong morph raises an error nowhere: the model
opens and the character writhes.

Only one body in the model can have morphs, because glTF ties the targets to a
mesh.

To look: `gbxmesh render model.gbx --morph strong@1 --morph thin@0.3`. The
preview sums the deltas by weight, which is what an engine does — rebuilding
the variant directly would give a prettier image and test something else.

### The report

| field | what it says |
| --- | --- |
| `asked_height` / `measured_height` | what was asked and what the mesh measures |
| `heads_tall` | 7.5 is a realistic adult; 5 is heroic; 3 is a caricature |
| `shoulder_span` | shoulder to shoulder |

`measured_height` is kept separate on purpose: shoes and hair add to it, and a
body asked to be 1.80 that measures 1.84 is not an error, but it is not what
the author wrote either.

### `gbxmesh fit`: fitting the body against silhouettes

```sh
gbxmesh fit --image front=ref/front.png --image right=ref/profile.png \
            --height 1.78 --source "own photo, 2026" --out body.gbx
```

The engine generates a body, draws its silhouette in the same views as the
references, measures the overlap and changes one number at a time. **It is not
shape inference from a photo**: there is no trained model anywhere. It is a
search.

The output is a `body` block ready to paste — what the author maintains from
then on is text, not a binary.

#### Two things the ground-truth test revealed

The only honest way to test a fit without photos is to generate the target with
the engine itself, because then ground truth exists. I did that.

**First:** the overlap does not reach 1 even with the right model. The target
scored **0.959** against its own silhouette — the reference goes through mask
extraction and registration, and that costs a few hundredths. The fit reached
**0.954**, five thousandths from what is attainable. Read the overlap against
that ceiling, not against 1.

**Second, and more important:** an optimal overlap **does not mean the
parameters are right**. In the same test, `shoulders` and `chest` ended up 0.2
away from ground truth with a practically perfect silhouette. With the arm in a
T pose covering the shoulder, the difference those two make to the silhouette
is smaller than the registration noise. The two bodies are visually the same;
the numbers are not.

What this command delivers is **a body that covers the references**. That is a
different thing, and it is worth saying which of the two you need.

#### The report

| field | what it says |
| --- | --- |
| `views` | IoU, missing and excess per view |
| `sensitivity` | how much the score worsens when each parameter moves |
| `not_identified` | parameters that barely change the silhouette |

`sensitivity` exists because ten numbers with three decimals all look equally
precise, and they are not. It is what separated two diagnoses that looked the
same: when shoulders and chest were off, the obvious explanation would be "the
silhouette does not distinguish them" — but their sensitivity was high. So it
was not a flat valley, it was a local optimum, and the fix was in the search.
(Insisting on the same step while it is winning, instead of shrinking on every
round.)

## Reuse

| Instruction | Effect |
| --- | --- |
| `copy <part> as <new>` | Reuses **the same node** as the original part; the graph deduplicates, so a hundred copies evaluate once |
| `mirror <part> as <new> [axis]` | Mirrors the part (default `x`) |

Both open a block: the following lines modify the new part.

## Skeleton, weights and animation

A rigid hierarchy with `pivot` is enough for a robot arm: each whole part
rotates around a point. It is no use for a creature — at a rigid elbow the mesh
opens a gap, and no pivot adjustment closes it. Skinning binds each **vertex**
to several bones with weights, and the elbow bends because the vertices near it
are pulled from both sides.

```gbx
skeleton bones
  joint root  0,0.115,0   0,0.210,0
  joint torso 0,0.210,0   0,0.300,0   root
  joint head  0,0.300,0   0,0.360,0   torso

rig bones influences=4 falloff=4.5 smooth=1
rigid eye_L head

clip wave
  frame 0.0
    head 0,0,0
  frame 0.6
    head 0,0,12
```

| Instruction | Effect |
| --- | --- |
| `skeleton <name> [humanoid=<height>] [naming=unity\|rigify\|mixamo]` | Opens the block. With `humanoid=`, it comes ready |
| `joint <name> <head> <tip> [<parent>]` | One bone. The parent must be declared **before** |
| `rig <skeleton> influences= falloff= reach= sight= smooth= self=` | Computes the weights over the final mesh |
| `rigid <part> <bone>` | A part that does not deform: it follows one bone whole |
| `clip <name>` + `frame <t>` + `<bone> x,y,z` | Animation, in Euler degrees |

```sh
gbxmesh render models/faisca.gbx -o out/pose.png --pose wave@1.0
```

### Bone naming convention

A bone's name is not decoration: it is what makes a character drop into an
existing rig without anyone renaming anything.

```gbx
skeleton bones humanoid=1.8 naming=rigify
```

| | hips | chest | arm | forearm | toe |
| --- | --- | --- | --- | --- | --- |
| `unity` | `Hips` | `Chest` | `LeftUpperArm` | `LeftLowerArm` | `LeftToes` |
| `rigify` | `spine` | `spine.003` | `upper_arm.L` | `forearm.L` | `toe.L` |
| `mixamo` | `mixamorig:Hips` | `mixamorig:Spine1` | `mixamorig:LeftArm` | `mixamorig:LeftForeArm` | `mixamorig:LeftToeBase` |

The same geometry in all three; only the names change. 21 bones, T pose, `.L`
on positive X — the left of someone facing +Z.

Rigify's metarig spine chain has **seven** bones and ours has five. The names
emitted are the semantically right ones, not the contiguous ones: `spine`,
`spine.001`, `spine.003`, `spine.004`, `spine.006`. Skipping `.002` and `.005`
looks odd and is what makes retargeting land — a subset of a rig retargets, a
bone in the wrong place does not.

**Not verified in the engines.** The names come from each one's documentation;
none of the three exists on this machine to check against.

**A bone's tip is not decoration.** The weights come from the distance to the
head–tip SEGMENT; measuring to the point would make the whole forearm be pulled
by the elbow and leave the wrist with no owner.

**The line of sight is OFF by default, and that was measured.** The idea is
right — by distance alone the chest receives weight from an arm held against
it. The problem is the test: knowing whether the path stays inside the flesh
requires knowing whether a point is inside the mesh, and that can only be
answered with closed volumes that do not overlap. A real character is not that:
Faísca has a body and a tail interpenetrating, plus a loose eye and mouth. The
answer turns into noise and the mesh turns inside out — **415 inverted
triangles with the test on against 21 with it off**, in the same pose. Use
`sight=true` for a mesh that is a single closed volume.

Without it, what holds the leakage back is `ratio`: a bone three times farther
than the nearest one has no influence. On a small creature's two ears, the
opposite ear is within reach with a clean path through the head, the two rotate
in opposite directions, and the silhouette comes out jagged.

```sh
gbxmesh rig models/faisca.gbx --pose wave@1.0
```

**Choose the parameters by MEASUREMENT, not by eye.** The `rig` command says
how many triangles turn inside out, how many distort, where they are and how
much weight leaks between limbs. Tuning by looking at the render found the big
defect and hid the small one for four rounds; the measurement found the cause
in one.

**`smooth` exists because visibility is binary.** It switches on and off from
one vertex to the next, the weight field becomes discontinuous, and a
discontinuous field TEARS the mesh when posed — a gap that only appears in the
pose and looks like a geometry defect. One pass closes it. More than that
softens the part, and on a coarse mesh it gets as far as making the shoulder
follow the hand.

**The bind pose is translation only**, so rotating a bone rotates around its
head. The price is that there is no bone roll.

**What was not verified:** this phase's gate says "opening in Unity, Godot and
Blender with no manual adjustment", and none of the three exists on this
machine. What was verified is the structure and the BYTES of the glTF: `skins`,
`JOINTS_0`, `WEIGHTS_0`, `inverseBindMatrices`, `animations`, weights summing
to one, bone indices in range and normalized quaternions.

## Budget, levels of detail and collision

```gbx
part ball
  sphere r=0.5 seg=48 rings=24
  budget 400           // this part's budget

model budget 24000     // the whole model's budget, divided among the parts
lod 8000 3000 1000     // levels, most expensive to cheapest
collision auto         // hull | boxes | auto
```

| Instruction | Effect |
| --- | --- |
| `budget <n> [crease=45]` | Decimates the part down to `n` triangles |
| `model budget <n>` | Decimates the whole, splitting `n` among the parts by each one's count |
| `lod <n> <n> ...` | Levels of detail. **Absolute** budgets, in decreasing order |
| `collision hull\|boxes\|auto` | A collision proxy |

**LOD budgets are written numbers, not fractions.** A fraction would require
evaluating the graph to know the final budget, and a number the author did not
write is a number they do not control.

Each level and the collider are **named outputs of the same graph** (`lod1`,
`lod2`, `collision`), so they go through the content-addressed cache like any
other node, and each level is decimated from the original — never in a cascade,
which would accumulate the error of the levels above.

Nothing is reduced silently: the `build` report carries the requested budget,
the result per part, how many collapses were refused and why, and each level's
deviation measured in metres.

### About `collision auto`

It compares a convex hull against per-part boxes and picks **the one with less
inflation** — how much larger the proxy is than the mesh. On a standing figure
the hull inflates about 2.5× and a single box 6×; the old threshold rule chose
the box.

The hull is scaled outward by the factor that **proves** coverage: if every face
plane is at least `r` from the centroid and no vertex was more than `e` outside,
scaling by `1 + e/r` moves every plane outward by at least `e`. A collider
smaller than the object lets things pass through, and that defect only shows up
in the game.

**Approximate convex decomposition does not exist here.** That is what would
turn a concave shape into a handful of tight convex pieces; the reference
algorithm is V-HACD and it is a phase's worth of work. For a concave shape the
report says `tight: false`, and that is information, not an excuse.

## Final operations

`model <modifier>` applies to the assembled whole, not to a part:

```gbx
model standing
model weld
```

## Image reference

Not part of the language: it is a separate command, because an image enters as
a **critique** of the written model, not as a source of geometry.

```sh
gbxmesh ref inspect --image front=ref/front.png --image left=ref/side.png \
    --height 1.72 --source "my photo, CC0" -o out/masks.png
gbxmesh ref critic  --image front=ref/front.png --height 1.72 \
    --source "my photo, CC0" models/criatura.gbx -o out/critique.png
gbxmesh ref palette --image front=ref/front.png --height 1.72 --source "..."
gbxmesh ref hull    --image front=ref/front.png --image left=ref/side.png \
    --height 1.72 --source "..." -o out/envelope.glb
```

`--height` and `--source` are **required**: a silhouette has no scale, and a
reference image has an owner. Each file's SHA-256 goes into the record.

This is **not image-to-3D**: no step uses a trained model. The visual hull is an
**envelope** for blockout — a silhouette cannot see concavity, and axial views
leave the diagonals unconstrained. The report measures how much each view
actually constrained.

## UV and texture

Also a separate command: unwrapping is an output stage, not something the model
declares.

```sh
gbxmesh uv models/criatura.gbx --out out/uv --size 1024
```

It produces the mesh with UVs (`.uv.glb`) and the baked maps — albedo, ambient
occlusion and curvature — with dilated borders, plus the report: stretch,
overlap, texel density and atlas occupancy.

**Distortion is a theorem, not a defect.** A curved surface has no
distortion-free unwrap; what the engine does is choose where it falls (by
segmenting into charts) and measure the result. And overlap is not promised to
be zero, because the conformal method does not guarantee injectivity: there is
a declared limit (`--max-overlap`), and the engine tightens the charts and
tries again until it fits.

## Commands

```sh
gbxmesh build models/mascote.gbx --out out --formats glb,obj
gbxmesh inspect models/mascote.gbx
gbxmesh verify models/criatura.gbx          # compares the fast mesher against the reference
gbxmesh graph models/mascote.gbx -o out/mascote.gbxg
gbxmesh cache stats --dir models/.gbxcache
gbxmesh cache clear --dir models/.gbxcache
gbxmesh render models/ilha.gbx -o out/ilha.png --view 22,-34 --zoom 1.5 --outline false
```

`--zoom` moves closer without generating a giant image to throw almost all of
away. `--outline false` turns off the ink outline: it separates part from part
in a thumbnail, but in a big scene every leaf gains a border and it turns into
noise.

`build` and `inspect` print a JSON report with measurements, topology, the
`expect` contract, the graph's cost and bytes per triangle for each artifact.
The cache lives in `.gbxcache` next to the model; `--no-cache` turns off the
disk one.
