// Glue between the browser and `gbxmesh.wasm`.
//
// A hundred readable lines, instead of a tool to install in order to generate
// glue. The module's ABI is raw — pointer and length — and all this file does is
// write the source into linear memory, call, and read the result back.
//
// The discipline that matters: every output is freed after being read. In wasm
// linear memory only GROWS; what leaks never comes back, and a playground that
// renders on every key leaks one PNG per key.

export class Gbxmesh {
  #ex; #mem;

  static async load(url = "./gbxmesh.wasm") {
    const g = new Gbxmesh();
    // `instantiateStreaming` requires the server to send application/wasm.
    // When it does not — or when the page came from file:// — it falls back to
    // the ArrayBuffer path, which works everywhere.
    let source;
    try {
      source = await WebAssembly.instantiateStreaming(fetch(url), {});
    } catch {
      const b = await (await fetch(url)).arrayBuffer();
      source = await WebAssembly.instantiate(b, {});
    }
    g.#ex = source.instance.exports;
    g.#mem = () => new Uint8Array(g.#ex.memory.buffer);
    return g;
  }

  get version() {
    this.#ex.gbx_version();
    return this.#readText();
  }

  get parallel() {
    return this.#ex.gbx_parallel() === 1;
  }

  /// The model's report, as an object.
  inspect(source) {
    return JSON.parse(this.#withSource(source, (p, n) => this.#ex.gbx_inspect(p, n), "text"));
  }

  /// PNG, as_ Blob.
  render(source, view = "3q", size = 480) {
    return this.#withSource(
      source,
      (p, n) => {
        const [vp, vn] = this.#write(view);
        try {
          return this.#ex.gbx_render(p, n, vp, vn, size);
        } finally {
          this.#ex.gbx_free(vp, vn);
        }
      },
      "bytes",
    );
  }

  /// GLB, as_ Uint8Array.
  glb(source) {
    return this.#withSource(source, (p, n) => this.#ex.gbx_glb(p, n), "bytes");
  }

  // --- interno ---------------------------------------------------------

  #write(text) {
    const bytes = new TextEncoder().encode(text);
    const p = this.#ex.gbx_alloc(bytes.length);
    this.#mem().set(bytes, p);
    return [p, bytes.length];
  }

  #readText() {
    const p = this.#ex.gbx_out_ptr(), n = this.#ex.gbx_out_len();
    const s = new TextDecoder().decode(this.#mem().slice(p, p + n));
    this.#ex.gbx_discard();
    return s;
  }

  #withSource(source, call, as_) {
    const [p, n] = this.#write(source);
    try {
      call(p, n);
      const sp = this.#ex.gbx_out_ptr(), sn = this.#ex.gbx_out_len();
      // `slice` COPIES: linear memory may be reallocated on the next call, and
      // a view over it would silently turn into garbage.
      const bytes = this.#mem().slice(sp, sp + sn);
      const isError = this.#ex.gbx_out_is_error() === 1;
      this.#ex.gbx_discard();
      if (isError) throw new Error(new TextDecoder().decode(bytes));
      return as_ === "text" ? new TextDecoder().decode(bytes) : bytes;
    } finally {
      this.#ex.gbx_free(p, n);
    }
  }
}
