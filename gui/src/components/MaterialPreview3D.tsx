import { useEffect, useRef, useState } from "react";
import { assetPreviewUrl, LibraryItem } from "@/utils/tauri";

function resolveAssetPath(rootPath: string, relOrAbs: string): string {
  if (!relOrAbs) return "";
  if (/^(?:[A-Za-z]:[/\\]|\/)/.test(relOrAbs)) {
    return relOrAbs;
  }
  const cleanRoot = rootPath.replace(/[/\\]+$/, "");
  const cleanRel = relOrAbs.replace(/^[/\\]+/, "");
  return cleanRoot ? `${cleanRoot}/${cleanRel}` : cleanRel;
}

const VERT_SRC = `#version 300 es
precision highp float;
precision highp int;
in vec3 aPos;
in vec3 aNormal;
in vec2 aUv;
uniform mat4 uMvp;
uniform mat4 uModel;
uniform sampler2D uHeight;
uniform int uHasHeight;
uniform float uDispScale;
out vec3 vWorldPos;
out vec3 vNormal;
out vec2 vUv;
void main() {
  vec2 uv = aUv * vec2(2.0, 2.0);
  vec3 pos = aPos;
  if (uHasHeight == 1) {
    float h = textureLod(uHeight, uv, 0.0).r - 0.5;
    float poleFade = 1.0 - abs(aNormal.y) * 0.35;
    pos += aNormal * (h * uDispScale * poleFade);
  }
  vec4 wp = uModel * vec4(pos, 1.0);
  vWorldPos = wp.xyz;
  vNormal = mat3(uModel) * aNormal;
  vUv = uv;
  gl_Position = uMvp * vec4(pos, 1.0);
}`;

