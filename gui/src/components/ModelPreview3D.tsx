import { useEffect, useRef, useState } from "react";
import { assetMeshUrl, LibraryItem } from "@/utils/tauri";

function resolveAssetPath(rootPath: string, relOrAbs: string): string {
  if (!relOrAbs) return "";
  if (/^(?:[A-Za-z]:[/\\]|\/)/.test(relOrAbs)) {
    return relOrAbs;
  }
  const cleanRoot = rootPath.replace(/[/\\]+$/, "");
  const cleanRel = relOrAbs.replace(/^[/\\]+/, "");
  return cleanRoot ? `${cleanRoot}/${cleanRel}` : cleanRel;
}

function resolveSiblingPath(baseFilePath: string, relativeUri: string): string {
  const cleanRel = relativeUri.replace(/^\.\//, "");
  const norm = baseFilePath.replace(/\\/g, "/");
  const idx = norm.lastIndexOf("/");
  if (idx < 0) return cleanRel;
  return `${norm.slice(0, idx)}/${cleanRel}`;
}

const VERT = `#version 300 es
precision highp float;
in vec3 aPos;
in vec3 aNorm;
uniform mat4 uMvp;
uniform mat4 uModel;
out vec3 vNorm;
out vec3 vPos;
void main() {
  vPos = (uModel * vec4(aPos, 1.0)).xyz;
  vNorm = mat3(uModel) * aNorm;
  gl_Position = uMvp * vec4(aPos, 1.0);
}`;

const FRAG = `#version 300 es
precision highp float;
in vec3 vNorm;
in vec3 vPos;
uniform vec3 uCamPos;
out vec4 outColor;
void main() {
  vec3 N = normalize(vNorm);
  vec3 V = normalize(uCamPos - vPos);
  vec3 L1 = normalize(vec3(1.8, 2.4, 2.2));
  vec3 L2 = normalize(vec3(-2.0, 0.5, 1.2));
  vec3 L3 = normalize(vec3(0.0, 1.5, -2.5));
  float d1 = max(dot(N, L1), 0.0);
  float d2 = max(dot(N, L2), 0.0) * 0.45;
  float rim = pow(1.0 - max(dot(N, V), 0.0), 3.0) * 0.35;
  float d3 = max(dot(N, L3), 0.0) * 0.3;
  vec3 base = vec3(0.42, 0.44, 0.48);
  vec3 col = base * (0.16 + d1 * 0.85 + d2 + d3) + vec3(rim);
  col = col / (col + vec3(1.0));
  col = pow(col, vec3(1.0 / 2.2));
  outColor = vec4(col, 1.0);
}`;

interface MeshBuffers {
  pos: Float32Array;
  norm: Float32Array;
}

function normalizeMesh(pos: number[], norm: number[]): MeshBuffers {
  if (pos.length === 0) {
    return { pos: new Float32Array(0), norm: new Float32Array(0) };
  }
  let minX = Infinity, minY = Infinity, minZ = Infinity;
  let maxX = -Infinity, maxY = -Infinity, maxZ = -Infinity;
  for (let i = 0; i < pos.length; i += 3) {
    minX = Math.min(minX, pos[i]); maxX = Math.max(maxX, pos[i]);
    minY = Math.min(minY, pos[i + 1]); maxY = Math.max(maxY, pos[i + 1]);
    minZ = Math.min(minZ, pos[i + 2]); maxZ = Math.max(maxZ, pos[i + 2]);
  }
  const cx = (minX + maxX) / 2;
  const cy = (minY + maxY) / 2;
  const cz = (minZ + maxZ) / 2;
  const scale = 1.6 / (Math.max(maxX - minX, maxY - minY, maxZ - minZ) || 1);
  const out = new Float32Array(pos.length);
  for (let i = 0; i < pos.length; i += 3) {
    out[i] = (pos[i] - cx) * scale;
    out[i + 1] = (pos[i + 1] - cy) * scale;
    out[i + 2] = (pos[i + 2] - cz) * scale;
  }
  return { pos: out, norm: new Float32Array(norm) };
}

function parseObj(text: string): MeshBuffers {
  const verts: number[][] = [];
  const outPos: number[] = [];
  const outNorm: number[] = [];

  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (line.startsWith("v ")) {
      const parts = line.split(/\s+/);
      if (parts.length >= 4) {
        verts.push([parseFloat(parts[1]), parseFloat(parts[2]), parseFloat(parts[3])]);
      }
    } else if (line.startsWith("f ")) {
      const parts = line.split(/\s+/).slice(1);
      const faceIdx: number[] = [];
      for (const p of parts) {
        const idxStr = p.split("/")[0];
        let idx = parseInt(idxStr, 10);
        if (Number.isNaN(idx)) continue;
        idx = idx < 0 ? verts.length + idx : idx - 1;
        if (idx >= 0 && idx < verts.length) faceIdx.push(idx);
      }
      for (let i = 1; i + 1 < faceIdx.length; i++) {
        const a = verts[faceIdx[0]];
        const b = verts[faceIdx[i]];
        const c = verts[faceIdx[i + 1]];
        const ux = b[0] - a[0], uy = b[1] - a[1], uz = b[2] - a[2];
        const vx = c[0] - a[0], vy = c[1] - a[1], vz = c[2] - a[2];
        let nx = uy * vz - uz * vy;
        let ny = uz * vx - ux * vz;
        let nz = ux * vy - uy * vx;
        const len = Math.hypot(nx, ny, nz) || 1;
        nx /= len; ny /= len; nz /= len;
        outPos.push(...a, ...b, ...c);
        outNorm.push(nx, ny, nz, nx, ny, nz, nx, ny, nz);
      }
    }
  }
  return normalizeMesh(outPos, outNorm);
}

