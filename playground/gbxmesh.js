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

  static async carregar(url = "./gbxmesh.wasm") {
    const g = new Gbxmesh();
    // `instantiateStreaming` requires the server to send application/wasm.
    // When it does not — or when the page came from file:// — it falls back to
    // the ArrayBuffer path, which works everywhere.
    let fonte;
    try {
      fonte = await WebAssembly.instantiateStreaming(fetch(url), {});
    } catch {
      const b = await (await fetch(url)).arrayBuffer();
      fonte = await WebAssembly.instantiate(b, {});
    }
    g.#ex = fonte.instance.exports;
    g.#mem = () => new Uint8Array(g.#ex.memory.buffer);
    return g;
  }

  get versao() {
    this.#ex.gbx_versao();
    return this.#lerTexto();
  }

  get paralelo() {
    return this.#ex.gbx_paralelo() === 1;
  }

  /// The model's report, as an object.
  inspecionar(fonte) {
    return JSON.parse(this.#comFonte(fonte, (p, n) => this.#ex.gbx_inspecionar(p, n), "texto"));
  }

  /// PNG, como Blob.
  render(fonte, vista = "3q", tamanho = 480) {
    return this.#comFonte(
      fonte,
      (p, n) => {
        const [vp, vn] = this.#escrever(vista);
        try {
          return this.#ex.gbx_render(p, n, vp, vn, tamanho);
        } finally {
          this.#ex.gbx_free(vp, vn);
        }
      },
      "bytes",
    );
  }

  /// GLB, como Uint8Array.
  glb(fonte) {
    return this.#comFonte(fonte, (p, n) => this.#ex.gbx_glb(p, n), "bytes");
  }

  // --- interno ---------------------------------------------------------

  #escrever(texto) {
    const bytes = new TextEncoder().encode(texto);
    const p = this.#ex.gbx_alloc(bytes.length);
    this.#mem().set(bytes, p);
    return [p, bytes.length];
  }

  #lerTexto() {
    const p = this.#ex.gbx_saida_ptr(), n = this.#ex.gbx_saida_len();
    const s = new TextDecoder().decode(this.#mem().slice(p, p + n));
    this.#ex.gbx_descartar();
    return s;
  }

  #comFonte(fonte, chamar, como) {
    const [p, n] = this.#escrever(fonte);
    try {
      chamar(p, n);
      const sp = this.#ex.gbx_saida_ptr(), sn = this.#ex.gbx_saida_len();
      // `slice` COPIES: linear memory may be reallocated on the next call, and
      // a view over it would silently turn into garbage.
      const bytes = this.#mem().slice(sp, sp + sn);
      const erro = this.#ex.gbx_saida_erro() === 1;
      this.#ex.gbx_descartar();
      if (erro) throw new Error(new TextDecoder().decode(bytes));
      return como === "texto" ? new TextDecoder().decode(bytes) : bytes;
    } finally {
      this.#ex.gbx_free(p, n);
    }
  }
}
