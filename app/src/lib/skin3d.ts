// A Minecraft character in plain WebGL: a few textured boxes, no 3D library.
// Units are skin pixels; feet at y = 0, front towards +z, the player's right
// arm at -x.

type Vec3 = [number, number, number];
type Mat4 = Float32Array;

const VERT = `
attribute vec3 pos; attribute vec2 uv; attribute float shade;
uniform mat4 view; uniform mat4 part;
varying vec2 vUv; varying float vShade;
void main() { vUv = uv; vShade = shade; gl_Position = view * part * vec4(pos, 1.0); }`;
const FRAG = `
precision mediump float;
uniform sampler2D tex; uniform float solid;
varying vec2 vUv; varying float vShade;
void main() {
  vec4 c = texture2D(tex, vUv);
  if (solid > 0.5) c.a = 1.0;
  if (c.a < 0.02) discard;
  gl_FragColor = vec4(c.rgb * vShade, c.a);
}`;

/** One box, UV-mapped the way Minecraft lays out its textures. */
function box(out: number[], center: Vec3, size: Vec3, uv: [number, number], tex: [number, number], grow = 0, mirror = false) {
  const [w, h, d] = size;
  const [u, v] = uv;
  const [x, y, z] = [w / 2 + grow, h / 2 + grow, d / 2 + grow];
  // Each face: corners (top-left, top-right, bottom-right, bottom-left as seen
  // in the texture), texture rectangle, brightness.
  const faces: [Vec3[], [number, number, number, number], number][] = [
    [[[-x, y, z], [x, y, z], [x, -y, z], [-x, -y, z]], [u + d, v + d, w, h], 1], // front
    [[[x, y, -z], [-x, y, -z], [-x, -y, -z], [x, -y, -z]], [u + 2 * d + w, v + d, w, h], 0.9], // back
    [[[-x, y, -z], [-x, y, z], [-x, -y, z], [-x, -y, -z]], [u, v + d, d, h], 0.78], // player's right
    [[[x, y, z], [x, y, -z], [x, -y, -z], [x, -y, z]], [u + d + w, v + d, d, h], 0.78], // player's left
    [[[-x, y, -z], [x, y, -z], [x, y, z], [-x, y, z]], [u + d, v, w, d], 1], // top
    [[[-x, -y, -z], [x, -y, -z], [x, -y, z], [-x, -y, z]], [u + d + w, v, w, d], 0.6], // bottom
  ];
  for (const [c, [tu, tv, tw, th], shade] of faces) {
    // Stay just inside the rectangle, or edges pick up the pixel next to it.
    const e = 0.04;
    const uvs = [[tu + e, tv + e], [tu + tw - e, tv + e], [tu + tw - e, tv + th - e], [tu + e, tv + th - e]];
    for (const i of [0, 1, 2, 0, 2, 3]) {
      const px = mirror ? -c[i][0] : c[i][0];
      out.push(center[0] + px, center[1] + c[i][1], center[2] + c[i][2], uvs[i][0] / tex[0], uvs[i][1] / tex[1], shade);
    }
  }
}

function mul(a: Mat4, b: Mat4): Mat4 {
  const o = new Float32Array(16);
  for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) for (let k = 0; k < 4; k++) o[c * 4 + r] += a[k * 4 + r] * b[c * 4 + k];
  return o;
}
const translate = (x: number, y: number, z: number) => new Float32Array([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1]);
function rotX(a: number) {
  const [c, s] = [Math.cos(a), Math.sin(a)];
  return new Float32Array([1, 0, 0, 0, 0, c, s, 0, 0, -s, c, 0, 0, 0, 0, 1]);
}
function rotY(a: number) {
  const [c, s] = [Math.cos(a), Math.sin(a)];
  return new Float32Array([c, 0, -s, 0, 0, 1, 0, 0, s, 0, c, 0, 0, 0, 0, 1]);
}
function perspective(fov: number, aspect: number, near: number, far: number) {
  const f = 1 / Math.tan(fov / 2);
  const n = 1 / (near - far);
  return new Float32Array([f / aspect, 0, 0, 0, 0, f, 0, 0, 0, 0, (far + near) * n, -1, 0, 0, 2 * far * near * n, 0]);
}
/** Turn about the x axis around a joint. */
const joint = (p: Vec3, angle: number) => mul(translate(...p), mul(rotX(angle), translate(-p[0], -p[1], -p[2])));

type Part = { first: number; count: number; layer: "base" | "over" | "cape"; move: (swing: number) => Mat4 };

export interface Look {
  skin: HTMLImageElement | null;
  slim: boolean;
  cape: HTMLImageElement | null;
}

/** Old 64×32 skins with a completely filled hat area have no hat. */
export function hatIsEmpty(img: HTMLImageElement): boolean {
  if (img.naturalHeight !== 32) return false;
  const c = document.createElement("canvas");
  [c.width, c.height] = [64, 32];
  const g = c.getContext("2d", { willReadFrequently: true })!;
  g.drawImage(img, 0, 0);
  const d = g.getImageData(32, 0, 32, 16).data;
  for (let i = 3; i < d.length; i += 4) if (d[i] < 128) return false;
  return true;
}

export class SkinScene {
  private gl: WebGLRenderingContext;
  private prog: WebGLProgram;
  private buf: WebGLBuffer;
  private skinTex: WebGLTexture | null = null;
  private capeTex: WebGLTexture | null = null;
  private parts: Part[] = [];

