// 3D viewer: reads the GLB the engine itself exports and draws it in WebGL2.
//
// Why read the GLB instead of having a channel of its own: the GLB is what the
// engine DELIVERS. A viewer with a private path would show one thing while the
// delivered file held another — and the divergence would only show up the day
// someone opened the model elsewhere. This way, what you see here is literally
// the
// file, and the viewer becomes a third check on the export, after
// Blender and the C program.
//
// No library: a minimal glTF reader and a shader. What the engine writes is a
// small, known subset of the format, and loading three hundred kilobytes of
// generic library to read that would be out of proportion.

const VERT = `#version 300 es
in vec3 pos; in vec3 nrm; in vec4 cor; in vec2 uv;
uniform mat4 mvp; uniform mat3 normal;
out vec3 vN; out vec4 vC; out vec2 vUv;
void main() {
  vN = normalize(normal * nrm);
  vC = cor; vUv = uv;
  gl_Position = mvp * vec4(pos, 1.0);
}`;

const FRAG = `#version 300 es
precision highp float;
in vec3 vN; in vec4 vC; in vec2 vUv;
uniform vec3 sol; uniform int temTextura; uniform sampler2D mapa;
out vec4 saida;
void main() {
  vec3 n = normalize(vN);
  // Three fixed lights: a key, a cool fill on the opposite side and a
  // touch from above. Enough for the shape to read while orbiting, and it does
  // not try to imitate the engine render — that is another button, and the
  // viewer should not pretend to be it.
  float chave = max(dot(n, sol), 0.0);
  float preen = max(dot(n, -sol), 0.0) * 0.25;
  float topo  = max(n.y, 0.0) * 0.18;
  vec3 base = temTextura == 1 ? texture(mapa, vUv).rgb : vC.rgb;
  vec3 c = base * (0.22 + chave * 0.95 + preen + topo);
  // Linear to sRGB, like the rest of the engine: blending and lighting in
  // sRGB darkens the midpoint.
  saida = vec4(pow(c, vec3(1.0 / 2.2)), 1.0);
}`;

function compilar(gl, tipo, fonte) {
  const s = gl.createShader(tipo);
  gl.shaderSource(s, fonte);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
    throw new Error("shader: " + gl.getShaderInfoLog(s));
  }
  return s;
}

// --- leitor de GLB -----------------------------------------------------

const TAMANHO = { 5120: 1, 5121: 1, 5122: 2, 5123: 2, 5125: 4, 5126: 4 };
const ITENS = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4, MAT4: 16 };
const ARRANJO = { 5120: Int8Array, 5121: Uint8Array, 5122: Int16Array,
                  5123: Uint16Array, 5125: Uint32Array, 5126: Float32Array };

export function lerGlb(bytes) {
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (dv.getUint32(0, true) !== 0x46546c67) throw new Error("not a GLB");
  let p = 12, json = null, bin = null;
  while (p < dv.byteLength) {
    const n = dv.getUint32(p, true), tipo = dv.getUint32(p + 4, true);
    const corpo = new Uint8Array(bytes.buffer, bytes.byteOffset + p + 8, n);
    if (tipo === 0x4e4f534a) json = JSON.parse(new TextDecoder().decode(corpo));
    else if (tipo === 0x004e4942) bin = corpo;
    p += 8 + n + ((4 - (n % 4)) % 4);
  }
  if (!json) throw new Error("GLB with no JSON");
  return { json, bin };
}

function lerAcessor({ json, bin }, indice) {
  const a = json.accessors[indice];
  const v = json.bufferViews[a.bufferView];
  const itens = ITENS[a.type];
  const inicio = (v.byteOffset || 0) + (a.byteOffset || 0);
  const Tipo = ARRANJO[a.componentType];
  // `byteStride` only appears when the exporter interleaves attributes; ours
  // does not interleave, but a GLB from elsewhere may, and failing silently
  // here would give scrambled geometry instead of an error.
  if (v.byteStride && v.byteStride !== itens * TAMANHO[a.componentType]) {
    throw new Error("a GLB with interleaved attributes is not supported here");
  }
  return new Tipo(bin.buffer, bin.byteOffset + inicio, a.count * itens);
}

// --- visor -------------------------------------------------------------

