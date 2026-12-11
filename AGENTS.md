# gbxmesh — entry point for agents

A geometry engine as code, in Rust. Read [`GBXMESH.md`](GBXMESH.md) for the
full plan and the per-phase gates (Portuguese; it is the design record, not
reference material). Read this file before writing code.

## Actual state

**Phases 0 through 10, all with a measured gate.** Twenty-five crates. What
exists, in groups:

| area | crates | what you can do |
| --- | --- | --- |
| core | `gbx-core`, `gbx-mesh`, `gbx-graph`, `gbx-par` | mesh with attributes and copy-on-write, content-addressed graph with a disk cache, parallelism that switches off |
| generation | `gbx-field`, `gbx-voxel`, `gbx-terrain`, `gbx-curve`, `gbx-grammar`, `gbx-cloth`, `gbx-wfc`, `gbx-city`, `gbx-body` | distance field on a tape, voxels with greedy meshing, terrain with erosion, sweep and loft, L-system, Verlet cloth, modular kit by sockets, city by subdivision, parametric humanoid body |
| output | `gbx-remesh`, `gbx-uv`, `gbx-bake`, `gbx-io` | QEM decimation with per-part budget, LOD with measured deviation, collision, LSCM unwrap, atlas and decals, glTF with skin, texture and morphs |
| vision | `gbx-render`, `gbx-ref` | deterministic CPU renderer with AO and shadow, reference-image input with IoU |
| surfaces | `gbxmesh-cli`, `gbx-mcp`, `gbx-ffi`, `gbx-py`, `gbx-wasm` | command line, MCP over stdio, C ABI, Python module, WebAssembly |

The `.gbx` language has the blocks `part`, `prop`, `group`, `field`, `voxel`,
`terrain`, `sweep`, `plant`, `cloth`, `tiles`, `city`, `body`, `texture`,
`skeleton`, `clip`, `rig`, `place`, `scatter`, `lod`, `collision` and `model`.
Read [`docs/gbx-language.md`](docs/gbx-language.md) before writing a model: it
carries the syntax **and** what each number means.

**What does not exist yet**: `.gbxs` (scripting with formulas, loops and
imports), GPU rendering, MCP over HTTP/SSE, adaptive field resolution,
approximate convex decomposition (V-HACD), native engine packages, and reading
`.gbxg` back — it stays one-way, a summary for inspection and not an
interchange format. Do not write code as if these existed, and do not document
a capability the checkout does not have.

**What does not work together**: `texture` with `morph`. UV unwrapping splits
vertices along seams, the morph delta stops being valid, and the engine drops
the morphs saying why. See `docs/external-validation.md`.

**What outside tools confirmed**, with numbers, in
[`docs/external-validation.md`](docs/external-validation.md): Blender 5.3
importing rig, animation, morphs and texture; a C program linking against the
library; a `pip install` of a wheel; and the engine running in a browser tab
over WebAssembly. **Unity, Godot and the Khronos glTF-Validator were not
tested** — the phase 7 gate asked for three engines and only one was done.

## First commands

```sh
cargo test --workspace            # 520 tests
cargo clippy --workspace --all-targets
cargo run --release -p gbxmesh-cli -- build models/mascote.gbx --out out
cargo run --release -p gbxmesh-cli -- sheet models/faisca.gbx -o out/f.png
```

As an **agent**, the normal path is not the command line — it is MCP:

```sh
gbxmesh mcp --workspace .          # read-only; add --allow-write to write
```

Sixteen tools, and the image ones **return the image** alongside the JSON,
with the approximate token cost declared. `list_api` returns the whole
language as data; that is where to start.

## Code rules

Every rule below is here because something broke. They are the project's
memory, not style preferences.

### Space and numbers

- **Space conventions**: metre, Y up, front at +Z, `.L` at +X. A primitive is
  born centred; resting is `.on_ground()`.
- **`f64` when authoring, `f32` in storage.** Do not store `f64` in the mesh
  and do not compute geometry in `f32`.
- **No implicit randomness.** Always an explicit seed, always a named stream
  (`Rng::stream`).
- **Compare floats with a declared tolerance**, never by equality. In `Hasher`,
  `-0.0` is `0.0` and every `NaN` is the same pattern.

