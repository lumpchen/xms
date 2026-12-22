/**
 * Plays a slide transition on the graphics card. The backend sends the slides once as pictures plus the placement of
 * every layer at evenly spaced moments (see `ShowSession::transition_pack`); each screen frame only picks the moment
 * for the clock and draws triangles, so nothing crosses from the backend while it plays.
 */

const VS = `
attribute vec2 p; attribute vec2 uv; attribute float a;
varying vec2 vuv; varying float va;
void main(){ vuv = uv; va = a; gl_Position = vec4(p.x*2.0-1.0, 1.0-p.y*2.0, 0.0, 1.0); }`;

// straight-alpha pictures drawn premultiplied over black; solid sources use the colour uniform
const FS = `
precision mediump float;
uniform sampler2D tex; uniform vec4 solid; uniform float useTex;
varying vec2 vuv; varying float va;
void main(){
  vec4 c = useTex > 0.5 ? texture2D(tex, vuv) : solid;
  float al = c.a * va;
  gl_FragColor = vec4(c.rgb * al, al);
}`;

const contexts = new WeakMap<HTMLCanvasElement, WebGLRenderingContext | null>();
const programs = new WeakMap<WebGLRenderingContext, Map<string, WebGLProgram>>();

/** The canvas's graphics context, made once: the card keeps the compiled programs between transitions and builds. */
function glOf(canvas: HTMLCanvasElement): WebGLRenderingContext | null {
  if (!contexts.has(canvas)) {
    contexts.set(canvas, canvas.getContext("webgl", { alpha: false, antialias: false, premultipliedAlpha: false, powerPreference: "high-performance", desynchronized: true }));
  }
  return contexts.get(canvas) ?? null;
}

function program(gl: WebGLRenderingContext, vs: string, fs: string): WebGLProgram | null {
  let cache = programs.get(gl);
  if (!cache) programs.set(gl, (cache = new Map()));
  const key = vs + fs;
  const have = cache.get(key);
  if (have) return have;
  const sh = (type: number, src: string) => {
    const x = gl.createShader(type)!;
    gl.shaderSource(x, src);
    gl.compileShader(x);
    return x;
  };
  const prog = gl.createProgram()!;
  gl.attachShader(prog, sh(gl.VERTEX_SHADER, vs));
  gl.attachShader(prog, sh(gl.FRAGMENT_SHADER, fs));
  gl.linkProgram(prog);
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) return null;
  cache.set(key, prog);
  return prog;
}

type Layer = { tex: number; verts: Float32Array; index: Uint32Array | Uint16Array };

export type TransitionPlayer = {
  /** draws the moment `p` (0..1) */
  draw: (p: number) => void;
  dispose: () => void;
};