export class Visor {
  constructor(canvas) {
    this.canvas = canvas;
    this.gl = canvas.getContext("webgl2", { antialias: true, alpha: false });
    if (!this.gl) throw new Error("this browser has no WebGL2");
    const gl = this.gl;
    const prog = gl.createProgram();
    gl.attachShader(prog, compilar(gl, gl.VERTEX_SHADER, VERT));
    gl.attachShader(prog, compilar(gl, gl.FRAGMENT_SHADER, FRAG));
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
      throw new Error("link: " + gl.getProgramInfoLog(prog));
    }
    this.prog = prog;
    this.u = Object.fromEntries(
      ["mvp", "normal", "sol", "temTextura", "mapa"].map(n => [n, gl.getUniformLocation(prog, n)]),
    );
    gl.enable(gl.DEPTH_TEST);
    gl.enable(gl.CULL_FACE);
    this.pecas = [];
    this.orbita = { giro: 0.6, altura: 0.35, raio: 3, alvo: [0, 0, 0] };
    this.#controles();
  }

  async carregar(glbBytes) {
    const gl = this.gl;
    for (const p of this.pecas) gl.deleteVertexArray(p.vao);
    this.pecas = [];
    const glb = lerGlb(glbBytes);
    const { json } = glb;

    // Textures, when there are any. The engine embeds the PNG in the GLB.
    const texturas = await Promise.all((json.textures || []).map(async t => {
      const img = json.images[t.source];
      const v = json.bufferViews[img.bufferView];
      const fatia = glb.bin.slice(v.byteOffset || 0, (v.byteOffset || 0) + v.byteLength);
      const bitmap = await createImageBitmap(new Blob([fatia], { type: img.mimeType }));
      const tex = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, tex);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, bitmap);
      gl.generateMipmap(gl.TEXTURE_2D);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
      return tex;
    }));

    const caixa = { lo: [1e9, 1e9, 1e9], hi: [-1e9, -1e9, -1e9] };
    for (const no of json.nodes || []) {
      if (no.mesh === undefined) continue;
      for (const prim of json.meshes[no.mesh].primitives) {
        const pos = lerAcessor(glb, prim.attributes.POSITION);
        for (let i = 0; i < pos.length; i += 3) {
          for (let k = 0; k < 3; k++) {
            caixa.lo[k] = Math.min(caixa.lo[k], pos[i + k]);
            caixa.hi[k] = Math.max(caixa.hi[k], pos[i + k]);
          }
        }
        const vao = gl.createVertexArray();
        gl.bindVertexArray(vao);
        this.#atributo(0, pos, 3, gl.FLOAT, false);
        const nrm = prim.attributes.NORMAL !== undefined
          ? lerAcessor(glb, prim.attributes.NORMAL) : new Float32Array(pos.length);
        this.#atributo(1, nrm, 3, gl.FLOAT, false);
        if (prim.attributes.COLOR_0 !== undefined) {
          const a = json.accessors[prim.attributes.COLOR_0];
          const cor = lerAcessor(glb, prim.attributes.COLOR_0);
          const itens = ITENS[a.type];
          // The engine writes colour as a normalized byte; the shader wants vec4,
          // so a missing alpha becomes 1.
          this.#atributo(2, cor, itens, a.componentType === 5126 ? gl.FLOAT : gl.UNSIGNED_BYTE,
                         a.componentType !== 5126, itens === 3 ? [0, 0, 0, 1] : null);
        } else {
          gl.vertexAttrib4f(2, 0.75, 0.75, 0.78, 1);
        }
        if (prim.attributes.TEXCOORD_0 !== undefined) {
          this.#atributo(3, lerAcessor(glb, prim.attributes.TEXCOORD_0), 2, gl.FLOAT, false);
        } else {
          gl.vertexAttrib2f(3, 0, 0);
        }
        const idx = lerAcessor(glb, prim.indices);
        const eb = gl.createBuffer();
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, eb);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, idx, gl.STATIC_DRAW);
        gl.bindVertexArray(null);

        const mat = json.materials?.[prim.material];
        const iTex = mat?.pbrMetallicRoughness?.baseColorTexture?.index;
        this.pecas.push({
          vao, n: idx.length,
          tipo: idx.BYTES_PER_ELEMENT === 4 ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT,
          textura: iTex !== undefined ? texturas[iTex] : null,
        });
      }
    }
    this.enquadrar(caixa);
    this.desenhar();
    return { pecas: this.pecas.length, caixa };
  }

  #atributo(lugar, dados, itens, tipo, normalizar) {
    const gl = this.gl;
    const b = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, b);
    gl.bufferData(gl.ARRAY_BUFFER, dados, gl.STATIC_DRAW);
    gl.enableVertexAttribArray(lugar);
    gl.vertexAttribPointer(lugar, itens, tipo, normalizar, 0, 0);
  }

  enquadrar(caixa) {
    const c = [0, 1, 2].map(k => (caixa.lo[k] + caixa.hi[k]) / 2);
    const extensao = Math.max(...[0, 1, 2].map(k => caixa.hi[k] - caixa.lo[k]), 1e-3);
    this.orbita.alvo = c;
    this.orbita.raio = extensao * 2.1;
  }

  #controles() {
    const c = this.canvas;
    let arrastando = false, px = 0, py = 0;
    c.addEventListener("pointerdown", e => {
      arrastando = true; px = e.clientX; py = e.clientY; c.setPointerCapture(e.pointerId);
    });
    c.addEventListener("pointerup", () => { arrastando = false; });
    c.addEventListener("pointermove", e => {
      if (!arrastando) return;
      this.orbita.giro -= (e.clientX - px) * 0.008;
      // Height stops just short of the pole: exactly at the pole the "up"
      // vector is parallel to the view and the matrix degenerates.
      this.orbita.altura = Math.max(-1.45, Math.min(1.45,
        this.orbita.altura + (e.clientY - py) * 0.008));
      px = e.clientX; py = e.clientY;
      this.desenhar();
    });
    c.addEventListener("wheel", e => {
      e.preventDefault();
      this.orbita.raio *= Math.exp(e.deltaY * 0.0012);
      this.desenhar();
    }, { passive: false });
  }

  desenhar() {
    const gl = this.gl, c = this.canvas;
    const dpr = Math.min(devicePixelRatio || 1, 2);
    const w = Math.max(1, Math.round(c.clientWidth * dpr));
    const h = Math.max(1, Math.round(c.clientHeight * dpr));
    if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
    gl.viewport(0, 0, w, h);
    gl.clearColor(0.06, 0.07, 0.08, 1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    if (!this.pecas.length) return;

    const { giro, altura, raio, alvo } = this.orbita;
    const olho = [
      alvo[0] + raio * Math.cos(altura) * Math.sin(giro),
      alvo[1] + raio * Math.sin(altura),
      alvo[2] + raio * Math.cos(altura) * Math.cos(giro),
    ];
    const vista = olhar(olho, alvo, [0, 1, 0]);
    const proj = perspectiva(0.8, w / h, raio * 0.01, raio * 100);
    const mvp = multiplicar(proj, vista);

    gl.useProgram(this.prog);
    gl.uniformMatrix4fv(this.u.mvp, false, mvp);
    gl.uniformMatrix3fv(this.u.normal, false, [1,0,0, 0,1,0, 0,0,1]);
    gl.uniform3f(this.u.sol, 0.42, 0.72, 0.55);
    gl.uniform1i(this.u.mapa, 0);
    for (const p of this.pecas) {
      gl.uniform1i(this.u.temTextura, p.textura ? 1 : 0);
      if (p.textura) { gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, p.textura); }
      gl.bindVertexArray(p.vao);
      gl.drawElements(gl.TRIANGLES, p.n, p.tipo, 0);
    }
    gl.bindVertexArray(null);
  }
}