function parseStl(buf: ArrayBuffer): MeshBuffers {
  const outPos: number[] = [];
  const outNorm: number[] = [];

  if (buf.byteLength >= 84) {
    const view = new DataView(buf);
    const triCount = view.getUint32(80, true);
    if (84 + triCount * 50 === buf.byteLength) {
      let off = 84;
      for (let t = 0; t < triCount; t++) {
        let nx = view.getFloat32(off, true);
        let ny = view.getFloat32(off + 4, true);
        let nz = view.getFloat32(off + 8, true);
        const ax = view.getFloat32(off + 12, true);
        const ay = view.getFloat32(off + 16, true);
        const az = view.getFloat32(off + 20, true);
        const bx = view.getFloat32(off + 24, true);
        const by = view.getFloat32(off + 28, true);
        const bz = view.getFloat32(off + 32, true);
        const cx = view.getFloat32(off + 36, true);
        const cy = view.getFloat32(off + 40, true);
        const cz = view.getFloat32(off + 44, true);
        if (Math.hypot(nx, ny, nz) < 1e-5) {
          const ux = bx - ax, uy = by - ay, uz = bz - az;
          const vx = cx - ax, vy = cy - ay, vz = cz - az;
          nx = uy * vz - uz * vy;
          ny = uz * vx - ux * vz;
          nz = ux * vy - uy * vx;
          const len = Math.hypot(nx, ny, nz) || 1;
          nx /= len; ny /= len; nz /= len;
        }
        outPos.push(ax, ay, az, bx, by, bz, cx, cy, cz);
        outNorm.push(nx, ny, nz, nx, ny, nz, nx, ny, nz);
        off += 50;
      }
      return normalizeMesh(outPos, outNorm);
    }
  }

  // ASCII STL fallback
  const text = new TextDecoder().decode(new Uint8Array(buf));
  let curVerts: number[][] = [];
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (line.startsWith("vertex ")) {
      const parts = line.split(/\s+/);
      if (parts.length >= 4) {
        curVerts.push([parseFloat(parts[1]), parseFloat(parts[2]), parseFloat(parts[3])]);
        if (curVerts.length === 3) {
          const [a, b, c] = curVerts;
          const ux = b[0] - a[0], uy = b[1] - a[1], uz = b[2] - a[2];
          const vx = c[0] - a[0], vy = c[1] - a[1], vz = c[2] - a[2];
          let nx = uy * vz - uz * vy;
          let ny = uz * vx - ux * vz;
          let nz = ux * vy - uy * vx;
          const len = Math.hypot(nx, ny, nz) || 1;
          nx /= len; ny /= len; nz /= len;
          outPos.push(...a, ...b, ...c);
          outNorm.push(nx, ny, nz, nx, ny, nz, nx, ny, nz);
          curVerts = [];
        }
      }
    } else if (line.startsWith("endloop")) {
      curVerts = [];
    }
  }
  return normalizeMesh(outPos, outNorm);
}