const FRAG_SRC = `#version 300 es
precision highp float;
precision highp int;
in vec3 vWorldPos;
in vec3 vNormal;
in vec2 vUv;
out vec4 outColor;

uniform sampler2D uBaseColor;
uniform sampler2D uRoughness;
uniform sampler2D uNormal;
uniform sampler2D uMetallic;
uniform sampler2D uAo;
uniform sampler2D uHeight;
uniform sampler2D uOrm;
uniform sampler2D uEnvMap;
uniform sampler2D uAlpha;
uniform sampler2D uEmission;

uniform int uHasBase;
uniform int uHasRough;
uniform int uHasNorm;
uniform int uHasMetal;
uniform int uHasAo;
uniform int uHasHeight;
uniform int uHasOrm;
uniform int uHasAlpha;
uniform int uAlphaFromBase;
uniform int uHasEmission;
uniform int uFlipNormalY;
uniform float uDefaultMetal;
uniform float uUniformRough;
uniform float uUniformMetal;
uniform float uUniformAo;
uniform float uUniformAlpha;
uniform vec3 uCamPos;

const float PI = 3.14159265359;

vec3 getNormal(vec3 N, vec3 V) {
  vec3 Nn = normalize(N);
  float edgeFade = smoothstep(0.02, 0.25, max(dot(Nn, V), 0.0));
  vec3 up = abs(Nn.y) < 0.999 ? vec3(0.0, 1.0, 0.0) : vec3(1.0, 0.0, 0.0);
  vec3 T = normalize(cross(up, Nn));
  vec3 B = cross(Nn, T);

  if (uHasNorm == 1) {
    vec3 mapN = texture(uNormal, vUv).xyz * 2.0 - 1.0;
    if (uFlipNormalY == 1) {
      mapN.y = -mapN.y;
    }
    mapN.xy *= edgeFade;
    return normalize(T * mapN.x + B * mapN.y + Nn * mapN.z);
  }
  if (uHasHeight == 1) {
    float e = 0.0025;
    float hL = texture(uHeight, vUv - vec2(e, 0.0)).r;
    float hR = texture(uHeight, vUv + vec2(e, 0.0)).r;
    float hD = texture(uHeight, vUv - vec2(0.0, e)).r;
    float hU = texture(uHeight, vUv + vec2(0.0, e)).r;
    vec3 mapN = normalize(vec3((hL - hR) * 3.5 * edgeFade, (hD - hU) * 3.5 * edgeFade, 1.0));
    return normalize(T * mapN.x + B * mapN.y + Nn * mapN.z);
  }
  return Nn;
}

float DistributionGGX(vec3 N, vec3 H, float roughness) {
  float a = roughness * roughness;
  float a2 = a * a;
  float NdotH = max(dot(N, H), 0.0);
  float denom = (NdotH * NdotH * (a2 - 1.0) + 1.0);
  return a2 / (PI * denom * denom + 1e-5);
}

float GeometrySchlickGGX(float NdotV, float roughness) {
  float r = roughness + 1.0;
  float k = (r * r) / 8.0;
  return NdotV / (NdotV * (1.0 - k) + k + 1e-5);
}

float GeometrySmith(vec3 N, vec3 V, vec3 L, float roughness) {
  return GeometrySchlickGGX(max(dot(N, V), 0.0), roughness) *
         GeometrySchlickGGX(max(dot(N, L), 0.0), roughness);
}

vec3 fresnelSchlick(float cosTheta, vec3 F0) {
  return F0 + (1.0 - F0) * pow(clamp(1.0 - cosTheta, 0.0, 1.0), 5.0);
}

vec3 fresnelSchlickRoughness(float cosTheta, vec3 F0, float roughness) {
  return F0 + (max(vec3(1.0 - roughness), F0) - F0) * pow(clamp(1.0 - cosTheta, 0.0, 1.0), 5.0);
}

vec3 sampleStudioHdri(vec3 dir, float lod) {
  vec3 d = normalize(dir);
  float u = atan(d.z, d.x) / (2.0 * PI) + 0.5;
  float v = 0.5 - asin(clamp(d.y, -1.0, 1.0)) / PI;
  vec3 enc = textureLod(uEnvMap, vec2(u, v), lod).rgb;
  return enc / max(vec3(1.0) - enc, vec3(0.08));
}

vec3 acesToneMap(vec3 x) {
  float a = 2.51;
  float b = 0.03;
  float c = 2.43;
  float d = 0.59;
  float e = 0.14;
  return clamp((x * (a * x + b)) / (x * (c * x + d) + e), 0.0, 1.0);
}

vec3 evalLight(vec3 N, vec3 V, vec3 L, vec3 radiance, vec3 albedo, float roughness, float metallic, vec3 F0) {
  vec3 H = normalize(V + L);
  float NDF = DistributionGGX(N, H, roughness);
  float G = GeometrySmith(N, V, L, roughness);
  vec3 F = fresnelSchlick(max(dot(H, V), 0.0), F0);
  vec3 spec = (NDF * G * F) / (4.0 * max(dot(N, V), 0.0) * max(dot(N, L), 0.0) + 1e-4);
  vec3 kD = (1.0 - F) * (1.0 - metallic);
  float NdotL = max(dot(N, L), 0.0);
  return (kD * albedo / PI + spec) * radiance * NdotL;
}

void main() {
  vec4 baseSample = uHasBase == 1 ? texture(uBaseColor, vUv) : vec4(0.45, 0.45, 0.45, 1.0);
  float alpha = 1.0;
  if (uUniformAlpha >= 0.0) {
    alpha = uUniformAlpha;
  } else if (uAlphaFromBase == 1) {
    alpha = baseSample.a;
  } else if (uHasAlpha == 1) {
    vec4 alphaSample = texture(uAlpha, vUv);
    alpha = alphaSample.a < 0.99 ? alphaSample.a : alphaSample.r;
  } else if (uHasBase == 1) {
    alpha = baseSample.a;
  }
  if (alpha < 0.12) discard;

  vec3 albedo = uHasBase == 1 ? pow(baseSample.rgb, vec3(2.2)) : vec3(0.45);
  vec3 ormSample = uHasOrm == 1 ? texture(uOrm, vUv).rgb : vec3(1.0, 0.42, uDefaultMetal);
  float roughnessRaw = uUniformRough >= 0.0
    ? uUniformRough
    : (uHasRough == 1 ? texture(uRoughness, vUv).r : (uHasOrm == 1 ? ormSample.g : 0.42));
  float roughness = clamp(roughnessRaw, 0.06, 1.0);
  float metallic = clamp(
    uUniformMetal >= 0.0
      ? uUniformMetal
      : (uHasMetal == 1 ? texture(uMetallic, vUv).r : (uHasOrm == 1 ? ormSample.b : uDefaultMetal)),
    0.0,
    1.0
  );
  float ao = clamp(
    uUniformAo >= 0.0
      ? uUniformAo
      : (uHasAo == 1 ? texture(uAo, vUv).r : (uHasOrm == 1 ? ormSample.r : 1.0)),
    0.0,
    1.0
  );
  vec3 emission = uHasEmission == 1 ? pow(texture(uEmission, vUv).rgb, vec3(2.2)) * 1.6 : vec3(0.0);

  vec3 V = normalize(uCamPos - vWorldPos);
  vec3 N = getNormal(vNormal, V);
  vec3 F0 = mix(vec3(0.04), albedo, metallic);

  vec3 Lo = vec3(0.0);
  Lo += evalLight(N, V, normalize(vec3(1.8, 2.2, 2.5)), vec3(2.8, 2.75, 2.65), albedo, roughness, metallic, F0);
  Lo += evalLight(N, V, normalize(vec3(-2.4, 0.6, 1.6)), vec3(0.85, 0.95, 1.15), albedo, roughness, metallic, F0);
  Lo += evalLight(N, V, normalize(vec3(-0.4, 1.8, -2.5)), vec3(1.5, 1.55, 1.65), albedo, roughness, metallic, F0);

  vec3 R = reflect(-V, N);
  float NdotV = max(dot(N, V), 0.0);
  vec3 Fenv = fresnelSchlickRoughness(NdotV, F0, roughness);
  vec3 kD_ibl = (1.0 - Fenv) * (1.0 - metallic);
  vec3 irradiance = sampleStudioHdri(N, 5.5);
  vec3 prefiltered = sampleStudioHdri(R, roughness * 5.8);
  vec3 ambient = (kD_ibl * albedo * irradiance * 0.42 + Fenv * prefiltered * (0.95 - roughness * 0.35)) * ao;

  vec3 color = acesToneMap(ambient + Lo + emission);
  color = pow(color, vec3(1.0 / 2.2));
  outColor = vec4(color, 1.0);
}`;