### Mesh

- **Copy-on-write.** Do not add a `Mesh` method that clones data needlessly;
  use the `fn x(mut self, ...) -> Mesh` pattern with `self.edit()`.
- **Colour per vertex**, never per face. A patch, a stripe or a marking is
  `painted_where`, not a separate volume crossing the body.
- **Every new mesh attribute** goes into `hash()` and into every function that
  copies streams (`subset_tris`, `join`, `weld`, normals). Forgetting one
  produces a silent bug.
- **A new shape's test** checks topology *and* signed volume, like the ones in
  `crates/gbx-mesh/src/lib.rs`. Negative volume means normals point inward.
- **An empty mesh is valid input** to every public function. No panic, no
  bounding box invented at the origin: `Option`.
- **A vertex no triangle uses is not geometry, it is litter with
  coordinates.** It does not render, but it enters the bounding box: an island
  clipped to radius 18 measured 40 across.

### Graph and cache

- **Every new `Op`** needs four things, and missing any one produces a silent
  bug: arity in `arity()`, name in `kind()`, fields in `hash_into()`, and
  evaluation in `eval()`. The variant name enters the hash **first and
  always**, otherwise two different operations with the same numbers collide
  and the cache serves the wrong mesh.
- **No closures in `Op` or `Region`.** Masks and predicates are data: that is
  what makes hashing, caching, serialization and reporting possible. Need a
  test the shapes do not cover? Add a `Region` variant.
- **A node's key is not the hash of the mesh.** A node is identified by its
  operation with its inputs; two different operations can produce the same
  mesh. Confusing the two already caused a cache bug with no symptom beyond
  slowness.
- **A content-addressed cache must version the ALGORITHM, not just the
  request.** The key describes what was asked; changing the mesher changes what
  the engine delivers without changing the key. During one bug hunt three
  consecutive experiments returned byte-identical images because the disk
  answered before the new code ran, and every conclusion was wrong.
  `ALGO_VERSION` goes into the blob path; bump it on any change that alters
  geometry. **When investigating, clear the cache first** — the model's and the
  scratch folder's.
- **A report that is computed and not delivered is a report that does not
  exist.** The engine measured how many trees it planted and which budget it
  hit, and `Op::eval` returned only the mesh — both reports died there.
  "Nothing in silence" is plumbing, not intent.

### Language

- **An unknown parameter is an error**, never a warning or a silent default. A
  `segs=` instead of `seg=` accepted quietly leaves the model different from
  what the author read, and nothing points at the cause.