/** Reads a pack from the backend and uploads it; `null` when the pack is empty or the card cannot do it. */
export function startTransition(canvas: HTMLCanvasElement, pack: ArrayBuffer): TransitionPlayer | null {
  if (pack.byteLength < 12) return null;
  const words = new Uint32Array(pack);
  const floats = new Float32Array(pack);
  const gl = glOf(canvas);
  if (!gl) return null;
  const prog = program(gl, VS, FS);
  if (!prog) return null;
  gl.useProgram(prog);
  gl.activeTexture(gl.TEXTURE0);
  for (let i = 0; i < 8; i++) gl.disableVertexAttribArray(i);

  let o = 0;
  const w = words[o++];
  const h = words[o++];
  const n = words[o++];
  canvas.width = w;
  canvas.height = h;
  gl.viewport(0, 0, w, h);
  const textures = new Map<number, WebGLTexture>();
  const bytes = new Uint8Array(pack);
  for (let i = 0; i < n; i++) {
    const id = words[o++];
    const tex = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, bytes.subarray(o * 4, (o + w * h) * 4));
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    textures.set(id, tex);
    o += w * h;
  }

  // every frame's layers, uploaded to buffers up front
  const frames = words[o++];
  const buffers: { tex: number; vb: WebGLBuffer; ib: WebGLBuffer; count: number }[][] = [];
  for (let f = 0; f < frames; f++) {
    const nl = words[o++];
    const list: (typeof buffers)[number] = [];
    for (let l = 0; l < nl; l++) {
      const tex = words[o++];
      const nv = words[o++];
      const ni = words[o++];
      const layer: Layer = { tex, verts: floats.slice(o, o + nv * 5), index: new Uint16Array(words.slice(o + nv * 5, o + nv * 5 + ni * 3)) };
      o += nv * 5 + ni * 3;
      const vb = gl.createBuffer()!;
      gl.bindBuffer(gl.ARRAY_BUFFER, vb);
      gl.bufferData(gl.ARRAY_BUFFER, layer.verts, gl.STATIC_DRAW);
      const ib = gl.createBuffer()!;
      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ib);
      gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, layer.index, gl.STATIC_DRAW);
      list.push({ tex, vb, ib, count: ni * 3 });
    }
    buffers.push(list);
  }

  const aP = gl.getAttribLocation(prog, "p");
  const aUv = gl.getAttribLocation(prog, "uv");
  const aA = gl.getAttribLocation(prog, "a");
  const uSolid = gl.getUniformLocation(prog, "solid");
  const uUse = gl.getUniformLocation(prog, "useTex");
  gl.enable(gl.BLEND);
  gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);

  const draw = (p: number) => {
    gl.activeTexture(gl.TEXTURE0);
    const f = Math.min(frames - 1, Math.max(0, Math.round(p * (frames - 1))));
    gl.clearColor(0, 0, 0, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    for (const l of buffers[f] ?? []) {
      const t = textures.get(l.tex);
      if (t) {
        gl.bindTexture(gl.TEXTURE_2D, t);
        gl.uniform1f(uUse, 1);
      } else {
        gl.uniform1f(uUse, 0);
        gl.uniform4f(uSolid, l.tex === 7 ? 1 : 0, l.tex === 7 ? 1 : 0, l.tex === 7 ? 1 : 0, 1);
      }
      gl.bindBuffer(gl.ARRAY_BUFFER, l.vb);
      gl.enableVertexAttribArray(aP);
      gl.vertexAttribPointer(aP, 2, gl.FLOAT, false, 20, 0);
      gl.enableVertexAttribArray(aUv);
      gl.vertexAttribPointer(aUv, 2, gl.FLOAT, false, 20, 8);
      gl.enableVertexAttribArray(aA);
      gl.vertexAttribPointer(aA, 1, gl.FLOAT, false, 20, 16);
      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, l.ib);
      gl.drawElements(gl.TRIANGLES, l.count, gl.UNSIGNED_SHORT, 0);
    }
  };

  return {
    draw,
    dispose: () => {
      for (const list of buffers) for (const l of list) (gl.deleteBuffer(l.vb), gl.deleteBuffer(l.ib));
      for (const t of textures.values()) gl.deleteTexture(t);
    },
  };
}

const BVS = `
attribute vec2 c;
uniform vec2 S; uniform vec4 pic; uniform vec2 C; uniform vec2 off; uniform vec2 sc; uniform float rot; uniform vec2 loff;
uniform float phi; uniform vec2 wh;
varying vec2 vuv; varying vec2 loc;
mat2 R(float a){ float cs = cos(a); float sn = sin(a); return mat2(cs, sn, -sn, cs); }
void main(){
  vec2 p = pic.xy + c * pic.zw;          // the point of the slide this corner of the picture shows
  mat2 rp = R(phi);
  vec2 v = (p - C) * rp;                 // the same point in the shape's own axes (R(-phi) * (p - C))
  loc = (v + wh * 0.5) / max(wh, vec2(0.0001));
  vec2 v2 = (v + loff) * sc;
  v2 = R(rot) * v2;
  vec2 q = C + off + R(phi) * v2;
  vuv = c;
  gl_Position = vec4(q.x / S.x * 2.0 - 1.0, 1.0 - q.y / S.y * 2.0, 0.0, 1.0);
}`;

const BFS = `
precision mediump float;
uniform sampler2D tex; uniform sampler2D tex2; uniform float mixf; uniform float opacity; uniform vec4 clip; uniform float hasClip;
varying vec2 vuv; varying vec2 loc;
void main(){
  if (hasClip > 0.5 && (loc.x < clip.x || loc.y < clip.y || loc.x > clip.z || loc.y > clip.w)) discard;
  vec4 c = mix(texture2D(tex, vuv), texture2D(tex2, vuv), mixf);
  float al = c.a * opacity;
  gl_FragColor = vec4(c.rgb * al, al);
}`;

export type BuildPlayer = { draw: (sec: number) => void; dispose: () => void };

/**
 * Plays a build step on the graphics card: the slide's pictures (background, still shapes, each moving shape or
 * paragraph alone) are drawn in order, the moving ones placed by the step's state at the moment (see
 * `ShowSession::step_pack`). A shape that changes colour has pictures at five moments, mixed in pairs.
 */