// --- matrizes, em coluna, como o WebGL quer ----------------------------

function olhar(olho, alvo, cima) {
  const z = normalizar(sub(olho, alvo));
  const x = normalizar(cruz(cima, z));
  const y = cruz(z, x);
  return [x[0], y[0], z[0], 0, x[1], y[1], z[1], 0, x[2], y[2], z[2], 0,
          -ponto(x, olho), -ponto(y, olho), -ponto(z, olho), 1];
}
function perspectiva(fov, aspecto, perto, longe) {
  const f = 1 / Math.tan(fov / 2);
  return [f / aspecto, 0, 0, 0, 0, f, 0, 0, 0, 0, (longe + perto) / (perto - longe), -1,
          0, 0, (2 * longe * perto) / (perto - longe), 0];
}
function multiplicar(a, b) {
  const r = new Float32Array(16);
  for (let i = 0; i < 4; i++) for (let j = 0; j < 4; j++) {
    let s = 0;
    for (let k = 0; k < 4; k++) s += a[k * 4 + j] * b[i * 4 + k];
    r[i * 4 + j] = s;
  }
  return r;
}
const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const cruz = (a, b) => [a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0]];
const ponto = (a, b) => a[0]*b[0] + a[1]*b[1] + a[2]*b[2];
const normalizar = a => { const n = Math.hypot(...a) || 1; return [a[0]/n, a[1]/n, a[2]/n]; };