function createSphere(latSeg = 128, lonSeg = 160) {
  const pos: number[] = [];
  const norm: number[] = [];
  const uv: number[] = [];
  const idx: number[] = [];

  for (let y = 0; y <= latSeg; y++) {
    const v = y / latSeg;
    const theta = v * Math.PI;
    for (let x = 0; x <= lonSeg; x++) {
      const u = x / lonSeg;
      const phi = u * Math.PI * 2;
      const nx = -Math.cos(phi) * Math.sin(theta);
      const ny = Math.cos(theta);
      const nz = Math.sin(phi) * Math.sin(theta);
      pos.push(nx, ny, nz);
      norm.push(nx, ny, nz);
      uv.push(u, 1 - v);
    }
  }
  for (let y = 0; y < latSeg; y++) {
    for (let x = 0; x < lonSeg; x++) {
      const a = y * (lonSeg + 1) + x;
      const b = a + lonSeg + 1;
      idx.push(a, b, a + 1, b, b + 1, a + 1);
    }
  }
  return {
    pos: new Float32Array(pos),
    norm: new Float32Array(norm),
    uv: new Float32Array(uv),
    idx: new Uint16Array(idx),
  };
}

function mat4Perspective(fovRad: number, aspect: number, near: number, far: number) {
  const f = 1.0 / Math.tan(fovRad / 2);
  const nf = 1 / (near - far);
  return new Float32Array([
    f / aspect, 0, 0, 0,
    0, f, 0, 0,
    0, 0, (far + near) * nf, -1,
    0, 0, 2 * far * near * nf, 0,
  ]);
}