function mat4Ident(): number[] {
  return [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
}

function mat4Multiply(a: number[], b: number[]): number[] {
  const out = new Array(16).fill(0);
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

function nodeMatrix(node: any): number[] {
  if (Array.isArray(node?.matrix) && node.matrix.length === 16) {
    return node.matrix;
  }
  const t = node?.translation ?? [0, 0, 0];
  const r = node?.rotation ?? [0, 0, 0, 1];
  const s = node?.scale ?? [1, 1, 1];
  const [x, y, z, w] = r;
  const x2 = x + x, y2 = y + y, z2 = z + z;
  const xx = x * x2, xy = x * y2, xz = x * z2;
  const yy = y * y2, yz = y * z2, zz = z * z2;
  const wx = w * x2, wy = w * y2, wz = w * z2;
  return [
    (1 - (yy + zz)) * s[0], (xy + wz) * s[0], (xz - wy) * s[0], 0,
    (xy - wz) * s[1], (1 - (xx + zz)) * s[1], (yz + wx) * s[1], 0,
    (xz + wy) * s[2], (yz - wx) * s[2], (1 - (xx + yy)) * s[2], 0,
    t[0], t[1], t[2], 1,
  ];
}

function transformVec3(m: number[], v: [number, number, number]): [number, number, number] {
  return [
    m[0] * v[0] + m[4] * v[1] + m[8] * v[2] + m[12],
    m[1] * v[0] + m[5] * v[1] + m[9] * v[2] + m[13],
    m[2] * v[0] + m[6] * v[1] + m[10] * v[2] + m[14],
  ];
}

function decodeDataUri(uri: string): ArrayBuffer {
  const commaIdx = uri.indexOf(",");
  if (commaIdx < 0) return new ArrayBuffer(0);
  const meta = uri.slice(0, commaIdx);
  const payload = uri.slice(commaIdx + 1);
  if (meta.includes(";base64")) {
    const bin = atob(payload);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) {
      bytes[i] = bin.charCodeAt(i);
    }
    return bytes.buffer;
  }
  return new TextEncoder().encode(decodeURIComponent(payload)).buffer;
}

function buildMeshFromGltf(jsonChunk: any, buffers: ArrayBuffer[]): MeshBuffers {
  const outPos: number[] = [];
  const outNorm: number[] = [];

  const readVec3 = (accIdx: number): [number, number, number][] | null => {
    const acc = jsonChunk.accessors?.[accIdx];
    if (!acc || acc.componentType !== 5126 || acc.type !== "VEC3") return null;
    const bv = jsonChunk.bufferViews?.[acc.bufferView];
    if (!bv) return null;
    const buf = buffers[bv.buffer ?? 0];
    if (!buf) return null;
    const byteOffset = (bv.byteOffset || 0) + (acc.byteOffset || 0);
    const stride = bv.byteStride || 12;
    const view = new DataView(buf);
    const res: [number, number, number][] = new Array(acc.count);
    for (let i = 0; i < acc.count; i++) {
      const off = byteOffset + i * stride;
      if (off + 12 > buf.byteLength) break;
      res[i] = [
        view.getFloat32(off, true),
        view.getFloat32(off + 4, true),
        view.getFloat32(off + 8, true),
      ];
    }
    return res;
  };

  const readIndices = (accIdx: number): number[] | null => {
    const acc = jsonChunk.accessors?.[accIdx];
    if (!acc) return null;
    const bv = jsonChunk.bufferViews?.[acc.bufferView];
    if (!bv) return null;
    const buf = buffers[bv.buffer ?? 0];
    if (!buf) return null;
    const byteOffset = (bv.byteOffset || 0) + (acc.byteOffset || 0);
    const elemSize = acc.componentType === 5121 ? 1 : acc.componentType === 5123 ? 2 : acc.componentType === 5125 ? 4 : 0;
    if (elemSize === 0) return null;
    const stride = bv.byteStride || elemSize;
    const view = new DataView(buf);
    const out: number[] = new Array(acc.count);
    for (let i = 0; i < acc.count; i++) {
      const off = byteOffset + i * stride;
      if (off + elemSize > buf.byteLength) break;
      if (acc.componentType === 5121) out[i] = view.getUint8(off);
      else if (acc.componentType === 5123) out[i] = view.getUint16(off, true);
      else out[i] = view.getUint32(off, true);
    }
    return out;
  };

  const appendMesh = (meshIdx: number, worldMat: number[]) => {
    const mesh = jsonChunk.meshes?.[meshIdx];
    if (!mesh) return;
    for (const prim of mesh.primitives || []) {
      const posArr = readVec3(prim.attributes?.POSITION);
      if (!posArr || posArr.length === 0) continue;
      const idxArr = prim.indices !== undefined ? readIndices(prim.indices) : null;
      const triCount = idxArr ? idxArr.length : posArr.length;
      for (let i = 0; i + 2 < triCount; i += 3) {
        const i0 = idxArr ? idxArr[i] : i;
        const i1 = idxArr ? idxArr[i + 1] : i + 1;
        const i2 = idxArr ? idxArr[i + 2] : i + 2;
        if (!posArr[i0] || !posArr[i1] || !posArr[i2]) continue;
        const a = transformVec3(worldMat, posArr[i0]);
        const b = transformVec3(worldMat, posArr[i1]);
        const c = transformVec3(worldMat, posArr[i2]);
        const ux = b[0] - a[0], uy = b[1] - a[1], uz = b[2] - a[2];
        const vx = c[0] - a[0], vy = c[1] - a[1], vz = c[2] - a[2];
        let nx = uy * vz - uz * vy;
        let ny = uz * vx - ux * vz;
        let nz = ux * vy - uy * vx;
        const len = Math.hypot(nx, ny, nz) || 1;
        nx /= len; ny /= len; nz /= len;
        outPos.push(a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]);
        outNorm.push(nx, ny, nz, nx, ny, nz, nx, ny, nz);
      }
    }
  };

  const nodes = jsonChunk.nodes as any[] | undefined;
  if (Array.isArray(nodes) && nodes.length > 0) {
    const visitNode = (nodeIdx: number, parentMat: number[]) => {
      const node = nodes[nodeIdx];
      if (!node) return;
      const worldMat = mat4Multiply(parentMat, nodeMatrix(node));
      if (typeof node.mesh === "number") {
        appendMesh(node.mesh, worldMat);
      }
      if (Array.isArray(node.children)) {
        for (const childIdx of node.children) {
          visitNode(childIdx, worldMat);
        }
      }
    };
    const sceneIdx = typeof jsonChunk.scene === "number" ? jsonChunk.scene : 0;
    const sceneNodes = jsonChunk.scenes?.[sceneIdx]?.nodes;
    let rootNodes: number[];
    if (Array.isArray(sceneNodes) && sceneNodes.length > 0) {
      rootNodes = sceneNodes;
    } else {
      const childSet = new Set<number>();
      for (const node of nodes) {
        if (Array.isArray(node?.children)) {
          for (const c of node.children) {
            if (typeof c === "number") childSet.add(c);
          }
        }
      }
      rootNodes = nodes
        .map((_: unknown, idx: number) => idx)
        .filter((idx) => !childSet.has(idx));
      if (rootNodes.length === 0) {
        rootNodes = [0];
      }
    }
    for (const nIdx of rootNodes) {
      visitNode(nIdx, mat4Ident());
    }
  } else {
    for (let m = 0; m < (jsonChunk.meshes?.length || 0); m++) {
      appendMesh(m, mat4Ident());
    }
  }

  return normalizeMesh(outPos, outNorm);
}

