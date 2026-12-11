# External validation

*Original in Portuguese: [`validacao-externa.pt-BR.md`](validacao-externa.pt-BR.md).*

The engine's report describes **what it wrote**, not what the other side read.
An importer silently accepts a great deal of incomplete work, and no amount of
our own testing covers that gap. This document records what was verified by an
outside tool, when, and what remains unverified.

## How to repeat it

```sh
blender --background --python tools/inspecionar_glb.py -- \
  out/val/report.json out/val/faisca.glb out/val/morfos.glb
```

The script writes its report to a **file**, not to standard output: Blender
writes its own log there, interleaved, and separating the two afterwards fails
in interesting ways.

## What it checks, and why

It is not "the file opens". It is whether what the engine promised is there
**and works**:

- A bone with the declared name, and no vertex without weight. An unweighted
  vertex does not deform: it stays put while the rest of the body moves, and
  nobody sees that in a successful import.
- The animation applied at a middle frame, measuring **how far the mesh moved**.
  A channel that exists and does not move is a dead channel, and the channel
  count alone does not tell the two apart.
- Each morph target at full weight, one at a time, measuring the displacement.
- The texture bound to the material, with the image's size.

## Result — Blender 5.3.0, 10 December 2026

Four models, imported with no manual adjustment whatsoever.

| file | what was checked | result |
| --- | --- | --- |
| `faisca.glb` | 10 meshes, 13,090 vertices, 26,000 triangles | matches the engine's report |
| | 12 bones, names preserved | `raiz`, `tronco`, `cabeca`, `orelha_L`… |
| | unweighted vertices | **zero** |
| | influences per vertex | 2.935 on average |
| | the `acena` animation, 16 channels, frames 0–36 | **moves the mesh 9.65 cm** |
| `morfos.glb` | 5 targets with the declared names | all present |
| | each one's displacement | 0.074 / 0.050 / 0.086 / 0.269 / 0.188 m |
| `rosto.glb` | texture bound to the material | `pele_atlas`, 768×768 |
| | UV | on all 5 meshes |
| `elenco.glb` | 6 meshes, vertex colour | all of them |

The morph displacements match **to three decimals** what the engine's manifest
declared before exporting (0.074 / 0.05 / 0.086 / 0.269 / 0.188). Two
independent tools arrived at the same number.

## A wrong hypothesis the validation nearly produced

The first version of the script reported **42 unweighted vertices** on the
character — against the engine's `orphans: 0`. It looked like an exporter
defect.

It was not. Blender's importer creates a 42-vertex icosphere as the **bones'
display shape**, hidden, in the `glTF_not_exported` collection. Counting it as
the model's geometry is an instrument error, not a file error. The script now
ignores that collection, and the comment in the code explains why — otherwise
someone removes it six months from now.

The lesson goes beyond this case: an external tool also measures wrongly, and
the first disagreement between two measurements does not say which of the two
is wrong.

## What remains UNVERIFIED

- **Unity and Godot.** Not installed on this machine. Phase 7's gate said
  "opening in Unity, Godot and Blender with no manual adjustment": **one third
  is met**, and the other two were not attempted.
- **Khronos's official glTF-Validator.** Did not run. Blender is a strict
  consumer, but it is not the format's validator: it accepts files that violate
  the specification in places its importer does not use.
- **A running game engine.** Importing is not running. Nothing here says how
  the character behaves in a game.

## The C ABI called from C — 11 December 2026

A test in Rust proves the boundary works from the Rust side, which is the easy
side. What matters is calling from C, with the hand-written header, linking
against the shared library.

```sh
cargo build --release -p gbx-ffi
gcc -O2 -I crates/gbx-ffi/include crates/gbx-ffi/examples/demo.c \
    -L target/release -lgbxmesh_c -o out/tmp/demo
PATH="$PWD/target/release:$PATH" ./out/tmp/demo
```

With gcc 16.2 (MinGW-W64) and the `x86_64-pc-windows-gnu` toolchain:

```
gbxmesh 0.1.0
triangulos: 720
vertices:   475
glb: 23476 bytes, assinatura glTF
png: 21280 bytes
erro esperado: linha 2: a parte `x` precisa começar por uma primitiva; …
ok
```

The C program builds the model, exports GLB, renders a PNG, writes both to disk
and receives a **readable** error message when the source is wrong. The shared
library is 2.8 MB.

There is also a test that compares the symbols `lib.rs` exports against what
the header declares. A hand-written header drifts out of sync silently, and the
symptom — a symbol that does not resolve at link time — shows up far from the
cause.

## Python module and wheel — 11 December 2026

```sh
cargo build --release -p gbx-py
cp target/release/gbxmesh.dll out/py/gbxmesh.pyd      # .so on Linux and macOS
python crates/gbx-py/examples/elenco.py
python tools/empacotar_wheel.py
pip install --no-deps --no-index --target out/wheeltest dist/gbxmesh-0.1.0-*.whl
```

The example generates five bodies varying only numbers, and checks the property
the morph depends on:

```
gbxmesh 0.1.0 — paralelo: True
  guarda       888 tri  altura medida 1.88 m  7.4 cabeças
  corredora    888 tri  altura medida 1.65 m  7.4 cabeças
  contador     888 tri  altura medida 1.71 m  7.4 cabeças
  garoto       888 tri  altura medida 1.33 m  6.2 cabeças
  gigante      888 tri  altura medida 2.17 m  8.5 cabeças

5 corpos, 540 vértices cada — a mesma malha
```