function mat4LookAt(eye: [number, number, number]) {
  const z = normalize3(eye);
  const x = normalize3([z[2], 0, -z[0]]);
  const y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
  return new Float32Array([
    x[0], y[0], z[0], 0,
    x[1], y[1], z[1], 0,
    x[2], y[2], z[2], 0,
    -(x[0] * eye[0] + x[1] * eye[1] + x[2] * eye[2]),
    -(y[0] * eye[0] + y[1] * eye[1] + y[2] * eye[2]),
    -(z[0] * eye[0] + z[1] * eye[1] + z[2] * eye[2]),
    1,
  ]);
}

function normalize3(v: number[]): [number, number, number] {
  const len = Math.hypot(v[0], v[1], v[2]) || 1;
  return [v[0] / len, v[1] / len, v[2] / len];
}

function mulMat4(a: Float32Array, b: Float32Array) {
  const out = new Float32Array(16);
  for (let c = 0; c < 4; c++) {
    for (let r = 0; r < 4; r++) {
      out[c * 4 + r] =
        a[0 * 4 + r] * b[c * 4 + 0] +
        a[1 * 4 + r] * b[c * 4 + 1] +
        a[2 * 4 + r] * b[c * 4 + 2] +
        a[3 * 4 + r] * b[c * 4 + 3];
    }
  }
  return out;
}

function rotYMat4(angle: number) {
  const c = Math.cos(angle);
  const s = Math.sin(angle);
  return new Float32Array([c, 0, -s, 0, 0, 1, 0, 0, s, 0, c, 0, 0, 0, 0, 1]);
}

function loadImage(url: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => resolve(img);
    img.onerror = reject;
    img.src = url;
  });
}

function uploadTex(gl: WebGL2RenderingContext, unit: number, img?: HTMLImageElement) {
  const tex = gl.createTexture();
  gl.activeTexture(gl.TEXTURE0 + unit);
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.REPEAT);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.REPEAT);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  if (img) {
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
    gl.generateMipmap(gl.TEXTURE_2D);
  } else {
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([128, 128, 128, 255]));
  }
  return tex;
}

function uploadStudioHdri(gl: WebGL2RenderingContext, unit: number) {
  const W = 256;
  const H = 128;
  const data = new Uint8Array(W * H * 4);
  const norm = (x: number, y: number, z: number): [number, number, number] => {
    const l = Math.hypot(x, y, z) || 1;
    return [x / l, y / l, z / l];
  };
  const keyDir = norm(1.2, 1.05, 1.35);
  const fillDir = norm(-1.5, 0.45, 0.95);
  const rimDir = norm(-0.15, 1.75, -1.25);

  for (let y = 0; y < H; y++) {
    const v = (y + 0.5) / H;
    const theta = (0.5 - v) * Math.PI;
    const cosT = Math.cos(theta);
    const dy = Math.sin(theta);
    for (let x = 0; x < W; x++) {
      const u = (x + 0.5) / W;
      const phi = (u - 0.5) * Math.PI * 2;
      const dx = Math.cos(phi) * cosT;
      const dz = Math.sin(phi) * cosT;

      const sky = Math.max(0, Math.min(1, dy * 0.5 + 0.5));
      let r = 0.07 + 0.16 * sky;
      let g = 0.075 + 0.17 * sky;
      let b = 0.09 + 0.21 * sky;

      const dKey = Math.max(0, dx * keyDir[0] + dy * keyDir[1] + dz * keyDir[2]);
      const keyBox = Math.pow(dKey, 18) * 6.5 + Math.pow(dKey, 4) * 0.55;
      r += keyBox * 1.05;
      g += keyBox * 0.98;
      b += keyBox * 0.9;

      const dFill = Math.max(0, dx * fillDir[0] + dy * fillDir[1] + dz * fillDir[2]);
      const fillBox = Math.pow(dFill, 12) * 3.2 + Math.pow(dFill, 3) * 0.35;
      r += fillBox * 0.78;
      g += fillBox * 0.9;
      b += fillBox * 1.15;

      const dRim = Math.max(0, dx * rimDir[0] + dy * rimDir[1] + dz * rimDir[2]);
      const rimBox = Math.pow(dRim, 24) * 5.2;
      r += rimBox * 0.98;
      g += rimBox * 1.0;
      b += rimBox * 1.08;

      const idx = (y * W + x) * 4;
      data[idx] = Math.min(255, Math.round((r / (1 + r)) * 255));
      data[idx + 1] = Math.min(255, Math.round((g / (1 + g)) * 255));
      data[idx + 2] = Math.min(255, Math.round((b / (1 + b)) * 255));
      data[idx + 3] = 255;
    }
  }

  const tex = gl.createTexture();
  gl.activeTexture(gl.TEXTURE0 + unit);
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.REPEAT);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, W, H, 0, gl.RGBA, gl.UNSIGNED_BYTE, data);
  gl.generateMipmap(gl.TEXTURE_2D);
  return tex;
}

