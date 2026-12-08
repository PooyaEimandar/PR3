// The Wasm scene contains numbers only. The renderer owns this shader and the device.
// TypeScript's DOM library currently omits these two WebGPU declarations.
declare const GPUBufferUsage: { readonly VERTEX: number; readonly UNIFORM: number; readonly COPY_DST: number };
declare global {
  interface HTMLCanvasElement { getContext(contextId: "webgpu"): GPUCanvasContext | null }
}

export interface ParticleScene { count: number; seed: number; centers: number[][] }

export function parseParticleScene(output: string): ParticleScene | null {
  if (output.length > 512) return null;
  let s;
  try { s = JSON.parse(output); } catch { return null; }
  if (s?.version !== 1 || s.count !== 2048 || !Number.isInteger(s.seed) || s.seed < 0 || s.seed > 65535 ||
      !Array.isArray(s.centers) || s.centers.length !== 3 || !s.centers.every((p: unknown) =>
        Array.isArray(p) && p.length === 2 && p.every(n => Number.isInteger(n) && Math.abs(n) <= 800))) return null;
  return { count: s.count, seed: s.seed, centers: s.centers };
}

// Orbital elements are uploaded once. Each draw evaluates all orbits on the GPU.
export function orbitalElements(scene: ParticleScene): Float32Array<ArrayBuffer> {
  let state = scene.seed;
  const random = () => ((state = (Math.imul(state, 1664525) + 1013904223) >>> 0) / 4294967296);
  const data = new Float32Array(scene.count * 4);
  for (let i = 0; i < scene.count; i++) {
    const r = .024 + .37 * random() ** .73;
    const arm = Math.floor(random() * 3);
    data.set([r, (arm / 3 + r * 1.85 + random() * .075) * 2 * Math.PI,
      (.55 + random() * .15) / (.26 + r), random()], i * 4);
  }
  return data;
}

const shader = `
struct Frame { screen: vec4f, centers: array<vec4f, 3> };
@group(0) @binding(0) var<uniform> frame: Frame;
struct Vertex { @builtin(position) pos: vec4f, @location(0) uv: vec2f, @location(1) color: vec3f };
@vertex fn vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32,
                  @location(0) orbit: vec4f) -> Vertex {
    let group = i % 3u;
    let direction = select(1., -1., group == 1u);
    let angle = orbit.y + frame.screen.z * orbit.z * direction;
    let center = frame.centers[group].xy;
    let scale = min(frame.screen.x * .48, frame.screen.y * .71);
    let position = center + orbit.x * vec2f(cos(angle), .66 * sin(angle));
    let corners = array<vec2f, 6>(vec2f(-1,-1),vec2f(1,-1),vec2f(-1,1),
                                 vec2f(-1,1),vec2f(1,-1),vec2f(1,1));
    let uv = corners[v];
    let radius = (.75 + 1.45 * orbit.w * orbit.w) * frame.screen.w;
    let offset = 2. * radius * uv / frame.screen.xy;
    let colors = array<vec3f,3>(vec3f(.28,.90,.73),vec3f(1.,.70,.36),vec3f(.49,.66,1.));
    return Vertex(vec4f(position * (2. * scale / frame.screen.xy) + offset,0.,1.), uv, colors[group]);
}
@fragment fn fragment(in: Vertex) -> @location(0) vec4f {
    let intensity = .78 * max(0., 1. - dot(in.uv, in.uv));
    return vec4f(in.color * intensity, intensity);
}`;

export interface ParticleGPU { draw(time: number): void; dispose(): void }

export async function openParticleGPU(canvas: HTMLCanvasElement, scene: ParticleScene,
  elements: Float32Array<ArrayBuffer>, signal: AbortSignal, lost: () => void): Promise<ParticleGPU> {
  const adapter = await navigator.gpu?.requestAdapter();
  if (!adapter || signal.aborted) throw Error("WebGPU unavailable");
  const device = await adapter.requestDevice();
  let context: GPUCanvasContext | null = null;
  try {
    if (signal.aborted) throw Error("View closed");
    const format = navigator.gpu.getPreferredCanvasFormat();
    const module = device.createShaderModule({ code: shader });
    const pipeline = await device.createRenderPipelineAsync({
      layout: "auto",
      vertex: { module, entryPoint: "vertex", buffers: [{ arrayStride: 16, stepMode: "instance",
        attributes: [{ shaderLocation: 0, offset: 0, format: "float32x4" }] }] },
      fragment: { module, entryPoint: "fragment", targets: [{ format, blend: {
        color: { srcFactor: "one", dstFactor: "one" }, alpha: { srcFactor: "zero", dstFactor: "one" },
      } }] },
    });
    if (signal.aborted) throw Error("View closed");
    context = canvas.getContext("webgpu");
    if (!context) throw Error("WebGPU canvas unavailable");
    context.configure({ device, format, alphaMode: "opaque" });
    const orbits = device.createBuffer({ size: elements.byteLength, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST });
    device.queue.writeBuffer(orbits, 0, elements);
    const uniforms = new Float32Array(16);
    scene.centers.forEach(([x, y], i) => uniforms.set([x! / 1000, y! / 1000], (i + 1) * 4));
    const buffer = device.createBuffer({ size: uniforms.byteLength, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
    const group = device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries: [
      { binding: 0, resource: { buffer } },
    ] });
    let disposed = false;
    void device.lost.then(() => { if (!disposed && !signal.aborted) lost(); });
    return {
      draw(time) {
        uniforms.set([canvas.width, canvas.height, time, Math.min(devicePixelRatio || 1, 2)]);
        device.queue.writeBuffer(buffer, 0, uniforms);
        const encoder = device.createCommandEncoder();
        const pass = encoder.beginRenderPass({ colorAttachments: [{
          view: context!.getCurrentTexture().createView(), clearValue: { r: .026, g: .044, b: .070, a: 1 },
          loadOp: "clear", storeOp: "store",
        }] });
        pass.setPipeline(pipeline); pass.setVertexBuffer(0, orbits); pass.setBindGroup(0, group);
        pass.draw(6, scene.count); pass.end(); device.queue.submit([encoder.finish()]);
      },
      dispose() { disposed = true; context?.unconfigure(); device.destroy(); },
    };
  } catch (error) { context?.unconfigure(); device.destroy(); throw error; }
}

export function drawParticlePreview(canvas: HTMLCanvasElement, scene: ParticleScene, elements: Float32Array, time: number): void {
  const ctx = canvas.getContext("2d");
  if (!ctx) throw Error("Canvas 2D unavailable");
  const w = canvas.width, h = canvas.height, scale = Math.min(w * .48, h * .71);
  ctx.fillStyle = "#070b12"; ctx.fillRect(0, 0, w, h);
  const colors = ["#59d9b5", "#f9b976", "#8fafff"];
  // Sample evenly across all three vortices on devices using Canvas 2D.
  for (let i = 0; i < scene.count; i += 4) {
    const orbit = i * 4, group = i % 3, center = scene.centers[group]!;
    const radius = elements[orbit]!, angle = elements[orbit + 1]! + time * elements[orbit + 2]! * (group === 1 ? -1 : 1);
    const x = w / 2 + (center[0]! / 1000 + radius * Math.cos(angle)) * scale;
    const y = h / 2 - (center[1]! / 1000 + radius * .66 * Math.sin(angle)) * scale;
    ctx.fillStyle = colors[group]!;
    ctx.beginPath(); ctx.arc(x, y, (.7 + elements[orbit + 3]!) * Math.min(devicePixelRatio || 1, 2), 0, 2 * Math.PI); ctx.fill();
  }
}
