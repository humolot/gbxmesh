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
in vec3 pos; in vec3 nrm; in vec4 color; in vec2 uv;
uniform mat4 mvp; uniform mat3 normal;
out vec3 vN; out vec4 vC; out vec2 vUv;
void main() {
  vN = normalize(normal * nrm);
  vC = color; vUv = uv;
  gl_Position = mvp * vec4(pos, 1.0);
}`;

const FRAG = `#version 300 es
precision highp float;
in vec3 vN; in vec4 vC; in vec2 vUv;
uniform vec3 sun; uniform int hasTexture; uniform sampler2D map;
out vec4 outColor;
void main() {
  vec3 n = normalize(vN);
  // Three fixed lights: a key, a cool fill on the opposite side and a
  // touch from above. Enough for the shape to read while orbiting, and it does
  // not try to imitate the engine render — that is another button, and the
  // viewer should not pretend to be it.
  float key = max(dot(n, sun), 0.0);
  float fill = max(dot(n, -sun), 0.0) * 0.25;
  float top  = max(n.y, 0.0) * 0.18;
  vec3 base = hasTexture == 1 ? texture(map, vUv).rgb : vC.rgb;
  vec3 c = base * (0.22 + key * 0.95 + fill + top);
  // Linear to sRGB, like the rest of the engine: blending and lighting in
  // sRGB darkens the midpoint.
  outColor = vec4(pow(c, vec3(1.0 / 2.2)), 1.0);
}`;

function compile(gl, type, source) {
  const s = gl.createShader(type);
  gl.shaderSource(s, source);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
    throw new Error("shader: " + gl.getShaderInfoLog(s));
  }
  return s;
}

// --- leitor de GLB -----------------------------------------------------

const SIZE = { 5120: 1, 5121: 1, 5122: 2, 5123: 2, 5125: 4, 5126: 4 };
const ITEMS = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4, MAT4: 16 };
const ARRAY = { 5120: Int8Array, 5121: Uint8Array, 5122: Int16Array,
                  5123: Uint16Array, 5125: Uint32Array, 5126: Float32Array };

export function readGlb(bytes) {
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (dv.getUint32(0, true) !== 0x46546c67) throw new Error("not a GLB");
  let p = 12, json = null, bin = null;
  while (p < dv.byteLength) {
    const n = dv.getUint32(p, true), type = dv.getUint32(p + 4, true);
    const corpo = new Uint8Array(bytes.buffer, bytes.byteOffset + p + 8, n);
    if (type === 0x4e4f534a) json = JSON.parse(new TextDecoder().decode(corpo));
    else if (type === 0x004e4942) bin = corpo;
    p += 8 + n + ((4 - (n % 4)) % 4);
  }
  if (!json) throw new Error("GLB with no JSON");
  return { json, bin };
}

function readAccessor({ json, bin }, indice) {
  const a = json.accessors[indice];
  const v = json.bufferViews[a.bufferView];
  const items = ITEMS[a.type];
  const start = (v.byteOffset || 0) + (a.byteOffset || 0);
  const Kind = ARRAY[a.componentType];
  // `byteStride` only appears when the exporter interleaves attributes; ours
  // does not interleave, but a GLB from elsewhere may, and failing silently
  // here would give scrambled geometry instead of an error.
  if (v.byteStride && v.byteStride !== items * SIZE[a.componentType]) {
    throw new Error("a GLB with interleaved attributes is not supported here");
  }
  return new Kind(bin.buffer, bin.byteOffset + start, a.count * items);
}

// --- viewer -------------------------------------------------------------

export class Viewer {
  constructor(canvas) {
    this.canvas = canvas;
    this.gl = canvas.getContext("webgl2", { antialias: true, alpha: false });
    if (!this.gl) throw new Error("this browser has no WebGL2");
    const gl = this.gl;
    const prog = gl.createProgram();
    gl.attachShader(prog, compile(gl, gl.VERTEX_SHADER, VERT));
    gl.attachShader(prog, compile(gl, gl.FRAGMENT_SHADER, FRAG));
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
    this.orbit = { yaw: 0.6, height: 0.35, radius: 3, target: [0, 0, 0] };
    this.#controles();
  }

  async load(glbBytes) {
    const gl = this.gl;
    for (const p of this.pecas) gl.deleteVertexArray(p.vao);
    this.pecas = [];
    const glb = readGlb(glbBytes);
    const { json } = glb;

    // Textures, when there are any. The engine embeds the PNG in the GLB.
    const textures = await Promise.all((json.textures || []).map(async t => {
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
        const pos = readAccessor(glb, prim.attributes.POSITION);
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
          ? readAccessor(glb, prim.attributes.NORMAL) : new Float32Array(pos.length);
        this.#atributo(1, nrm, 3, gl.FLOAT, false);
        if (prim.attributes.COLOR_0 !== undefined) {
          const a = json.accessors[prim.attributes.COLOR_0];
          const color = readAccessor(glb, prim.attributes.COLOR_0);
          const items = ITEMS[a.type];
          // The engine writes colour as a normalized byte; the shader wants vec4,
          // so a missing alpha becomes 1.
          this.#atributo(2, color, items, a.componentType === 5126 ? gl.FLOAT : gl.UNSIGNED_BYTE,
                         a.componentType !== 5126, items === 3 ? [0, 0, 0, 1] : null);
        } else {
          gl.vertexAttrib4f(2, 0.75, 0.75, 0.78, 1);
        }
        if (prim.attributes.TEXCOORD_0 !== undefined) {
          this.#atributo(3, readAccessor(glb, prim.attributes.TEXCOORD_0), 2, gl.FLOAT, false);
        } else {
          gl.vertexAttrib2f(3, 0, 0);
        }
        const idx = readAccessor(glb, prim.indices);
        const eb = gl.createBuffer();
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, eb);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, idx, gl.STATIC_DRAW);
        gl.bindVertexArray(null);

        const mat = json.materials?.[prim.material];
        const iTex = mat?.pbrMetallicRoughness?.baseColorTexture?.index;
        this.pecas.push({
          vao, n: idx.length,
          type: idx.BYTES_PER_ELEMENT === 4 ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT,
          textura: iTex !== undefined ? textures[iTex] : null,
        });
      }
    }
    this.enquadrar(caixa);
    this.draw();
    return { pecas: this.pecas.length, caixa };
  }

  #atributo(lugar, data, items, type, normalize) {
    const gl = this.gl;
    const b = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, b);
    gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
    gl.enableVertexAttribArray(lugar);
    gl.vertexAttribPointer(lugar, items, type, normalize, 0, 0);
  }

  enquadrar(caixa) {
    const c = [0, 1, 2].map(k => (caixa.lo[k] + caixa.hi[k]) / 2);
    const extensao = Math.max(...[0, 1, 2].map(k => caixa.hi[k] - caixa.lo[k]), 1e-3);
    this.orbit.target = c;
    this.orbit.radius = extensao * 2.1;
  }

  #controles() {
    const c = this.canvas;
    let dragging = false, px = 0, py = 0;
    c.addEventListener("pointerdown", e => {
      dragging = true; px = e.clientX; py = e.clientY; c.setPointerCapture(e.pointerId);
    });
    c.addEventListener("pointerup", () => { dragging = false; });
    c.addEventListener("pointermove", e => {
      if (!dragging) return;
      this.orbit.yaw -= (e.clientX - px) * 0.008;
      // Height stops just short of the pole: exactly at the pole the "up"
      // vector is parallel to the view and the matrix degenerates.
      this.orbit.height = Math.max(-1.45, Math.min(1.45,
        this.orbit.height + (e.clientY - py) * 0.008));
      px = e.clientX; py = e.clientY;
      this.draw();
    });
    c.addEventListener("wheel", e => {
      e.preventDefault();
      this.orbit.radius *= Math.exp(e.deltaY * 0.0012);
      this.draw();
    }, { passive: false });
  }

  draw() {
    const gl = this.gl, c = this.canvas;
    const dpr = Math.min(devicePixelRatio || 1, 2);
    const w = Math.max(1, Math.round(c.clientWidth * dpr));
    const h = Math.max(1, Math.round(c.clientHeight * dpr));
    if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
    gl.viewport(0, 0, w, h);
    gl.clearColor(0.06, 0.07, 0.08, 1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    if (!this.pecas.length) return;

    const { yaw, height, radius, target } = this.orbit;
    const eye = [
      target[0] + radius * Math.cos(height) * Math.sin(yaw),
      target[1] + radius * Math.sin(height),
      target[2] + radius * Math.cos(height) * Math.cos(yaw),
    ];
    const view = lookAt(eye, target, [0, 1, 0]);
    const proj = perspective(0.8, w / h, radius * 0.01, radius * 100);
    const mvp = multiply(proj, view);

    gl.useProgram(this.prog);
    gl.uniformMatrix4fv(this.u.mvp, false, mvp);
    gl.uniformMatrix3fv(this.u.normal, false, [1,0,0, 0,1,0, 0,0,1]);
    gl.uniform3f(this.u.sol, 0.42, 0.72, 0.55);
    gl.uniform1i(this.u.mapa, 0);
    for (const p of this.pecas) {
      gl.uniform1i(this.u.temTextura, p.textura ? 1 : 0);
      if (p.textura) { gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, p.textura); }
      gl.bindVertexArray(p.vao);
      gl.drawElements(gl.TRIANGLES, p.n, p.type, 0);
    }
    gl.bindVertexArray(null);
  }
}

// --- matrizes, em coluna, as_ o WebGL quer ----------------------------

function lookAt(eye, target, up) {
  const z = normalize(sub(eye, target));
  const x = normalize(cross(up, z));
  const y = cross(z, x);
  return [x[0], y[0], z[0], 0, x[1], y[1], z[1], 0, x[2], y[2], z[2], 0,
          -ponto(x, eye), -ponto(y, eye), -ponto(z, eye), 1];
}
function perspective(fov, aspecto, perto, longe) {
  const f = 1 / Math.tan(fov / 2);
  return [f / aspecto, 0, 0, 0, 0, f, 0, 0, 0, 0, (longe + perto) / (perto - longe), -1,
          0, 0, (2 * longe * perto) / (perto - longe), 0];
}
function multiply(a, b) {
  const r = new Float32Array(16);
  for (let i = 0; i < 4; i++) for (let j = 0; j < 4; j++) {
    let s = 0;
    for (let k = 0; k < 4; k++) s += a[k * 4 + j] * b[i * 4 + k];
    r[i * 4 + j] = s;
  }
  return r;
}
const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const cross = (a, b) => [a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0]];
const ponto = (a, b) => a[0]*b[0] + a[1]*b[1] + a[2]*b[2];
const normalize = a => { const n = Math.hypot(...a) || 1; return [a[0]/n, a[1]/n, a[2]/n]; };