const PASS_SPECS = [
  ["BASE_COLOR", "uBaseColor", "uHasBase", 0],
  ["ROUGHNESS", "uRoughness", "uHasRough", 1],
  ["NORMAL", "uNormal", "uHasNorm", 2],
  ["METALLIC", "uMetallic", "uHasMetal", 3],
  ["AMBIENT_OCLUSION", "uAo", "uHasAo", 4],
  ["HEIGHT", "uHeight", "uHasHeight", 5],
  ["ORM", "uOrm", "uHasOrm", 6],
  ["ALPHA", "uAlpha", "uHasAlpha", 8],
  ["EMISSION", "uEmission", "uHasEmission", 9],
] as const;

function applyMaterialUniforms(
  gl: WebGL2RenderingContext,
  prog: WebGLProgram,
  item: LibraryItem,
) {
  const normalRel = item.texture_overrides["NORMAL"] || "";
  const flipNormalY = /(?:_dx|normaldx|nor_dx)/i.test(normalRel) ? 1 : 0;
  const baseRel = item.texture_overrides["BASE_COLOR"] || "";
  const alphaRel = item.texture_overrides["ALPHA"] || "";
  const alphaFromBase = baseRel && alphaRel && baseRel === alphaRel ? 1 : 0;
  const um = item.uniform_maps || {};

  gl.uniform1i(gl.getUniformLocation(prog, "uFlipNormalY"), flipNormalY);
  gl.uniform1i(gl.getUniformLocation(prog, "uAlphaFromBase"), alphaFromBase);
  gl.uniform1f(gl.getUniformLocation(prog, "uDefaultMetal"), item.material_type === "metal" ? 0.92 : 0.0);
  gl.uniform1f(gl.getUniformLocation(prog, "uDispScale"), 0.055);
  gl.uniform1f(gl.getUniformLocation(prog, "uUniformRough"), um["ROUGHNESS"] ?? -1.0);
  gl.uniform1f(gl.getUniformLocation(prog, "uUniformMetal"), um["METALLIC"] ?? -1.0);
  gl.uniform1f(gl.getUniformLocation(prog, "uUniformAo"), um["AMBIENT_OCLUSION"] ?? -1.0);
  gl.uniform1f(gl.getUniformLocation(prog, "uUniformAlpha"), um["ALPHA"] ?? -1.0);
}

interface MaterialPreview3DProps {
  item: LibraryItem;
  onCanvasReady?: (getDataUrl: () => string | null) => void;
}

function compileProgram(gl: WebGL2RenderingContext): WebGLProgram {
  const compile = (type: number, src: string) => {
    const s = gl.createShader(type);
    if (!s) throw new Error("Failed to create shader");
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
      const msg = gl.getShaderInfoLog(s) || "Shader compile error";
      gl.deleteShader(s);
      throw new Error(msg);
    }
    return s;
  };

  let vs: WebGLShader | null = null;
  let fs: WebGLShader | null = null;
  try {
    vs = compile(gl.VERTEX_SHADER, VERT_SRC);
    fs = compile(gl.FRAGMENT_SHADER, FRAG_SRC);
    const prog = gl.createProgram();
    if (!prog) throw new Error("Failed to create WebGL program");
    gl.attachShader(prog, vs);
    gl.attachShader(prog, fs);
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
      const msg = gl.getProgramInfoLog(prog) || "Program link failed";
      gl.deleteProgram(prog);
      throw new Error(msg);
    }
    return prog;
  } finally {
    if (vs) gl.deleteShader(vs);
    if (fs) gl.deleteShader(fs);
  }
}

