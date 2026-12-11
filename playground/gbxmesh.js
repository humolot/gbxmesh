// Cola entre o navegador e `gbxmesh.wasm`.
//
// Cem linhas legíveis, em vez de uma ferramenta a instalar para gerar cola.
// A ABI do módulo é crua — ponteiro e tamanho — e tudo que este arquivo faz é
// escrever a fonte na memória linear, chamar, e ler o resultado de volta.
//
// A disciplina que importa: toda saída é liberada depois de lida. No wasm a
// memória linear só CRESCE; o que vaza não volta, e um playground que renderiza
// a cada tecla vaza um PNG por tecla.

export class Gbxmesh {
  #ex; #mem;

  static async carregar(url = "./gbxmesh.wasm") {
    const g = new Gbxmesh();
    // `instantiateStreaming` exige que o servidor mande application/wasm.
    // Quando não manda — ou quando a página veio de file:// — cai para o
    // caminho por ArrayBuffer, que funciona em qualquer lugar.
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

  /// Relatório do modelo, como objeto.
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
      // `slice` COPIA: a memória linear pode ser realocada na próxima
      // chamada, e uma view sobre ela viraria lixo silenciosamente.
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