export function startBuild(canvas: HTMLCanvasElement, pack: ArrayBuffer, duration: number): BuildPlayer | null {
  if (pack.byteLength < 20) return null;
  const words = new Uint32Array(pack);
  const floats = new Float32Array(pack);
  const gl = glOf(canvas);
  if (!gl) return null;
  const prog = program(gl, BVS, BFS);
  if (!prog) return null;
  gl.useProgram(prog);
  gl.activeTexture(gl.TEXTURE0);
  for (let i = 0; i < 8; i++) gl.disableVertexAttribArray(i);

  let o = 0;
  const n = words[o++];
  const sw = floats[o++];
  const shh = floats[o++];
  const bytes = new Uint8Array(pack);
  const textures: { tex: WebGLTexture; pic: number[] }[] = [];
  for (let i = 0; i < n; i++) {
    const w = words[o++];
    const h = words[o++];
    const pic = [floats[o], floats[o + 1], floats[o + 2], floats[o + 3]];
    o += 4;
    if (i === 0) {
      canvas.width = w;
      canvas.height = h;
      gl.viewport(0, 0, w, h);
    }
    const tex = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, bytes.subarray(o * 4, (o + w * h) * 4));
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    textures.push({ tex, pic });
    o += w * h;
  }
  const nl = words[o++];
  const layers: { tex: number; moving: boolean; g: number[] }[] = [];
  for (let i = 0; i < nl; i++) {
    layers.push({ moving: words[o] === 1, tex: words[o + 1], g: [floats[o + 2], floats[o + 3], floats[o + 4], floats[o + 5], floats[o + 6]] });
    o += 7;
  }
  const frames = words[o++];
  const nm = layers.filter((l) => l.moving).length;
  const PER = 16;
  const states = floats.slice(o, o + frames * nm * PER);

  const quad = gl.createBuffer()!;
  gl.bindBuffer(gl.ARRAY_BUFFER, quad);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
  const aC = gl.getAttribLocation(prog, "c");
  gl.enableVertexAttribArray(aC);
  gl.vertexAttribPointer(aC, 2, gl.FLOAT, false, 0, 0);
  const u = (name: string) => gl.getUniformLocation(prog, name);
  const U = Object.fromEntries(["S", "pic", "C", "off", "sc", "rot", "loff", "phi", "wh", "tex", "tex2", "mixf", "opacity", "clip", "hasClip"].map((k) => [k, u(k)]));
  gl.enable(gl.BLEND);
  gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
  gl.uniform2f(U.S, sw, shh);
  gl.uniform1i(U.tex, 0);
  gl.uniform1i(U.tex2, 1);

  const bind = (unit: number, i: number) => {
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, textures[i].tex);
  };
  const draw = (sec: number) => {
    const f = Math.min(frames - 1, Math.max(0, Math.round((sec / Math.max(duration, 1e-6)) * (frames - 1))));
    gl.clearColor(0, 0, 0, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    let m = 0;
    for (const l of layers) {
      const pic = textures[l.tex].pic;
      gl.uniform4f(U.pic, pic[0], pic[1], pic[2], pic[3]);
      if (l.moving) {
        const s = f * nm * PER + m * PER;
        m++;
        const op = states[s];
        if (op <= 0.001) continue;
        const [cx, cy, bw, bh, phi] = l.g;
        bind(0, states[s + 13]);
        bind(1, states[s + 14]);
        gl.uniform1f(U.mixf, states[s + 15]);
        gl.uniform2f(U.C, cx, cy);
        gl.uniform2f(U.off, states[s + 1], states[s + 2]);
        gl.uniform2f(U.sc, states[s + 3], states[s + 4]);
        gl.uniform1f(U.rot, (states[s + 5] * Math.PI) / 180);
        gl.uniform2f(U.loff, states[s + 11], states[s + 12]);
        gl.uniform1f(U.phi, (phi * Math.PI) / 180);
        gl.uniform2f(U.wh, bw, bh);
        gl.uniform1f(U.opacity, op);
        gl.uniform1f(U.hasClip, states[s + 6]);
        gl.uniform4f(U.clip, states[s + 7], states[s + 8], states[s + 9], states[s + 10]);
      } else {
        bind(0, l.tex);
        bind(1, l.tex);
        gl.uniform1f(U.mixf, 0);
        gl.uniform2f(U.C, 0, 0);
        gl.uniform2f(U.off, 0, 0);
        gl.uniform2f(U.sc, 1, 1);
        gl.uniform1f(U.rot, 0);
        gl.uniform2f(U.loff, 0, 0);
        gl.uniform1f(U.phi, 0);
        gl.uniform2f(U.wh, 1, 1);
        gl.uniform1f(U.opacity, 1);
        gl.uniform1f(U.hasClip, 0);
      }
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    }
  };
  return {
    draw,
    dispose: () => {
      gl.deleteBuffer(quad);
      for (const t of textures) gl.deleteTexture(t.tex);
    },
  };
}