export function MaterialPreview3D({ item, onCanvasReady }: MaterialPreview3DProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const onCanvasReadyRef = useRef(onCanvasReady);
  onCanvasReadyRef.current = onCanvasReady;
  const rotRef = useRef({ yaw: 0.4, pitch: 0.25, dist: 3.25, dragging: false, lastX: 0, lastY: 0 });
  const drawRef = useRef<(() => void) | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    onCanvasReadyRef.current?.(() => canvas.toDataURL("image/png"));

    const gl = canvas.getContext("webgl2", { antialias: true, preserveDrawingBuffer: true });
    if (!gl) {
      setError("WebGL2 unavailable");
      setLoading(false);
      return;
    }

    let cancelled = false;
    setLoading(true);
    setError(null);

    const textures: WebGLTexture[] = [];
    const buffers: WebGLBuffer[] = [];
    let prog: WebGLProgram | null = null;
    let vao: WebGLVertexArrayObject | null = null;

    try {
      prog = compileProgram(gl);
      gl.useProgram(prog);

      const sphere = createSphere();
      vao = gl.createVertexArray();
      gl.bindVertexArray(vao);

      const bindBuf = (data: Float32Array, name: string, size: number) => {
        const b = gl.createBuffer();
        if (!b) return;
        buffers.push(b);
        gl.bindBuffer(gl.ARRAY_BUFFER, b);
        gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
        const loc = gl.getAttribLocation(prog!, name);
        if (loc >= 0) {
          gl.enableVertexAttribArray(loc);
          gl.vertexAttribPointer(loc, size, gl.FLOAT, false, 0, 0);
        }
      };
      bindBuf(sphere.pos, "aPos", 3);
      bindBuf(sphere.norm, "aNormal", 3);
      bindBuf(sphere.uv, "aUv", 2);

      const eb = gl.createBuffer();
      if (eb) {
        buffers.push(eb);
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, eb);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, sphere.idx, gl.STATIC_DRAW);
      }

      const envTex = uploadStudioHdri(gl, 7);
      if (envTex) textures.push(envTex);
      gl.uniform1i(gl.getUniformLocation(prog, "uEnvMap"), 7);

      const idxLen = sphere.idx.length;
      const activeProg = prog;

      const draw = () => {
        if (cancelled) return;
        gl.viewport(0, 0, canvas.width, canvas.height);
        gl.clearColor(0.039, 0.043, 0.051, 1.0); // #0a0b0d
        gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
        gl.enable(gl.DEPTH_TEST);

        const { yaw, pitch, dist } = rotRef.current;
        const cam: [number, number, number] = [
          Math.sin(yaw) * Math.cos(pitch) * dist,
          Math.sin(pitch) * dist,
          Math.cos(yaw) * Math.cos(pitch) * dist,
        ];
        const proj = mat4Perspective((40 * Math.PI) / 180, canvas.width / canvas.height, 0.1, 20);
        const view = mat4LookAt(cam);
        const model = rotYMat4(0);
        const mvp = mulMat4(mulMat4(proj, view), model);

        gl.useProgram(activeProg);
        gl.uniformMatrix4fv(gl.getUniformLocation(activeProg, "uMvp"), false, mvp);
        gl.uniformMatrix4fv(gl.getUniformLocation(activeProg, "uModel"), false, model);
        gl.uniform3fv(gl.getUniformLocation(activeProg, "uCamPos"), cam);
        applyMaterialUniforms(gl, activeProg, item);

        gl.bindVertexArray(vao);
        gl.drawElements(gl.TRIANGLES, idxLen, gl.UNSIGNED_SHORT, 0);
      };

      drawRef.current = draw;

      Promise.all(
        PASS_SPECS.map(async ([key, texUniform, hasUniform, unit]) => {
          const rel =
            key === "HEIGHT"
              ? item.texture_overrides["DISPLACEMENT"] || item.texture_overrides["HEIGHT"]
              : item.texture_overrides[key];
          const resolved = rel ? resolveAssetPath(item.root_path, rel) : "";
          const url = resolved ? assetPreviewUrl(resolved, false) : null;
          let img: HTMLImageElement | undefined;
          if (url) {
            try {
              img = await loadImage(url);
            } catch {
              img = undefined;
            }
          }
          if (cancelled) return;
          const tex = uploadTex(gl, unit, img);
          if (tex) textures.push(tex);
          gl.useProgram(activeProg);
          gl.uniform1i(gl.getUniformLocation(activeProg, texUniform), unit);
          gl.uniform1i(gl.getUniformLocation(activeProg, hasUniform), img ? 1 : 0);
        }),
      ).then(() => {
        if (!cancelled) {
          setLoading(false);
          draw();
        }
      });
    } catch (e) {
      setError(e instanceof Error ? e.message : "WebGL PBR init failed");
      setLoading(false);
    }

    const onMove = (e: PointerEvent) => {
      if (!rotRef.current.dragging) return;
      const dx = e.clientX - rotRef.current.lastX;
      const dy = e.clientY - rotRef.current.lastY;
      rotRef.current.lastX = e.clientX;
      rotRef.current.lastY = e.clientY;
      rotRef.current.yaw += dx * 0.012;
      rotRef.current.pitch = Math.max(-1.2, Math.min(1.2, rotRef.current.pitch + dy * 0.012));
      drawRef.current?.();
    };
    const onUp = () => {
      rotRef.current.dragging = false;
    };
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      rotRef.current.dist = Math.max(1.8, Math.min(6.0, rotRef.current.dist + e.deltaY * 0.0025));
      drawRef.current?.();
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
    canvas.addEventListener("wheel", onWheel, { passive: false });

    return () => {
      cancelled = true;
      drawRef.current = null;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      canvas.removeEventListener("wheel", onWheel);
      for (const t of textures) gl.deleteTexture(t);
      for (const b of buffers) gl.deleteBuffer(b);
      if (vao) gl.deleteVertexArray(vao);
      if (prog) gl.deleteProgram(prog);
    };
  }, [item]);

  return (
    <div className="relative w-full h-full select-none">
      <canvas
        ref={canvasRef}
        width={512}
        height={512}
        onPointerDown={(e) => {
          rotRef.current.dragging = true;
          rotRef.current.lastX = e.clientX;
          rotRef.current.lastY = e.clientY;
        }}
        onDoubleClick={() => {
          rotRef.current.yaw = 0.4;
          rotRef.current.pitch = 0.25;
          rotRef.current.dist = 3.25;
          drawRef.current?.();
        }}
        className="w-full h-full cursor-grab active:cursor-grabbing"
      />
      {loading && (
        <div className="absolute inset-0 flex items-center justify-center bg-[#0a0b0d]/80 text-[11px] text-zinc-400">
          Rendering PBR...
        </div>
      )}
      {error && (
        <div className="absolute inset-0 flex items-center justify-center bg-[#0a0b0d]/90 text-[11px] text-red-400 px-3 text-center">
          {error}
        </div>
      )}
      <span className="pointer-events-none absolute bottom-2 left-2 text-[10px] text-zinc-500">
        Drag to orbit · Scroll to zoom · Double-click reset
      </span>
    </div>
  );
}

