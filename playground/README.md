# Playground

*Original in Portuguese: [`README.pt-BR.md`](README.pt-BR.md).*

The page runs the engine **in the browser**, through WebAssembly. Nothing is
uploaded anywhere: the source, the geometry and the PNG stay in the tab.

## Building

```sh
rustup target add wasm32-unknown-unknown        # once
cargo build --release -p gbx-wasm --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/gbxmesh_wasm.wasm playground/gbxmesh.wasm
```

Then serve the folder with any static server:

```sh
python -m http.server -d playground 8080
```

## What the page does

- A **3D viewer** with orbit and zoom, reading the **same GLB** the Download
  button hands over. The viewer has no path of its own: what appears on screen
  is the file, not a second implementation that could drift from it. As a
  bonus, it is a third check on the export, after Blender and the C program.
- The **engine's render** on the other button, with ambient occlusion and
  shadow. It is slower and it is the finish the engine promises; the viewer is
  for navigating.
- **Open and drag** a `.gbx`, **save** the text and **download** the `.glb`.

Without WebGL2 the viewer disappears and the engine's render takes over, with a
notice in the header — better than a black screen with no explanation.

## No `wasm-bindgen`, on purpose

`wasm-bindgen` would require `cargo install wasm-bindgen-cli`, and a project
whose promise is "without installing a thousand things" should not start by
asking you to install a tool **to generate glue**. The module's ABI is raw —
pointer and length — and the glue is the 98 readable lines of `gbxmesh.js`.

The price: strings and vectors cross as a pointer/length pair, and it is up to
the JS to free what it received. `gbxmesh.js` encapsulates that; it is the same
discipline as `gbx-ffi`, for the same reasons.

The eleven exported symbols are `gbx_alloc`, `gbx_free`, `gbx_discard`,
`gbx_out_ptr`, `gbx_out_len`, `gbx_out_is_error`, `gbx_inspect`, `gbx_render`,
`gbx_glb`, `gbx_version` and `gbx_parallel`. `gbxmesh.js` calls them by name, so
renaming one compiles, links and publishes with no complaint at all — the page
calls the old name and gets `undefined`, far from the cause. A test in
`gbx-wasm` pins the list, which turns that into a compile error.

## One thread, and that costs nothing here

The browser build is **serial** by default. Threads in the browser require
`SharedArrayBuffer`, which requires COOP/COEP headers on the server — and
requiring server configuration contradicts "opens without installing
anything".

What would normally be a sacrifice is not one here: measured on the development
machine, with 16 cores, the serial build **ties** with the parallel one, and on
a 2400 px render it is 4% faster. The section the engine parallelizes is per
vertex; the loop that dominates a large render is per pixel, serial. It is in
`docs/external-validation.md`.

## Measured in the browser — 11 December 2026

The module is **1.08 MB**, or **413 KB compressed**, which is what travels. For
comparison, the command-line executable is 3.32 MB.

Building and rendering, in a tab, on one thread, a 560 px render:

| case | triangles | build | render |
| --- | ---: | ---: | ---: |
| the example tree | 124 | 1 ms | 184 ms |
| parametric body | 1,168 | 4 ms | 158 ms |
| 40 m terrain, 0.5 cell | 12,800 | 8 ms | 280 ms |
| sphere subdivided 5× | 20,480 | 10 ms | 746 ms |
| SDF body | 56,292 | 501 ms | 2,013 ms |

Exporting the terrain's GLB: 314 KB in 16 ms.

Building is fast; **rendering is what costs**, and that matches the measurement
from part 1 of the phase: the loop that dominates a render is per pixel and
serial, with or without threads. For a playground, half a second on a
twenty-thousand-triangle model is comfortable; two seconds on a
fifty-six-thousand one already asks for patience.

### The first error, which only appears in the browser

The module loaded, reported its version, and trapped with `unreachable` on the
first build — with no clue at all, because in wasm a panic becomes exactly
that.

The cause: `Instant::now()` **panics** on `wasm32-unknown-unknown`. The
platform has no clock and the target does not pretend it has one. The graph was
timing the evaluation for the report.

The fix is in `gbx-graph`: a `cfg`-gated clock that returns zero in the
browser. The report says zero, and the field documents that this is for want of
a clock and not for speed — an invented number would be worse than a missing
one.