The numbers match the cast built in `.gbx`, which was to be expected: it is the
same core.

The wheel comes out at 835 KB, installs through `pip` with no network and no
dependencies, and the module imported from it builds, exports GLB and renders.
The test installation went to `--target out/wheeltest`, so as not to touch the
machine's Python environment.

**What the wheel does NOT solve:** it serves the platform that built it, and
only that one. Real distribution — Windows, macOS, Linux manylinux, several
architectures — is maturin with a CI matrix, and this repository has no CI at
all. The packager here uses only Python's standard library, on purpose: it
would be strange for the packaging tool to break the promise of installing
nothing.

## Node editor — 11 December 2026

```sh
gbxmesh edit models/natureza.gbx          # opens the browser at 127.0.0.1:8787
```

Checked in a browser with `models/natureza.gbx`: 22 nodes in dependency
columns, with edges, a rendered preview alongside, `14,492 triangles, 8 parts`.
Changing `array line n=7` to `n=3` in the text shrank the tree in the image and
dropped the count to `14,436` — the edit → evaluate → see loop closes.

### Why over the SOURCE and not over the `.gbxg`

The roadmap said "a node editor over the `.gbxg`". Measuring before writing:

| file | what the author wrote | what the graph holds |
| --- | --- | --- |
| `robot.gbx` | 53 lines, **16 blocks** | **38 nodes**, 27 of them `name`/`transform`/`material`/`pivot` |
| `faisca.gbx` | 156 lines, two SDF sculptures | **2 opaque `field` nodes**, each one a ribbon |

The graph is excellent for a machine to evaluate and terrible for a person to
edit: 71% plumbing in one case, and in the other sixty lines of authorship
turned into two boxes with no visible content. An editor over it would show a
**worse** view of the model than the file itself.

So the nodes are the source's top-level blocks, and the edges come from `from`,
`on`, `parent` and `rig`. That also solves the round-trip problem for free: the
source **is** the format, so saving loses nothing.

Node positions stay out of the file on purpose. The graph is
content-addressed: if dragging a card changed the source, it would change the
hash, and the cache would rebuild the whole model because someone moved a box.

## WebAssembly playground — 11 December 2026

```sh
rustup target add wasm32-unknown-unknown
cargo build --release -p gbx-wasm --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/gbxmesh_wasm.wasm playground/gbxmesh.wasm
python -m http.server -d playground 8080
```

Checked in a real tab. The module is **1.08 MB** (413 KB compressed) and the
whole engine runs there: building, rendering and exporting GLB, with no server.

| case | triangles | build | render at 560 px |
| --- | ---: | ---: | ---: |
| the example tree | 124 | 1 ms | 184 ms |
| parametric body | 1,168 | 4 ms | 158 ms |
| 40 m terrain | 12,800 | 8 ms | 280 ms |
| sphere subdivided 5× | 20,480 | 10 ms | 746 ms |
| SDF body | 56,292 | 501 ms | 2,013 ms |

The terrain's GLB: 314 KB in 16 ms, with the right signature.

**A suspicious number worth checking:** the first test gave a 2-triangle
terrain. I ran the same source natively — also 2. So wasm and native agreed,
and what was wrong was my test: `res` in `terrain` is the cell size in metres,
not the cell count. A disagreement between two measurements does not say which
of the two is wrong, and this time it was not the engine.

## A 3D viewer in the playground, and two defects it revealed — 11 December 2026

The viewer reads the GLB the engine exports and draws it in WebGL2, with no
library. It is therefore a **third check on the export**, after Blender and the
C program — and that is how two defects no test was catching turned up.

### 1. Three of the four surfaces discarded half the model

The texture, skeleton, animation and morph pipeline lived **inside the CLI**.
The browser, Python and C called `to_glb` directly on the raw mesh. The result:
in those three, a model with `texture` came out **with no texture and no UV**;
one with `rig` came out with no skeleton; one with `morph` came out with no
targets. With no error. The model built, the file came out, and the face had no
eye.

Four surfaces assembling the same thing by hand is the guarantee that three
fall behind. There is now a `Model::assemble` in `gbx-lang`, and all four call
it.

### 2. Texture and rig could not coexist

UV unwrapping **splits vertices at the seam** — a sphere of 273 becomes 302.
Skinning came before it, so a model with both refused to export:

```
o rig tem pesos para 468 vértices e a malha tem 730
```

Loud, at least. But it meant a textured and animated character did not exist.
In the shared assembly the order is right: unwrap, paint, **then** skin.

Checked on all four surfaces with a model that has both texture and rig:

| surface | triangles | textures | skin | UV |
| --- | ---: | ---: | ---: | --- |
| CLI | 748 | 1 | 1 | yes |
| Python | 29,488 | 1 | — | yes |
| C | 29,488 | 1 | — | yes |
| browser | 26,288 | 1 | — | yes |

### What still does not work together

**Texture and morph.** For the same reason: unwrapping splits vertices and the
delta stops being valid. The guard detects it and **discards the morphs saying
why** — a delta applied to the wrong vertex raises an error nowhere, the model
opens and the character writhes. There is a test pinning that behaviour.