  constructor(private canvas: HTMLCanvasElement) {
    const gl = canvas.getContext("webgl", { alpha: true, antialias: true });
    if (!gl) throw new Error("WebGL isn't available");
    this.gl = gl;
    const prog = gl.createProgram()!;
    for (const [type, src] of [[gl.VERTEX_SHADER, VERT], [gl.FRAGMENT_SHADER, FRAG]] as const) {
      const s = gl.createShader(type)!;
      gl.shaderSource(s, src);
      gl.compileShader(s);
      gl.attachShader(prog, s);
    }
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog) ?? "shader error");
    gl.useProgram(prog);
    this.prog = prog;
    this.buf = gl.createBuffer()!;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    for (const [name, n, at] of [["pos", 3, 0], ["uv", 2, 12], ["shade", 1, 20]] as const) {
      const l = gl.getAttribLocation(prog, name);
      gl.enableVertexAttribArray(l);
      gl.vertexAttribPointer(l, n, gl.FLOAT, false, 24, at);
    }
    gl.enable(gl.DEPTH_TEST);
    gl.enable(gl.BLEND);
    gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
  }

  private texture(old: WebGLTexture | null, img: HTMLImageElement | null) {
    const gl = this.gl;
    if (old) gl.deleteTexture(old);
    if (!img) return null;
    const t = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, t);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
    for (const p of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, p, gl.NEAREST);
    for (const p of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, p, gl.CLAMP_TO_EDGE);
    return t;
  }

  set({ skin, slim, cape }: Look) {
    const gl = this.gl;
    this.skinTex = this.texture(this.skinTex, skin);
    this.capeTex = this.texture(this.capeTex, cape);
    this.parts = [];
    const data: number[] = [];
    const add = (layer: Part["layer"], build: () => void, move: Part["move"] = () => translate(0, 0, 0)) => {
      const first = data.length / 6;
      build();
      this.parts.push({ first, count: data.length / 6 - first, layer, move });
    };
    if (skin) {
      const legacy = skin.naturalHeight === 32;
      const tex: [number, number] = [64, legacy ? 32 : 64];
      const arm = slim ? 3 : 4;
      const armX = 4 + arm / 2;
      const rArm = (s: number) => joint([-5, 22, 0], s);
      const lArm = (s: number) => joint([5, 22, 0], -s);
      const rLeg = (s: number) => joint([-2, 12, 0], -s);
      const lLeg = (s: number) => joint([2, 12, 0], s);
      const limb: Vec3 = [4, 12, 4];
      const armSize: Vec3 = [arm, 12, 4];
      add("base", () => box(data, [0, 28, 0], [8, 8, 8], [0, 0], tex));
      add("base", () => box(data, [0, 18, 0], [8, 12, 4], [16, 16], tex));
      add("base", () => box(data, [-armX, 18, 0], armSize, [40, 16], tex), rArm);
      add("base", () => box(data, [-2, 6, 0], limb, [0, 16], tex), rLeg);
      add("base", () => (legacy ? box(data, [armX, 18, 0], armSize, [40, 16], tex, 0, true) : box(data, [armX, 18, 0], armSize, [32, 48], tex)), lArm);
      add("base", () => (legacy ? box(data, [2, 6, 0], limb, [0, 16], tex, 0, true) : box(data, [2, 6, 0], limb, [16, 48], tex)), lLeg);
      if (!hatIsEmpty(skin)) add("over", () => box(data, [0, 28, 0], [8, 8, 8], [32, 0], tex, 0.5));
      if (!legacy) {
        add("over", () => box(data, [0, 18, 0], [8, 12, 4], [16, 32], tex, 0.25));
        add("over", () => box(data, [-armX, 18, 0], armSize, [40, 32], tex, 0.25), rArm);
        add("over", () => box(data, [armX, 18, 0], armSize, [48, 48], tex, 0.25), lArm);
        add("over", () => box(data, [-2, 6, 0], limb, [0, 32], tex, 0.25), rLeg);
        add("over", () => box(data, [2, 6, 0], limb, [0, 48], tex, 0.25), lLeg);
      }
    }
    if (cape) {
      // The cape's texture front faces away from the player.
      const hang = (s: number) => mul(joint([0, 24, -2.3], 0.14 + Math.abs(s) * 0.15), mul(translate(0, 16, -2.8), rotY(Math.PI)));
      add("cape", () => box(data, [0, 0, 0], [10, 16, 1], [0, 0], [64, 32]), hang);
    }
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(data), gl.STATIC_DRAW);
  }

  draw(yaw: number, pitch: number, swing: number) {
    const gl = this.gl;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const [w, h] = [Math.round(this.canvas.clientWidth * dpr), Math.round(this.canvas.clientHeight * dpr)];
    if (!w || !h) return;
    if (this.canvas.width !== w || this.canvas.height !== h) [this.canvas.width, this.canvas.height] = [w, h];
    gl.viewport(0, 0, w, h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    // Far enough that the whole body fits in either direction.
    const aspect = w / h;
    const dist = Math.max(20, 12 / aspect) / Math.tan(0.26) + 4;
    const cam = mul(translate(0, 0, -dist), mul(rotX(pitch), mul(rotY(yaw), translate(0, -16, 0))));
    gl.uniformMatrix4fv(gl.getUniformLocation(this.prog, "view"), false, mul(perspective(0.52, aspect, 5, 400), cam));
    const [part, solid] = [gl.getUniformLocation(this.prog, "part"), gl.getUniformLocation(this.prog, "solid")];
    for (const layer of ["base", "cape", "over"] as const) {
      const tex = layer === "cape" ? this.capeTex : this.skinTex;
      if (!tex) continue;
      gl.bindTexture(gl.TEXTURE_2D, tex);
      gl.uniform1f(solid, layer === "base" ? 1 : 0);
      for (const p of this.parts.filter((p) => p.layer === layer)) {
        gl.uniformMatrix4fv(part, false, p.move(swing));
        gl.drawArrays(gl.TRIANGLES, p.first, p.count);
      }
    }
  }

  dispose() {
    this.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
}