function parseGlb(buf: ArrayBuffer): MeshBuffers {
  if (buf.byteLength < 12) return { pos: new Float32Array(0), norm: new Float32Array(0) };
  const view = new DataView(buf);
  if (view.getUint32(0, true) !== 0x46546c67) {
    return { pos: new Float32Array(0), norm: new Float32Array(0) };
  }
  let offset = 12;
  let jsonChunk: any = null;
  let binChunk: ArrayBuffer | null = null;
  while (offset + 8 <= buf.byteLength) {
    const chunkLen = view.getUint32(offset, true);
    const chunkType = view.getUint32(offset + 4, true);
    const start = offset + 8;
    if (start + chunkLen > buf.byteLength) break;
    if (chunkType === 0x4e4f534a) {
      const dec = new TextDecoder().decode(new Uint8Array(buf, start, chunkLen));
      jsonChunk = JSON.parse(dec);
    } else if (chunkType === 0x004e4942) {
      binChunk = buf.slice(start, start + chunkLen);
    }
    offset = start + chunkLen;
  }
  if (!jsonChunk || !binChunk) return { pos: new Float32Array(0), norm: new Float32Array(0) };
  return buildMeshFromGltf(jsonChunk, [binChunk]);
}

async function parseGltf(text: string, gltfAbsPath: string): Promise<MeshBuffers> {
  const json = JSON.parse(text);
  const rawBuffers: any[] = json.buffers || [];
  const resolved: ArrayBuffer[] = await Promise.all(
    rawBuffers.map(async (b) => {
      const uri: string | undefined = b?.uri;
      if (!uri) return new ArrayBuffer(0);
      if (uri.startsWith("data:")) {
        return decodeDataUri(uri);
      }
      const sibPath = resolveSiblingPath(gltfAbsPath, uri);
      const resp = await fetch(assetMeshUrl(sibPath));
      if (!resp.ok) throw new Error(`Failed to fetch glTF buffer ${uri}`);
      return resp.arrayBuffer();
    }),
  );
  return buildMeshFromGltf(json, resolved);
}

