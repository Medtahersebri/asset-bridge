import { useEffect, useRef, useState } from "react";
import { assetPreviewUrl, type LibraryItem } from "../utils/tauri";

function resolveAssetPath(rootPath: string, relOrAbs: string): string {
  if (!relOrAbs) return "";
  if (/^(?:[A-Za-z]:[/\\]|\/)/.test(relOrAbs)) {
    return relOrAbs;
  }
  const cleanRoot = rootPath.replace(/[/\\]+$/, "");
  const cleanRel = relOrAbs.replace(/^[/\\]+/, "");
  return cleanRoot ? `${cleanRoot}/${cleanRel}` : cleanRel;
}

interface HdriSkybox3DProps {
  item: LibraryItem;
  className?: string;
}

const VERT_SRC = `#version 300 es
precision highp float;
const vec2 POS[4] = vec2[4](
  vec2(-1.0, -1.0),
  vec2( 1.0, -1.0),
  vec2(-1.0,  1.0),
  vec2( 1.0,  1.0)
);
out vec2 vNdc;
void main() {
  vNdc = POS[gl_VertexID];
  gl_Position = vec4(vNdc, 0.0, 1.0);
}
`;

const FRAG_SRC = `#version 300 es
precision highp float;

in vec2 vNdc;
out vec4 outColor;

uniform sampler2D uEnvMap;
uniform float uYaw;
uniform float uPitch;
uniform float uFovRad;
uniform float uAspect;
uniform float uExposure;

const float PI = 3.14159265359;

vec3 acesToneMap(vec3 x) {
  float a = 2.51;
  float b = 0.03;
  float c = 2.43;
  float d = 0.59;
  float e = 0.14;
  return clamp((x * (a * x + b)) / (x * (c * x + d) + e), 0.0, 1.0);
}

void main() {
  float halfTan = tan(uFovRad * 0.5);
  vec3 rayCam = normalize(vec3(
    vNdc.x * uAspect * halfTan,
    vNdc.y * halfTan,
    -1.0
  ));

  float cp = cos(uPitch);
  float sp = sin(uPitch);
  vec3 rayPitch = vec3(
    rayCam.x,
    rayCam.y * cp - rayCam.z * sp,
    rayCam.y * sp + rayCam.z * cp
  );

  float cy = cos(uYaw);
  float sy = sin(uYaw);
  vec3 dir = normalize(vec3(
    rayPitch.x * cy + rayPitch.z * sy,
    rayPitch.y,
    -rayPitch.x * sy + rayPitch.z * cy
  ));

  float u = atan(dir.z, dir.x) / (2.0 * PI) + 0.5;
  float v = 0.5 - asin(clamp(dir.y, -1.0, 1.0)) / PI;

  vec3 srgb = texture(uEnvMap, vec2(u, v)).rgb;
  vec3 linearCol = pow(max(srgb, vec3(0.0)), vec3(2.2));
  linearCol *= pow(2.0, uExposure);
  vec3 mapped = acesToneMap(linearCol);
  vec3 finalCol = pow(mapped, vec3(1.0 / 2.2));
  outColor = vec4(finalCol, 1.0);
}
`;

function compileShader(gl: WebGL2RenderingContext, type: number, src: string): WebGLShader {
  const sh = gl.createShader(type);
  if (!sh) throw new Error("Failed to create shader");
  gl.shaderSource(sh, src);
  gl.compileShader(sh);
  if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
    const msg = gl.getShaderInfoLog(sh) || "Shader compile error";
    gl.deleteShader(sh);
    throw new Error(msg);
  }
  return sh;
}