// Shared offscreen WebGL2 context for fast batch thumbnail rendering
let offscreenCtx: {
  canvas: HTMLCanvasElement;
  gl: WebGL2RenderingContext;
  prog: WebGLProgram;
  vao: WebGLVertexArrayObject;
  idxLen: number;
} | null = null;

function getOffscreenRenderer() {
  if (offscreenCtx) return offscreenCtx;
  const canvas = document.createElement("canvas");
  canvas.width = 256;
  canvas.height = 256;
  const gl = canvas.getContext("webgl2", { antialias: true, preserveDrawingBuffer: true });
  if (!gl) return null;

  const buffers: WebGLBuffer[] = [];
  let prog: WebGLProgram | null = null;
  let vao: WebGLVertexArrayObject | null = null;

  try {
    prog = compileProgram(gl);
    gl.useProgram(prog);

    const sphere = createSphere(128, 160);
    vao = gl.createVertexArray();
    if (!vao) throw new Error("Failed to create VAO");
    gl.bindVertexArray(vao);

    const activeProg = prog;
    const bindBuf = (data: Float32Array, name: string, size: number) => {
      const b = gl.createBuffer();
      if (!b) throw new Error("Failed to create buffer");
      buffers.push(b);
      gl.bindBuffer(gl.ARRAY_BUFFER, b);
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
      const loc = gl.getAttribLocation(activeProg, name);
      if (loc >= 0) {
        gl.enableVertexAttribArray(loc);
        gl.vertexAttribPointer(loc, size, gl.FLOAT, false, 0, 0);
      }
    };
    bindBuf(sphere.pos, "aPos", 3);
    bindBuf(sphere.norm, "aNormal", 3);
    bindBuf(sphere.uv, "aUv", 2);
    const eb = gl.createBuffer();
    if (!eb) throw new Error("Failed to create index buffer");
    buffers.push(eb);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, eb);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, sphere.idx, gl.STATIC_DRAW);

    offscreenCtx = { canvas, gl, prog, vao, idxLen: sphere.idx.length };
    return offscreenCtx;
  } catch (e) {
    console.error("MaterialPreview3D offscreen init error:", e);
    for (const b of buffers) gl.deleteBuffer(b);
    if (vao) gl.deleteVertexArray(vao);
    if (prog) gl.deleteProgram(prog);
    return null;
  }
}