- **A syntax error message carries the line number** and says what is accepted,
  not only what is wrong. Inside a `field` or `voxel` block only a mesh
  modifier closes the block: the naive rule ("any verb that is not mine closes
  it") turns every typo inside the block into the wrong message.
- **In a `match`, the general arm swallows the specific one.** `"prop"` written
  before `"prop" if ... "from"` made a composed part become "part without
  geometry".
- **The lexer lowercases the verb, and sometimes the verb is a NAME.** Inside a
  `clip` the first word is a bone: `orelha_L` became `orelha_l`.
- **A default written in two places will disagree.** The Rust default said
  "off" and the language's said "on"; the language won, and the measurement did
  not move.
- **One word that opens a block must not also be a verb inside one.** `clip`
  opens an animation at the top level and clips the border inside `terrain`;
  without a guard, the island broke silently and the error appeared two lines
  from the cause. There is a test that fails if anyone adds another.

### Distance fields

- **Every new field shape must be 1-Lipschitz**, with a numeric test like the
  ones in `gbx-field/src/shape.rs`. Ball pruning depends on it; a loose shape
  opens a hole far from the cause. Non-uniform scale multiplies distance by the
  **smallest** scale factor — underestimating is safe, overestimating is not.
- **Mesher output is canonical**: a function of the field and the resolution
  only, never of the block decomposition nor of the order `rayon` returns
  results. Sort keys before numbering vertices and emitting triangles,
  otherwise the content address changes without the geometry changing.
- **Meshing optimizations are compared against `reference`**, by silhouette
  IoU, not by unit test: the count can match, the topology can close, the
  volume can be close, and the shape can still be wrong.
- **Field colour comes from the nearest primitive, and near a blend it
  alternates.** An ear tip comes out striped, a foot comes out smeared.
  `paint ... where <region>` is pure position: a clean, predictable border.

### Output and reduction

- **No reduction happens in silence.** Every function that reduces returns what
  it did: budget asked, result, refusals by reason, deviation in metres.
  Lowering the budget without saying so, or declaring as reached what the
  topology did not allow, are the two worst outcomes and the most tempting.
- **A report field that was not measured is `None`, not zero.** A fabricated
  number in the manifest is worse than its absence: the reader has no way to
  know it does not hold.
- **A counter without a denominator does not inform.** "The clamp bit 331
  thousand times" is alarming until "out of 16.7 million withdrawals" arrives —
  2%, which is a safety net working. Publish the fraction.
- **Decimation works on the position-welded mesh.** Welding by full key leaves
  a UV seam as two coincident borders, and the algorithm collapses them
  independently: the output has edges with three faces.
- **QEM is blind to vertex COLOUR.** On a flat painted terrain every collapse
  costs zero — the plane is the same — so decimation erases the paths for free.
  An edge separating two colours does not collapse.
- **Proportional budget punishes the part that is already at the right
  density.** A 40-triangle coin in a 280k asset got 12 and stopped being a
  cylinder, saving 0.01% of the cost. Parts below 0.5% of the total pass
  through intact, and the report marks which.
- **Decimation is local: it does NOT avoid self-intersection.** In a thin wall
  decimated too far, the inner face crosses the outer one and the surface fills
  with z-fighting. **Deviation does not catch this** — it read 0.4 mm, because
  the vertices stay in the wall's plane. Deviation measures distance, not
  crossing. Judge a budget by looking at the image, not only at the number.
- **A collision proxy can never be smaller than the object.** The hull computed
  from extreme points is inscribed; the safety margin that corrects it is
  geometric and proven, not a factor picked by hand.
- **Normals and WINDING must agree.** The terrain skirt had the normal facing
  out and the winding facing in: the renderer uses the normal, so it looked
  perfect, and backface culling in a game engine would erase the island's whole
  edge. `consistently_oriented` in the topology report is the test.

### Rendering and images

- **Rendering is deterministic to the byte.** No random sampling at run time:
  occlusion uses directions derived from a fixed seed. Renderer noise
  contaminates every comparison between revisions.
- **An annotation on an image must be true or not exist.** A height ruler
  starts at the model's base and only appears in an untilted view; in a tilted
  view it would measure something else. A wrong scale, dimension or label is
  worse than none, because it looks like measurement.
- **Look at the image.** Two annotation defects would have passed any unit
  test. After touching the renderer, open the PNG.
- **Per-vertex lighting needs a vertex where the light changes.** A cone has
  two rings: base and tip. With the base buried in a hat brim and the tip under
  a star, no vertex is free and the piece comes out BLACK with perfect
  geometry. No heuristic substitutes for having a sample where the answer
  varies.
- **Ambient occlusion is contact, not global ambient.** A radius at 25% of the
  model turns every joint into a black hole. 10% marks where pieces touch.
- **The outline's depth threshold must be proportional to slope.** Fixed, it
  marks a grazing surface as silhouette and scratches a cylindrical lid with
  thin strokes — with a watertight mesh and zero open edges.
- **Two pieces are never cut on the same plane.** Exactly coplanar faces fight
  for the pixel and a dotted smear appears, in some cameras only. Give them
  6 mm of difference and the problem does not exist.
- **An MCP tool that produces an image returns the image**, not a file path:
  the agent cannot open a file. And it reports the approximate token cost,
  because that is the real limit for whoever consumes it.
- **`HashMap` iteration order must not leak into geometry.** Sort adjacency
  lists before using them: without that, charts change between runs — same
  mesh, different atlas.

### Reference images

- **A reference image has an owner.** No path accepts a reference without a
  declared `source`, and each file's SHA-256 goes into the audit record.
  SHA-256 and not BLAKE3 on purpose here: provenance must be checkable against
  the world.
- **Nothing here is image-to-3D.** No step uses a trained model, and the
  warning goes into the audit record. Do not document it otherwise.
- **Mask extraction reports its own confidence.** A bad mask is worse than no
  mask: the agent starts chasing the wrong silhouette without knowing.
- **Cluster seeding must not come from an index rule.** Pixels arrive in row
  order; regular spacing on an image with three vertical bands puts all three
  seeds in the first band. Use farthest-point.

### UV and texture

- **UV distortion is a theorem, not a defect.** A curved surface has no
  isometric unwrapping. Do not promise zero: choose where the distortion
  lands, measure it, and declare the limit.
- **LSCM does not guarantee injectivity.** A concave chart can fold onto
  itself. Texel overlap is measured and bounded, never promised as zero.
- **Separate what the implementation controls from what the method imposes.**
  Density spread between charts is a consequence of normalization and must be
  small; spread within a chart is inherent to the conformal map. Reporting them
  summed hides which is which.
- **A decal is said in METRES, in world space**, never in UV coordinates. After
  unwrapping, a head's UV is a patchwork with no obvious relation to the face,
  and re-unwrapping would slide everything. Each texel knows its world position
  and normal; the decal is tested against the world.
- **A decal with zero texels missed the target, it was not "a little".** The
  point is inside the mesh, `dir` points the wrong way, or the part has no UV
  there. None of those raise an error on their own.
- **UV unwrapping SPLITS vertices at seams** — a 273-vertex sphere becomes 302.
  Anything per-vertex downstream (skin weights, morph deltas) must be computed
  **after** it.

### Rig and deformation

- **Measure before tuning.** Four rounds adjusting `falloff` and `ratio` by
  looking at the render found nothing; the first measurement — inverted
  triangles per pose — found the cause in one experiment.
- **A wrong metric is worse than none.** The first version compared triangles
  using the REST mesh's index list while the posed one had another, because
  recomputing normals splits vertices: it reported 47% inverted triangles that
  did not exist.
- **Tuning against ONE sample concludes wrongly.** Measured only at
  `acena@0.75`, rigid skinning looked better than smooth. Across five poses
  smooth wins four, with a fifth of the area distortion.
- **The "point inside the mesh" test by parity requires closed,
  non-overlapping volumes.** A character is the opposite: body and tail
  interpenetrate, eyes and mouth are loose solids. The answer becomes noise.
- **A discontinuous weight field TEARS the mesh when posed.** Binary visibility
  switches on and off from one vertex to its neighbour; the gap appears only in
  the pose and looks like a geometry defect when it is a weight defect. Smooth
  the weights, and make COINCIDENT vertices agree — the mesh has duplicates at
  every hard edge, and two duplicates with different bones open along it.
- **A ray cast along the NORMAL separates coincident vertices.** At a hard edge
  the normals differ, the rays go different ways, and the visibility answer
  diverges. Cast toward the target.
- **An orphan vertex pinned 100% to one bone tears against the neighbour** that
  has split weights. An orphan needs smooth weights as much as the others.
- **The amount of smoothing depends on mesh density.** On an eight-vertex cube
  each vertex has three neighbours, and two passes carry the elbow to the
  shoulder. Test rigs on a dense mesh, not on a box.
- **Skin weights are f32 because glTF is f32.** The rest pose is identity to
  f32 precision, not exact: four f32 summing to one in f32 sum to 1 ± 1e-7 in
  f64.
- **Weights are computed on the FINAL mesh**, after the budget and after
  unwrapping, and welding is switched off: weights are per vertex, and welding
  swaps the list underneath them.
- **"More rings at the joint" did not apply here.** Flanking the elbow with two
  extra rings made it **worse** — 10 inverted triangles against 5 — and cost
  192 triangles. Linear blending collapses in a band around the joint, and an
  extra ring inside that band is just more surface to fold.

### Terrain and procedural generation

- **A classic parameter comes with a built-in scale.** The droplet erosion
  algorithm assumes a height map in [0,1] with unit cells. In metres, with a
  42 cm cell and a 16 m hill, the slope per cell exceeds 2 — a hundred times
  what was expected. The terrain came out with STALACTITES hundreds of metres
  long. Normalize first, undo after.
- **Mass accounting must balance.** A droplet that dries up still carrying
  sediment DEPOSITS it; it does not evaporate with the water.
- **A clamp against feedback must be reported.** If it bites often, it has
  become the terrain's shape instead of protecting against the rare case.
- **Normalizing by a divisor that varies with position creates the artefact you
  wanted to remove.** Damping a noise octave and then dividing by the damped
  amplitude puts the octave back — roughness went UP.
- **Erosion needs relief.** In six metres it only flattens.
- **A ray landing exactly on a grid line escapes between the two triangles.**
  Barycentric coordinates are dimensionless, but they come from differences
  between coordinates of tens of metres, and cancellation eats the last digits.
  Round numbers land on grid lines uncomfortably often.
- **Absolute height does not work in procedural terrain.** The elevation comes
  from noise and changes with the seed. A plateau with a hand-written number
  becomes a crater when the guess is low; `flatten auto` measures the elevation
  it found.
- **A mask is a weight, a region is a predicate.** A binary cut in terrain
  creates a vertical wall at the circle's border.
- **Scattering means sampling where it can succeed.** Sampling the whole
  terrain's box, a 27 m area on a 90 m island accepts one dart in ten and the
  attempts run out before the trees do.
- **`lathe` caps the end by default.** The island cliff's cap covered the whole
  terrain, and the world came out a black disc with correct geometry.
- **A socket that lies about the geometry does not raise an error, it produces
  an empty map.** The ruin kit declared `a` (open) on the side where the wall
  is; the solver obeyed and delivered a map of solid blocks with zero walls and
  zero floors — valid, solved on the first attempt, and useless. That is why
  the report counts usage per tile: a tile with zero is the first thing to look
  at.
- **Optimal overlap does not mean correct parameters.** In a silhouette fit
  against a target the engine itself generated, `shoulders` and `chest` ended
  0.2 off with a near-perfect silhouette. What the command delivers is a body
  that COVERS the references.

### Surfaces

- **One assembly, not four.** The texture, skeleton, animation and morph
  pipeline lived inside the CLI, and the browser, Python and C surfaces called
  `to_glb` directly on the raw mesh — they dropped all of it **in silence**.
  Four surfaces assembling the same thing by hand guarantees three fall behind.
  Everything goes through `Model::assemble`.
- **Two crates must not produce the same library name.** `gbx-ffi`, `gbx-py`
  and `gbx-wasm` all tried to emit `gbxmesh.dll`; Cargo warns that the
  collision will become an error, and before that the symptom is the second
  `cargo build` silently deciding which file survives.
- **In a workspace before Rust 1.99, `default-features = false` on a MEMBER is
  ignored** unless `[workspace.dependencies]` says the same. The warning is
  there, lost among sixty identical ones.
- **`cargo tree` does not answer whether a feature is on.** In a workspace it
  unifies features across members. The only reliable source is the command
  rustc receives.
- **`Instant::now()` PANICS on `wasm32-unknown-unknown`.** The platform has no
  clock and the target does not pretend otherwise. In wasm a panic becomes
  `unreachable`: no message, no line.
- **Panics must not cross a C boundary.** Wrap every public entry point in
  `catch_unwind`. And whoever returns null writes the reason — "it returned
  null" does not help anyone fix a `.gbx`.
- **Every returned thing has exactly one function that frees it.** Nothing
  hands memory to the caller's `free()`.
- **In wasm, free the previous output when publishing the next.** Linear memory
  only GROWS; without that, every keystroke in the playground leaves a PNG
  behind.
- **JS glue must COPY the output before using it.** Linear memory can be
  reallocated on the next call, and a view over it becomes garbage silently.
- **A rename that only tests cover is not covered.** Eleven symbols are called
  by name from `playground/gbxmesh.js`, and no Rust test touches that. Rename
  in Rust, all tests pass, and the playground breaks quietly in the browser.

## Provenance

GeoMeshy (MIT © Lucas Luchetta) was **studied**, not copied: method,
conventions and measured limits. No file, function or passage of documentation
comes from it. Do not introduce a `geomeshy`, `meshcraft` or `.geo` identifier,
and do not read those formats.

Reference images have owners: the hash and the origin go into the audit record,
without exception.

## Honest reporting

Report what was run, what failed and what was not covered. "The tests exist" is
not "the tests passed". A phase gate is a verifiable number, not an impression.
