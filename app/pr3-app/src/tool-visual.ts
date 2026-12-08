// Shared by the Tauri chat view and browser embeds. Render only known tool results.
import { drawMaze, loadMaze } from "./maze-visual.ts";
import { drawParticlePreview, openParticleGPU, orbitalElements, parseParticleScene } from "./particle-visual.ts";
import type { ParticleGPU, ParticleScene } from "./particle-visual.ts";
import { UNRESPONSIVE, canvasAppsSupported, parseCanvasApp, runCanvasApp } from "./canvas-app.ts";
import type { CanvasApp } from "./canvas-app.ts";

type CanvasScene = { kind: "canvas"; title: string; code: string };
type Scene = { kind: "maze"; route: string } | { kind: "particles"; field: ParticleScene } | CanvasScene;
type ToolResult = { name: string; output: string; success: boolean };
/** How a tried program started: its first error, or null once it has run a while. */
export type Trial = (error: string | null) => void;
/** How long a tried program runs without an error before it counts as working. */
const TRIAL_MS = 1000;

function fullScreenControl(card: HTMLElement, surface: HTMLElement, title: string, signal: AbortSignal): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "secondary small visual-fullscreen";
  const dialog = document.createElement("dialog");
  dialog.className = "visual-dialog";
  dialog.setAttribute("aria-label", title);
  card.append(dialog);
  const sync = () => {
    const expanded = document.fullscreenElement === surface || dialog.open;
    surface.toggleAttribute("data-expanded", expanded);
    button.textContent = expanded ? "Exit full screen" : "Full screen";
    button.setAttribute("aria-expanded", String(expanded));
  };
  sync();
  document.addEventListener("fullscreenchange", sync, { signal });
  dialog.addEventListener("close", () => {
    if (dialog.open) return;
    card.prepend(surface);
    card.style.minHeight = "";
    sync();
    button.focus({ preventScroll: true });
  }, { signal });
  button.addEventListener("click", async () => {
    if (dialog.open) { dialog.close(); return; }
    if (document.fullscreenElement === surface) { await document.exitFullscreen(); return; }
    if (document.fullscreenEnabled && surface.requestFullscreen) {
      try { await surface.requestFullscreen(); return; } catch { /* The embedding host may decline. */ }
    }
    if (signal.aborted || dialog.open) return;
    // Keep the chat scroll position while the same live canvas is in the top layer.
    card.style.minHeight = card.getBoundingClientRect().height + "px";
    dialog.append(surface);
    dialog.showModal();
    sync();
    button.focus({ preventScroll: true });
  }, { signal });
  signal.addEventListener("abort", () => {
    if (dialog.open) dialog.close();
    card.style.minHeight = "";
  }, { once: true });
  return button;
}

class ToolVisual extends HTMLElement {
  scene?: Scene;
  playOnMount = false;
  trial?: Trial | undefined;
  private session?: AbortController;

  connectedCallback(): void {
    if (!this.scene || this.session) return;
    const session = new AbortController();
    this.session = session;
    this.mount(this.scene, session.signal);
    if (this.playOnMount) {
      this.playOnMount = false;
      this.querySelector<HTMLButtonElement>(".visual-controls button")?.click();
    }
  }

  disconnectedCallback(): void { this.session?.abort(); delete this.session; }