/** Render a clean 256x256 WebGL2 PBR shaderball PNG data URL for a material item. */
export async function renderMaterialThumbnail(item: LibraryItem): Promise<string | null> {
  const ctx = getOffscreenRenderer();
  if (!ctx) return null;
  const { canvas, gl, prog, vao, idxLen } = ctx;
  gl.useProgram(prog);

  const envTex = uploadStudioHdri(gl, 7);
  gl.uniform1i(gl.getUniformLocation(prog, "uEnvMap"), 7);

  const textures: (WebGLTexture | null)[] = [envTex];
  await Promise.all(
    PASS_SPECS.map(async ([key, texUniform, hasUniform, unit]) => {
      const rel =
        key === "HEIGHT"
          ? item.texture_overrides["DISPLACEMENT"] || item.texture_overrides["HEIGHT"]
          : item.texture_overrides[key];
      const resolved = rel ? resolveAssetPath(item.root_path, rel) : "";
      const url = resolved ? assetPreviewUrl(resolved, true) : null;
      let img: HTMLImageElement | undefined;
      if (url) {
        try {
          img = await loadImage(url);
        } catch {
          img = undefined;
        }
      }
      textures.push(uploadTex(gl, unit, img));
      gl.uniform1i(gl.getUniformLocation(prog, texUniform), unit);
      gl.uniform1i(gl.getUniformLocation(prog, hasUniform), img ? 1 : 0);
    }),
  );

  gl.viewport(0, 0, 256, 256);
  gl.clearColor(0.047, 0.051, 0.063, 1.0);
  gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
  gl.enable(gl.DEPTH_TEST);

  const yaw = 0.4;
  const pitch = 0.25;
  const dist = 3.25;
  const cam: [number, number, number] = [
    Math.sin(yaw) * Math.cos(pitch) * dist,
    Math.sin(pitch) * dist,
    Math.cos(yaw) * Math.cos(pitch) * dist,
  ];
  const proj = mat4Perspective((40 * Math.PI) / 180, 1, 0.1, 20);
  const view = mat4LookAt(cam);
  const model = rotYMat4(0);
  const mvp = mulMat4(mulMat4(proj, view), model);

  gl.uniformMatrix4fv(gl.getUniformLocation(prog, "uMvp"), false, mvp);
  gl.uniformMatrix4fv(gl.getUniformLocation(prog, "uModel"), false, model);
  gl.uniform3fv(gl.getUniformLocation(prog, "uCamPos"), cam);
  applyMaterialUniforms(gl, prog, item);

  gl.bindVertexArray(vao);
  gl.drawElements(gl.TRIANGLES, idxLen, gl.UNSIGNED_SHORT, 0);

  for (const t of textures) {
    if (t) gl.deleteTexture(t);
  }
  return canvas.toDataURL("image/png");
}