interface ModelPreview3DProps {
  item: LibraryItem;
  onCanvasReady?: (getDataUrl: () => string | null) => void;
}

export function ModelPreview3D({ item, onCanvasReady }: ModelPreview3DProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const onCanvasReadyRef = useRef(onCanvasReady);
  onCanvasReadyRef.current = onCanvasReady;
  const rotRef = useRef({ yaw: 0.6, pitch: 0.35, dist: 3.2, dragging: false, lastX: 0, lastY: 0 });
  const drawRef = useRef<(() => void) | null>(null);
  const [status, setStatus] = useState<"loading" | "ready" | "error">("loading");

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    onCanvasReadyRef.current?.(() => canvas.toDataURL("image/png"));

    const gl = canvas.getContext("webgl2", { antialias: true, preserveDrawingBuffer: true });
    if (!gl) {
      setStatus("error");
      return;
    }

    let cancelled = false;
    setStatus("loading");

    const absPath = resolveAssetPath(item.root_path, item.relative_path);
    const ext = absPath.split(".").pop()?.toLowerCase() || "";

    const load = async (): Promise<MeshBuffers> => {
      const resp = await fetch(assetMeshUrl(absPath));
      if (!resp.ok) throw new Error("Failed to load mesh");
      if (ext === "obj") return parseObj(await resp.text());
      if (ext === "glb") return parseGlb(await resp.arrayBuffer());
      if (ext === "gltf") return parseGltf(await resp.text(), absPath);
      if (ext === "stl") return parseStl(await resp.arrayBuffer());
      throw new Error("Unsupported format");
    };

    const buffers: WebGLBuffer[] = [];
    let prog: WebGLProgram | null = null;
    let vao: WebGLVertexArrayObject | null = null;
    let vertCount = 0;

    try {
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
        vs = compile(gl.VERTEX_SHADER, VERT);
        fs = compile(gl.FRAGMENT_SHADER, FRAG);
        prog = gl.createProgram();
        if (!prog) throw new Error("Failed to create program");
        gl.attachShader(prog, vs);
        gl.attachShader(prog, fs);
        gl.linkProgram(prog);
        if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
          const msg = gl.getProgramInfoLog(prog) || "Program link failed";
          gl.deleteProgram(prog);
          prog = null;
          throw new Error(msg);
        }
      } finally {
        if (vs) gl.deleteShader(vs);
        if (fs) gl.deleteShader(fs);
      }
      gl.useProgram(prog);

      const activeProg = prog;
      const draw = () => {
        if (cancelled || !vao || vertCount === 0) return;
        gl.viewport(0, 0, canvas.width, canvas.height);
        gl.clearColor(0.039, 0.043, 0.051, 1.0);
        gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
        gl.enable(gl.DEPTH_TEST);

        const { yaw, pitch, dist } = rotRef.current;
        const cam = [
          Math.sin(yaw) * Math.cos(pitch) * dist,
          Math.sin(pitch) * dist,
          Math.cos(yaw) * Math.cos(pitch) * dist,
        ];
        const f = 1.0 / Math.tan((40 * Math.PI) / 360);
        const near = 0.1, far = 20;
        const nf = 1 / (near - far);
        const proj = new Float32Array([f, 0, 0, 0, 0, f, 0, 0, 0, 0, (far + near) * nf, -1, 0, 0, 2 * far * near * nf, 0]);

        const zLen = Math.hypot(cam[0], cam[1], cam[2]) || 1;
        const z = [cam[0] / zLen, cam[1] / zLen, cam[2] / zLen];
        const xRaw = [z[2], 0, -z[0]];
        const xLen = Math.hypot(xRaw[0], xRaw[1], xRaw[2]) || 1;
        const x = [xRaw[0] / xLen, 0, xRaw[2] / xLen];
        const y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
        const view = new Float32Array([
          x[0], y[0], z[0], 0,
          x[1], y[1], z[1], 0,
          x[2], y[2], z[2], 0,
          -(x[0] * cam[0] + x[1] * cam[1] + x[2] * cam[2]),
          -(y[0] * cam[0] + y[1] * cam[1] + y[2] * cam[2]),
          -(z[0] * cam[0] + z[1] * cam[1] + z[2] * cam[2]),
          1,
        ]);

        const mvp = new Float32Array(16);
        for (let c = 0; c < 4; c++) {
          for (let r = 0; r < 4; r++) {
            mvp[c * 4 + r] =
              proj[r] * view[c * 4] +
              proj[4 + r] * view[c * 4 + 1] +
              proj[8 + r] * view[c * 4 + 2] +
              proj[12 + r] * view[c * 4 + 3];
          }
        }
        const ident = new Float32Array([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);
        gl.useProgram(activeProg);
        gl.uniformMatrix4fv(gl.getUniformLocation(activeProg, "uMvp"), false, mvp);
        gl.uniformMatrix4fv(gl.getUniformLocation(activeProg, "uModel"), false, ident);
        gl.uniform3fv(gl.getUniformLocation(activeProg, "uCamPos"), cam);

        gl.bindVertexArray(vao);
        gl.drawArrays(gl.TRIANGLES, 0, vertCount);
      };

      drawRef.current = draw;

      load()
        .then((mesh) => {
          if (cancelled || mesh.pos.length === 0) {
            if (!cancelled) setStatus("error");
            return;
          }
          vao = gl.createVertexArray();
          gl.bindVertexArray(vao);
          const upload = (data: Float32Array, name: string) => {
            const b = gl.createBuffer();
            if (!b) return;
            buffers.push(b);
            gl.bindBuffer(gl.ARRAY_BUFFER, b);
            gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
            const loc = gl.getAttribLocation(activeProg, name);
            if (loc >= 0) {
              gl.enableVertexAttribArray(loc);
              gl.vertexAttribPointer(loc, 3, gl.FLOAT, false, 0, 0);
            }
          };
          upload(mesh.pos, "aPos");
          upload(mesh.norm, "aNorm");
          vertCount = mesh.pos.length / 3;
          setStatus("ready");
          draw();
        })
        .catch(() => {
          if (!cancelled) setStatus("error");
        });
    } catch {
      setStatus("error");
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
          rotRef.current.yaw = 0.6;
          rotRef.current.pitch = 0.35;
          rotRef.current.dist = 3.2;
          drawRef.current?.();
        }}
        className="w-full h-full cursor-grab active:cursor-grabbing"
      />
      {status === "loading" && (
        <div className="absolute inset-0 flex items-center justify-center bg-[#0a0b0d]/80 text-[11px] text-zinc-400">
          Loading 3D mesh...
        </div>
      )}
      {status === "error" && (
        <div className="absolute inset-0 flex items-center justify-center bg-[#0a0b0d]/90 text-[11px] text-zinc-500 px-3 text-center">
          3D preview available for .obj, .glb, .gltf, and .stl
        </div>
      )}
      {status === "ready" && (
        <span className="pointer-events-none absolute bottom-2 left-2 text-[10px] text-zinc-500">
          Drag to orbit · Scroll to zoom · Double-click reset
        </span>
      )}
    </div>
  );
}