  // A program the model wrote: it runs only when its card says so (Run, or the turn
  // that made it), never on its own after a restart.
  private mountCanvas(scene: CanvasScene, signal: AbortSignal): void {
    this.className = "msg tool-visual";
    const title = document.createElement("strong");
    title.textContent = scene.title;
    const status = document.createElement("span");
    const heading = document.createElement("div");
    heading.className = "visual-heading";
    heading.append(title, status);
    let canvas = document.createElement("canvas");
    canvas.className = "canvas-app";
    canvas.tabIndex = 0;
    canvas.setAttribute("aria-label", scene.title + ", interactive canvas");
    const run = document.createElement("button");
    run.type = "button"; run.className = "secondary small"; run.textContent = "Run";
    const fix = document.createElement("button");
    fix.type = "button"; fix.className = "secondary small"; fix.textContent = "Fix"; fix.hidden = true;
    fix.setAttribute("aria-label", "Ask to fix " + scene.title);
    const controls = document.createElement("div");
    controls.className = "visual-controls";
    controls.append(run, fix);
    const source = document.createElement("details");
    const summary = document.createElement("summary"); summary.textContent = "Code";
    const code = document.createElement("code"); code.className = "canvas-code"; code.textContent = scene.code;
    source.append(summary, code);
    const surface = document.createElement("div");
    surface.className = "visual-surface";
    surface.append(heading, canvas, controls, source);
    this.replaceChildren(surface);
    controls.append(fullScreenControl(this, surface, scene.title, signal));

    let app: CanvasApp | undefined, error = "", visible = false;
    // The turn that wrote the program waits to hear how its first run started.
    let trial = this.trial, trialTimer: ReturnType<typeof setTimeout> | undefined;
    this.trial = undefined;
    const tried = (failure: string | null) => {
      if (!trial) return;
      const answer = trial;
      trial = undefined; clearTimeout(trialTimer);
      answer(failure);
    };
    const sync = () => app?.pause(!visible || document.hidden);
    const start = () => {
      if (!canvasAppsSupported()) {
        status.textContent = "This device cannot run canvas programs."; run.disabled = true;
        tried(null);
        return;
      }
      // A canvas hands over its drawing once, so every run gets a fresh one.
      const next = canvas.cloneNode(false) as HTMLCanvasElement;
      canvas.replaceWith(next); canvas = next;
      error = ""; fix.hidden = true;
      status.textContent = "Running";
      run.textContent = "Stop"; run.setAttribute("aria-label", "Stop " + scene.title);
      this.dataset.state = "running";
      app = runCanvasApp(canvas, scene.code, {
        status: text => { if (!error) status.textContent = text; },
        // It has started: a second more without an error, and it works.
        size: () => { if (trial && trialTimer === undefined) trialTimer = setTimeout(() => tried(null), TRIAL_MS); },
        error: text => {
          error = text; status.textContent = "Error: " + text; fix.hidden = false; this.dataset.state = "error";
          tried(text);
        },
        ended: reason => {
          app = undefined;
          run.textContent = "Run"; run.setAttribute("aria-label", "Run " + scene.title);
          if (!error) { status.textContent = reason; this.dataset.state = "stopped"; }
          // Frozen is a failure too; Stop, or another program starting, is not.
          tried(reason === UNRESPONSIVE ? "It froze: it stopped answering for 5 seconds, as an endless loop does." : null);
        },
      });
      sync();
    };
    run.setAttribute("aria-label", "Run " + scene.title);
    run.onclick = () => { if (app) app.stop(); else start(); };
    fix.onclick = () => this.dispatchEvent(new CustomEvent("pr3-canvas-fix", {
      bubbles: true, detail: { title: scene.title, error },
    }));
    const visibility = new IntersectionObserver(entries => {
      visible = entries.some(entry => entry.isIntersecting);
      sync();
    });
    visibility.observe(surface);
    document.addEventListener("visibilitychange", sync, { signal });
    signal.addEventListener("abort", () => {
      visibility.disconnect(); app?.stop(); run.onclick = null; fix.onclick = null;
      tried(null);
    }, { once: true });
    this.dataset.state = "stopped";
    status.textContent = "Press Run to start";
  }