export function HdriSkybox3D({ item, className = "" }: HdriSkybox3DProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const stateRef = useRef({
    yaw: 0,
    pitch: 0,
    fovDeg: 72,
    exposure: 0,
    dragging: false,
    lastX: 0,
    lastY: 0,
  });

  const [exposure, setExposure] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const drawRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    stateRef.current.exposure = exposure;
    drawRef.current?.();
  }, [exposure]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;

    const gl = canvas.getContext("webgl2", { antialias: true, alpha: false });
    if (!gl) {
      setError("WebGL2 unavailable");
      setLoading(false);
      return;
    }

    let disposed = false;
    let program: WebGLProgram | null = null;
    let texture: WebGLTexture | null = null;
    let vao: WebGLVertexArrayObject | null = null;

    try {
      const vs = compileShader(gl, gl.VERTEX_SHADER, VERT_SRC);
      const fs = compileShader(gl, gl.FRAGMENT_SHADER, FRAG_SRC);
      program = gl.createProgram();
      if (!program) throw new Error("Failed to create WebGL program");
      gl.attachShader(program, vs);
      gl.attachShader(program, fs);
      gl.linkProgram(program);
      gl.deleteShader(vs);
      gl.deleteShader(fs);
      if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
        throw new Error(gl.getProgramInfoLog(program) || "Program link failed");
      }

      vao = gl.createVertexArray();
      texture = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, texture);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.REPEAT);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texImage2D(
        gl.TEXTURE_2D,
        0,
        gl.RGBA,
        1,
        1,
        0,
        gl.RGBA,
        gl.UNSIGNED_BYTE,
        new Uint8Array([20, 22, 26, 255]),
      );
    } catch (e) {
      if (texture) gl.deleteTexture(texture);
      if (vao) gl.deleteVertexArray(vao);
      if (program) gl.deleteProgram(program);
      setError(e instanceof Error ? e.message : "WebGL init failed");
      setLoading(false);
      return;
    }

    const uEnvMap = gl.getUniformLocation(program, "uEnvMap");
    const uYaw = gl.getUniformLocation(program, "uYaw");
    const uPitch = gl.getUniformLocation(program, "uPitch");
    const uFovRad = gl.getUniformLocation(program, "uFovRad");
    const uAspect = gl.getUniformLocation(program, "uAspect");
    const uExposure = gl.getUniformLocation(program, "uExposure");

    const draw = () => {
      if (disposed || !program || !vao || !texture) return;
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const w = Math.max(1, Math.floor((canvas.clientWidth || canvas.width || 512) * dpr));
      const h = Math.max(1, Math.floor((canvas.clientHeight || canvas.height || 512) * dpr));
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w;
        canvas.height = h;
      }

      gl.viewport(0, 0, w, h);
      gl.useProgram(program);
      gl.bindVertexArray(vao);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, texture);

      const s = stateRef.current;
      gl.uniform1i(uEnvMap, 0);
      gl.uniform1f(uYaw, s.yaw);
      gl.uniform1f(uPitch, s.pitch);
      gl.uniform1f(uFovRad, (s.fovDeg * Math.PI) / 180);
      gl.uniform1f(uAspect, w / h);
      gl.uniform1f(uExposure, s.exposure);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    };

    drawRef.current = draw;

    const ro = new ResizeObserver(() => draw());
    ro.observe(canvas);

    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      stateRef.current.fovDeg = Math.max(
        25,
        Math.min(110, stateRef.current.fovDeg + e.deltaY * 0.05),
      );
      drawRef.current?.();
    };
    canvas.addEventListener("wheel", onWheel, { passive: false });

    setLoading(true);
    setError(null);
    const img = new Image();
    img.crossOrigin = "anonymous";
    const absPath = resolveAssetPath(item.root_path, item.relative_path);
    const previewUrl = assetPreviewUrl(absPath, false);
    if (!previewUrl) {
      setError("Preview unavailable");
      setLoading(false);
    } else {
      img.onload = () => {
        if (disposed || !texture) return;
        gl.bindTexture(gl.TEXTURE_2D, texture);
        gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, 0);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
        gl.generateMipmap(gl.TEXTURE_2D);
        setLoading(false);
        draw();
      };

      img.onerror = () => {
        if (disposed) return;
        setError("Failed to load HDRI environment");
        setLoading(false);
      };
      img.src = previewUrl;
    }

    draw();

    return () => {
      disposed = true;
      drawRef.current = null;
      img.onload = null;
      img.onerror = null;
      canvas.removeEventListener("wheel", onWheel);
      ro.disconnect();
      if (texture) gl.deleteTexture(texture);
      if (vao) gl.deleteVertexArray(vao);
      if (program) gl.deleteProgram(program);
    };
  }, [item.id, item.root_path, item.relative_path]);

  return (
    <div className={`relative w-full h-full select-none overflow-hidden bg-[#0a0b0d] ${className}`}>
      <canvas
        ref={canvasRef}
        className="w-full h-full block cursor-grab active:cursor-grabbing"
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          stateRef.current.dragging = true;
          stateRef.current.lastX = e.clientX;
          stateRef.current.lastY = e.clientY;
        }}
        onPointerMove={(e) => {
          if (!stateRef.current.dragging) return;
          const dx = e.clientX - stateRef.current.lastX;
          const dy = e.clientY - stateRef.current.lastY;
          stateRef.current.lastX = e.clientX;
          stateRef.current.lastY = e.clientY;
          stateRef.current.yaw -= dx * 0.006;
          stateRef.current.pitch = Math.max(
            -1.45,
            Math.min(1.45, stateRef.current.pitch + dy * 0.006),
          );
          drawRef.current?.();
        }}
        onPointerUp={(e) => {
          stateRef.current.dragging = false;
          try {
            e.currentTarget.releasePointerCapture(e.pointerId);
          } catch {
            // ignore
          }
        }}
        onPointerCancel={() => {
          stateRef.current.dragging = false;
        }}
        onDoubleClick={() => {
          stateRef.current.yaw = 0;
          stateRef.current.pitch = 0;
          stateRef.current.fovDeg = 72;
          drawRef.current?.();
        }}
      />

      {loading && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center bg-black/40 text-xs text-zinc-400">
          Loading 360° skybox...
        </div>
      )}

      {error && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center bg-black/70 text-xs text-red-400 px-3 text-center">
          {error}
        </div>
      )}

      <div
        className="absolute bottom-2 left-2 right-2 flex items-center gap-2 rounded-md bg-black/65 backdrop-blur-sm border border-zinc-800/80 px-2.5 py-1.5"
        onPointerDown={(e) => e.stopPropagation()}
      >
        <span className="text-[10px] uppercase tracking-wider text-zinc-400 shrink-0">
          EV
        </span>
        <input
          type="range"
          min={-2}
          max={2}
          step={0.1}
          value={exposure}
          onChange={(e) => setExposure(parseFloat(e.target.value))}
          className="w-full accent-zinc-200 h-1 cursor-pointer"
          aria-label="Skybox Exposure"
        />
        <span className="text-[11px] font-mono text-zinc-200 w-9 text-right shrink-0">
          {exposure >= 0 ? `+${exposure.toFixed(1)}` : exposure.toFixed(1)}
        </span>
      </div>
    </div>
  );
}
