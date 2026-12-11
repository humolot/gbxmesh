# gbxmesh

**A geometry engine as code.** 3D models described in code, measured in
numbers, exported in a format an engine loads. No GPU required, no browser, no
Python, no Blender.

> Status: **phases 0 through 10, all with a measured gate.** Mesh and export
> foundation, operation graph with content-addressed cache, the `.gbx`
> language, fast meshers (narrow-band distance field and voxel), production
> output (budget, LOD with measured deviation, collision, manifest), **vision**
> (deterministic CPU renderer and an MCP server that returns images),
> reference-image input, UV with baking, terrain with erosion, rig with
> skinning, parametric bodies with morph targets, and four foreign surfaces —
> CLI, C ABI, Python, WebAssembly. The full plan with a numeric gate per phase
> is in [`GBXMESH.md`](GBXMESH.md) (Portuguese).
>
> [Leia em português](README.pt-BR.md).

## Install

You need [Rust](https://rustup.rs) 1.80 or newer; nothing else. No GPU, no
browser, no Python, no Blender.

```sh
git clone https://github.com/humolot/gbxmesh.git
cd gbxmesh
cargo install --locked --path crates/gbxmesh-cli
```

That puts a `gbxmesh` command on your PATH, and **the rest of this README
assumes it**. Roughly a minute of compiling; the engine has few dependencies
on purpose.

To try it without installing anything, run it from the clone instead and read
`gbxmesh` as `cargo run --release -p gbxmesh-cli --` everywhere below:

```sh
cargo run --release -p gbxmesh-cli -- --help
```

To remove it: `cargo uninstall gbxmesh-cli`.

Two extras, each needed only for its own surface:

```sh
rustup target add wasm32-unknown-unknown    # for the browser playground
cargo build --release -p gbx-py             # for the Python module
```

**What does not exist yet:** gbxmesh is not on crates.io, and there are no
prebuilt binaries on the releases page. Building from source is the only way
in today, so everyone needs a Rust toolchain.

## What works today

```sh
gbxmesh build models/mascote.gbx --out out --formats glb,obj
gbxmesh inspect models/torre.gbx
gbxmesh sheet models/criatura.gbx -o out/sheet.png
gbxmesh edit models/natureza.gbx      # node editor
gbxmesh fit --image front=ref/f.png --height 1.78
gbxmesh mcp --workspace . --allow-write
```

A model is a [`.gbx`](docs/gbx-language.md) file: declarative, one instruction
per line, with a numeric contract (`meta expect`) that the report checks and
that makes the process exit with code 1 when it fails.

`build` and `inspect` print JSON: triangles, vertices, parts, size in metres,
area, volume, topology (components, open edges, non-manifold, flipped, Euler),
the measured `expect` contract, graph cost, and bytes per triangle for every
artefact.

## For AI agents

The intended channel is **MCP over stdio**, not the command line:

```sh
gbxmesh mcp --workspace .                  # read-only
gbxmesh mcp --workspace . --allow-write    # lets it write artefacts
```

Sixteen tools. The image ones **return the image** alongside the JSON, with
the approximate token cost declared. `list_api` returns the whole language as
data — that is where an agent starts.

Start with [`llms.txt`](llms.txt) and [`AGENTS.md`](AGENTS.md): what exists,
what does **not** exist, and what does not work together.

## Measurements

On this machine, `--release` binary. `eval` is graph evaluation time;
`recalc` is how many nodes were actually computed — the rest came from cache.

| Model | Tris | Parts | Nodes | GLB | B/tri | cold eval | warm eval |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `cube` | 12 | 1 | 4 | 2.1 KB | 175.0 | 1.47 ms | 1.30 ms |
| `boneco` (voxel) | 504 | 1 | 3 | 39 KB | 80.4 | 8.65 ms | **1.32 ms** |
| `robot` | 2,360 | 7 | 34 | 73 KB | 32.4 | 11.12 ms | **2.57 ms** |
| `torre` | 2,448 | 11 | 46 | 83 KB | 35.5 | 10.27 ms | **2.85 ms** |
| `mascote` | 6,220 | 13 | 44 | 177 KB | 29.8 | 12.22 ms | **3.34 ms** |
| `criatura` (field) | 35,984 | 1 | 5 | 688 KB | 20.1 | 205.80 ms | **4.17 ms** |
| `denso` | 170,568 | 6 | 17 | 3.97 MB | 24.4 | 111.05 ms | **16.81 ms** |

**Phase 0 gate** — at most 4 MB for roughly 100k triangles: a 230² grid gives
105,800 triangles in **2.44 MB**. The baseline this replaces (unindexed mesh,
position+normal+colour in `f32`, 108 B/tri) would be 10.9 MB: **4.47× fewer
bytes**, through indexing, welding, 16-bit indices and four-byte normalized
colour.

**Phase 1 gate** — rebuild after changing one part in at most 100 ms: editing
the column of `denso` and rebuilding costs **26.9 ms** of evaluation, with 3 of
17 nodes coming from disk. `denso` also shows content deduplication: its four
identical spheres are **one** node, and the three repeated inserts show up in
the report as `deduped_inserts: 3`. The cache pays off most in the distance
field: `criatura` drops from 205.80 ms to **4.17 ms**, 49× faster.

**Phase 2 gate** — an organic figure in at most 0.5 s, up to 200k triangles,
and a silhouette IoU of at least 0.98 against the reference mesher.
`gbxmesh verify models/criatura.gbx`, with 31 field instructions at 1.2 cm:

| | triangles | time | field samples |
| --- | ---: | ---: | ---: |
| fast | 35,984 | **155.2 ms** | 296,517 |
| reference (dense grid) | 35,984 | 1,180.0 ms | 3,536,808 |

**7.6× faster**, with **93.8% of blocks pruned** and **10.5× fewer samples**.

The IoU is **1.0**, and it is worth saying why: both meshers produce exactly
the same 35,984 triangles. The fast one is not an approximation of the slow
one — it is the same result with the provably empty regions never sampled. The
IoU harness exists for the phases where that **stops** being true (decimation,
adaptive resolution, reference fitting).

**Phase 3 gate** — per-part budget respected with reported deviation, and a
character's artefacts in at most 12 MB. `criatura` with `model budget 24000`,
`lod 8000 3000 1000` and `collision auto`:

| output | triangles | file | max deviation | relative |
| --- | ---: | ---: | ---: | ---: |
| `model` | 24,000 | 552 KB | — | — |
| `lod1` | 8,000 | 185 KB | **1.29 mm** | 0.075% |
| `lod2` | 3,000 | 71 KB | **2.24 mm** | 0.130% |
| `lod3` | 1,000 | 27 KB | **5.50 mm** | 0.319% |
| `collision` | 866 | 94 KB | hull, inflation 2.59 | — |

**Total: 0.93 MB** against the 12 MB ceiling.

The deviation is a **lower bound on the Hausdorff distance**, by area sampling
in both directions — sampling more points can only raise it. Calling it
"Hausdorff" without that qualifier would be imprecise.

**Phase 4 gate** — an agent completes the method loop **over MCP alone**,
seeing the renders, with the contact sheet at most 1,500 tokens and no browser
dependency. The test `an_agent_completes_the_method_loop_over_mcp_alone` walks
the six steps — discover the API, build, **look**, measure, critique, fix — and
requires `sheet` and `diff` to come back with real image content.

| contact sheet | pixels | tokens |
| --- | ---: | ---: |
| 256 px panels | 1030 × 256 | **352** |
| 320 px panels (default) | 1286 × 320 | **549** |
| 512 px panels | 2054 × 512 | **1403** |

Four `render` calls at 840 px would cost about 3,800 tokens for the same
content, and without the shared scale that makes the panels comparable.

**Phase 5 gate** — silhouette IoU per view, reported registration error, and
mandatory provenance in the audit record. Four synthetic references of
`criatura`, real height declared as 1.7205 m:

| | value |
| --- | --- |
| derived width | 0.9217 m (measured: 0.921) |
| derived depth | 0.2827 m (measured: 0.285) |
| registration error | 0.0 |
| IoU per view, model against its own references | 0.969 to 0.971 |
| IoU of the same model with a thinned torso | **0.907** in the front view |

In that last case the report says where the error is: *missing* 0.086 against
*extra* 0.009, and the note writes itself — "in the `front` view there is more
missing than extra: the model is too thin or too short".

**Phase 6 gate** — UV distortion and overlap within the declared limit, texel
density reported. The 24,000-triangle `criatura`, in a 1024 atlas:

| | value |
| --- | --- |
| charts | 55 |
| stretch | mean **1.01**, max **1.17** |
| overlap | **2 of 275,042 texels** (0.0007%, limit 0.01%) |
| texel density | 373/m, spread **between charts 0.059** |
| atlas occupancy | 0.586 |
| time | unwrap 1.35 s, bake 0.75 s |

Two density spreads, and the difference matters: **between charts** it is
0.059 — scale normalization worked, every chart has the same mean resolution.
**Per triangle** it is 0.82, and that is not a defect: a conformal map
preserves angle and lets scale vary inside the chart. It is the method's
trade-off, not a missing adjustment, and the report keeps the two apart
instead of folding them into one number.

Overlap is not zero because **LSCM does not guarantee injectivity** — a
concave chart can fold onto itself. Promising absolute zero would be false;
the engine tightens the charts and retries, and the limit is declared.

**Phase 7 gate** — an animated character opening in Unity, Godot and Blender
without manual adjustment. **One of the three is done**: Blender 5.3 imports
`faisca.glb` with 12 named bones, **zero unweighted vertices**, 2.935
influences per vertex, and the `acena` action moving the mesh by 9.65 cm.
Unity and Godot are not installed on this machine and were not tried. See
[`docs/external-validation.md`](docs/external-validation.md).

**Phase 8 gate** — deterministic fit in at most 10 s, mean IoU of at least 0.9
across four views. Fitting a body against silhouettes the engine itself
generated: IoU **0.813 → 0.954** in 2.3 s. But the target scores **0.959**
against its own silhouette — the registration pipeline costs a few hundredths
— so the search is within 0.005 of what is attainable. And optimal overlap
does **not** mean correct parameters: `shoulders` and `chest` ended 0.2 off
with a near-perfect silhouette, because with the arm in T-pose covering the
shoulder, the difference those two make is smaller than the registration
noise. What the command delivers is a body that **covers** the references.

**Phase 9 gate** — every generator with an example that passes review.
L-system, WFC, graph-to-city, curves, cloth and erosion each have one in
`models/`.

**Phase 10 gate** — a playground in the browser with no install, and a
morphology library running on the Rust core. Both done and measured: a
**1.08 MB** wasm module (413 KB compressed) builds, renders and exports GLB in
a tab; a 835 KB Python wheel installs with `pip` and generates a cast of
bodies.

| in the browser | triangles | build | render 560 px |
| --- | ---: | ---: | ---: |
| example tree | 124 | 1 ms | 184 ms |
| parametric body | 1,168 | 4 ms | 158 ms |
| terrain 40 m | 12,800 | 8 ms | 280 ms |
| sphere subdivided 5× | 20,480 | 10 ms | 746 ms |
| SDF body | 56,292 | 501 ms | 2,013 ms |

## Conventions

- **Metre**, **Y up**, **front at +Z**.
- A character faces +Z, so its left is **+X**: `.L` parts and bones live at +X.
- **Every primitive is born centred at the origin.** Resting on the ground is
  explicit: `.on_ground()`, `.standing()`, `.centered()`. There is no primitive
  that is born resting and another born centred — that inconsistency is a
  silent error waiting to happen.
- Authoring in `f64`, storage in `f32`. Precision where you compute, memory
  where you store.
- Randomness always with an explicit seed, and by **named stream**:
  `Rng::stream(seed, "arm.L")` always returns the same sequence regardless of
  call order. Inserting a new part in the middle of a model does not shift the
  rest.

## Layout

| Crate | Responsibility |
| --- | --- |
| `gbx-core` | Vector, affine transform, bounding box, PCG64 RNG with named streams, noise, colour, content hash |
| `gbx-mesh` | Indexed mesh with per-vertex attributes, copy-on-write, named parts, on-demand adjacency, welding, primitives, noise displacement, arrays |
| `gbx-graph` | Hash-consed operation graph, regions as data, level-wise parallel evaluation, memory and disk cache |
| `gbx-par` | Swappable parallelism: rayon where there are threads, plain iterators where there are not |
| `gbx-field` | Distance field compiled to a tape, Lipschitz-ball pruning, dual contouring with QEF, silhouette and IoU |
| `gbx-voxel` | Voxel grid, boundary meshing, greedy meshing, field-to-voxel conversion |
| `gbx-terrain` | Layered height field: noise, dome, falloff, plateau, terrace and **hydraulic erosion**; soft-edged masks; colour by height and slope |
| `gbx-curve` | Catmull-Rom curves, sweep and loft with parallel transport |
| `gbx-grammar` | L-system with weighted alternatives and a 3D turtle |
| `gbx-cloth` | Verlet cloth with constraint relaxation, obstacles, friction and gathering |
| `gbx-wfc` | Wave function collapse on a grid: sockets, rotations, weighted entropy |
| `gbx-city` | City by recursive subdivision: street hierarchy, blocks, lots, skyline |
| `gbx-body` | Parametric humanoid body by rings over the skeleton, with loop topology at the joints |
| `gbx-remesh` | QEM decimation with per-part budget, BVH surface deviation, LOD chain, convex hull and collision boxes |
| `gbx-rig` | Humanoid skeleton in three naming conventions (Unity, Rigify, Mixamo), bone-distance weights, CPU posing with a quality metric, glTF skin and animation export |
| `gbx-uv` | Unwrapping: chart segmentation, conformal least-squares parameterization, packing, distortion, overlap and texel density |
| `gbx-bake` | Atlas baking: albedo, ray-traced ambient occlusion, curvature, normal map, reference projection, and 3D-anchored decals |
| `gbx-ref` | Image input: mask with reported confidence, registration by declared height, palette, visual hull and IoU critique, with SHA-256 provenance |
| `gbx-io` | Indexed glTF/GLB with skin, embedded texture and morph targets; OBJ, STL, PLY |
| `gbx-lang` | The `.gbx` language, and the assembly that turns a model into a complete GLB |
| `gbx-mcp` | MCP server over stdio, with tools that return images |
| `gbx-ffi` | C ABI: opaque handles, one free per allocation, panics that do not cross |
| `gbx-py` | Python module over pyo3 |
| `gbx-wasm` | The engine in the browser, raw ABI, no `wasm-bindgen` |
| `gbxmesh-cli` | The command line, the node editor and the silhouette fitter |

## Gallery

Each of these exercises a different path through the engine — and each one
found a real defect, listed in `AGENTS.md`.

| Model | What it exercises | Triangles |
| --- | --- | ---: |
| `faisca.gbx` — electric creature | field-fused body, stepped tail, colour by region, rig with animation | 26,000 |
| `bau.gbx` — open treasure chest | hard-surface, hollow box, half-cylinder lid, curved hardware by shell | 48,000 |
| `corujo.gbx` — owl wizard | soft field with a hard-primitive hat, `lathe` profile | 24,000 |
| `ilha.gbx` — temple island | **a world**: terrain with relief and erosion, 300 scattered plants, buildings landed by ray | 70,000 |
| `pano.gbx` — cloth | flag, drape over a sphere, gathered curtain | 5,254 |
| `ruina.gbx` — modular kit | wave function collapse: the author writes the sockets, not the map | 5,344 |
| `cidade.gbx` — city | recursive subdivision: avenues, blocks, lots, skyline | 16,260 |
| `natureza.gbx` — nature pack | noise displacement, radial arrays, blade leaves | 14,492 |
| `rosto.gbx` — face | authored texture: thirteen decals placed in metres, in world space | 29,488 |
| `elenco.gbx` — a cast | five people from one generator, 888 triangles each | 4,442 |
| `morfos.gbx` — morph targets | one body, five controls, shipped as glTF targets | 1,028 |

```sh
gbxmesh build models/bau.gbx --out out/gallery --formats glb,obj
gbxmesh sheet models/corujo.gbx -o out/corujo.png --size 520
gbxmesh render models/morfos.gbx -o out/strong.png --morph forte@1
```

`faisca` is **original**, inspired by the pocket-monster genre: pear body,
dark-tipped ears, electric cheeks, lightning tail. Nintendo's character has an
owner; the visual vocabulary does not.

## Verification

```sh
cargo test --workspace            # 522 tests
cargo clippy --workspace --all-targets
```

Primitive tests check, for every shape: closed topology, no non-manifold edge,
coherent orientation, a single component, and **positive signed volume**. A
primitive with a flipped triangle winding fails, and that is how the capsule
pole bug surfaced — `cos(π/2)` in `f64` is 6.1e-17, and a "nearly zero" radius
ring was generating 32 degenerate strips.

The disk cache has its own regression test for a reason: a node's key is the
hash of its operation with its inputs, **not** the hash of the resulting mesh.
Validating one by the other made the cache write correctly and reject
everything on read — zero hits, always, with no symptom other than slowness.

The renderer is **deterministic to the byte**: two renders of the same input
produce the same PNG. Without that, comparing two revisions would measure the
renderer's noise along with the model's change.

Three defects turned up **by looking at the image**, and no test I would have
written beforehand would have caught them: the ruler started at the image edge
instead of the model's feet, so the 1.00 mark was not one metre off the
ground; a height ruler was drawn even in a tilted view, where the screen's
vertical axis is not height; and the critique overlay tinted the reference
with the candidate, which turned a near-perfect match into a uniform blue
smear — impossible to tell "it matched" from "the reference failed to load".
There are tests for all three now.

Point-triangle distance is tested by **Voronoi region** — seven regions, each
checked against brute-force search. That is how a flipped sign in the edge
branch showed up: the value was plausible and wrong.

Every field shape has a numeric **1-Lipschitz** test, because pruning depends
on that property: if `|f(m)| > R` in a block of radius `R`, no point of the
block is on the surface. A shape that violates it opens a hole in the mesh,
and the hole shows up far from the cause.

**Checked by outside tools**, with numbers, in
[`docs/external-validation.md`](docs/external-validation.md): Blender 5.3, a C
program linking against the shared library, a `pip install` of the wheel, and
the engine running in a browser tab.

## Licence

MIT — see [`LICENSE`](LICENSE).