  private mount(scene: Scene, signal: AbortSignal): void {
    if (scene.kind === "canvas") { this.mountCanvas(scene, signal); return; }
    const mazeScene = scene.kind === "maze";
    this.className = "msg tool-visual";
    const title = document.createElement("strong");
    title.textContent = mazeScene ? "Six-key maze" : "Particle field";
    const status = document.createElement("span");
    const heading = document.createElement("div");
    heading.className = "visual-heading";
    heading.append(title, status);
    let canvas = document.createElement("canvas");
    canvas.setAttribute("role", "img");
    const label = mazeScene ? "Six-key maze with the verified route" : "Three rotating particle vortices";
    canvas.setAttribute("aria-label", label);
    canvas.className = mazeScene ? "maze-canvas" : "particle-canvas";
    const play = document.createElement("button");
    play.type = "button"; play.className = "secondary small"; play.textContent = "Play";
    play.setAttribute("aria-label", "Play " + title.textContent.toLowerCase());
    const controls = document.createElement("div");
    controls.className = "visual-controls";
    controls.append(play);
    const scrub = document.createElement("input");
    if (mazeScene) {
      play.disabled = true;
      scrub.type = "range"; scrub.min = "0"; scrub.max = String(scene.route.length); scrub.value = "0"; scrub.disabled = true;
      scrub.setAttribute("aria-label", "Maze step");
      controls.append(scrub);
    }
    const surface = document.createElement("div");
    surface.className = "visual-surface";
    surface.append(heading, canvas, controls);
    this.replaceChildren(surface);
    controls.append(fullScreenControl(this, surface, title.textContent, signal));
    let routeDetails: HTMLDetailsElement | undefined;
    if (mazeScene) {
      routeDetails = document.createElement("details");
      const summary = document.createElement("summary"); summary.textContent = "Route";
      const moves = document.createElement("code"); moves.textContent = scene.route;
      routeDetails.append(summary, moves);
      surface.append(routeDetails);
    }
    let maze: Awaited<ReturnType<typeof loadMaze>> | undefined;
    const elements = scene.kind === "particles" ? orbitalElements(scene.field) : null;
    let gpu: ParticleGPU | undefined, triedGPU = false;
    let time = 0, frame = 0, last = 0, playing = false, visible = false;
    const lastStep = mazeScene ? scene.route.length : 0;
    const step = () => Math.min(Math.floor(time * 8), lastStep);
    const newCanvas = () => {
      const next = canvas.cloneNode(false) as HTMLCanvasElement;
      canvas.replaceWith(next); canvas = next;
    };
    const draw = () => {
      if (signal.aborted) return;
      const box = canvas.getBoundingClientRect();
      if (!box.width || !box.height) return;
      const dpr = Math.min(devicePixelRatio || 1, 2);
      const w = Math.max(1, Math.round(box.width * dpr)), h = Math.max(1, Math.round(box.height * dpr));
      if (w !== canvas.width) canvas.width = w;
      if (h !== canvas.height) canvas.height = h;
      if (maze) {
        drawMaze(canvas, maze, step());
        scrub.value = String(step()); status.textContent = `Step ${step()} of ${lastStep}`;
      } else if (scene.kind === "particles" && elements) {
        if (gpu) gpu.draw(time); else drawParticlePreview(canvas, scene.field, elements, time);
      }
    };
    const pause = () => {
      playing = false; cancelAnimationFrame(frame); frame = 0; last = 0;
      play.textContent = mazeScene && step() === lastStep ? "Replay" : "Play";
      play.setAttribute("aria-label", play.textContent + " " + title.textContent!.toLowerCase());
    };
    const tick = (now: number) => {
      frame = 0;
      if (!playing || !visible || document.hidden || signal.aborted) { last = 0; return; }
      if (last) time += Math.min(.1, (now - last) / 1000);
      last = now; draw();
      if (mazeScene && step() === lastStep) pause();
      else frame = requestAnimationFrame(tick);
    };
    const resumeVisible = () => {
      cancelAnimationFrame(frame); frame = 0; last = 0;
      if (playing && visible && !document.hidden) frame = requestAnimationFrame(tick);
    };
    const fallback = () => {
      if (signal.aborted) return;
      gpu?.dispose(); gpu = undefined;
      newCanvas();
      this.dataset.renderer = "canvas2d";
      status.textContent = "Canvas 2D · 512 particles";
      draw();
    };
    const enableGPU = async () => {
      if (scene.kind !== "particles" || !elements || triedGPU) return;
      triedGPU = true;
      // A canvas can have only one context type. Keep the working preview on screen
      // while the device and pipeline are being acquired.
      const surface = canvas.cloneNode(false) as HTMLCanvasElement;
      try {
        const ready = await openParticleGPU(surface, scene.field, elements, signal, fallback);
        if (signal.aborted) { ready.dispose(); return; }
        gpu = ready; canvas.replaceWith(surface); canvas = surface;
        this.dataset.renderer = "webgpu"; status.textContent = "WebGPU · 2,048 particles"; draw();
      } catch { fallback(); }
    };
    play.onclick = () => {
      if (playing) { pause(); return; }
      if (mazeScene && step() === lastStep) time = 0;
      playing = true; play.textContent = "Pause"; play.setAttribute("aria-label", "Pause " + title.textContent!.toLowerCase());
      void enableGPU(); resumeVisible();
    };
    scrub.oninput = () => { time = Number(scrub.value) / 8; pause(); draw(); };
    const resize = new ResizeObserver(draw);
    resize.observe(surface);
    const visibility = new IntersectionObserver(entries => {
      visible = entries.some(entry => entry.isIntersecting);
      if (visible) draw();
      resumeVisible();
    });
    visibility.observe(surface);
    document.addEventListener("visibilitychange", resumeVisible, { signal });
    signal.addEventListener("abort", () => {
      cancelAnimationFrame(frame); resize.disconnect(); visibility.disconnect(); gpu?.dispose(); play.onclick = null; scrub.oninput = null;
    }, { once: true });
    this.dataset.renderer = "canvas2d";
    if (mazeScene) {
      status.textContent = "Loading map…";
      void loadMaze(scene.route).then(result => {
        if (signal.aborted) return;
        maze = result; play.disabled = false; scrub.disabled = false; draw();
      }).catch(() => {
        if (signal.aborted) return;
        status.textContent = "Map unavailable";
        canvas.hidden = true; controls.hidden = true;
        if (routeDetails) routeDetails.open = true;
      });
    } else { status.textContent = "512 particles · preview"; draw(); }
  }
}

if (!customElements.get("pr3-tool-visual")) customElements.define("pr3-tool-visual", ToolVisual);

/** Returns a mountable chat visualization, or null for unsupported/failed tool results.
 * With `trial`, a canvas program's first run reports how it started. */
export function renderToolVisual(result: ToolResult, playOnMount = false, trial?: Trial): HTMLElement | null {
  if (!result.success) return null;
  let scene: Scene;
  if (result.name === "solve_key_maze" && /^[UDLR]{1,512}$/.test(result.output)) {
    scene = { kind: "maze", route: result.output };
  } else if (result.name === "simulate_particles") {
    const field = parseParticleScene(result.output);
    if (!field) return null;
    scene = { kind: "particles", field };
  } else if (result.name === "create_canvas_app") {
    const app = parseCanvasApp(result.output);
    if (!app) return null;
    scene = { kind: "canvas", ...app };
  } else return null;
  const card = document.createElement("pr3-tool-visual") as ToolVisual;
  card.scene = scene;
  card.playOnMount = scene.kind !== "maze" && playOnMount;
  if (scene.kind === "canvas") card.trial = trial;
  return card;
}
