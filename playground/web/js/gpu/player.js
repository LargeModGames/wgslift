// Runs a program on a canvas: the clock, the size of the picture, the pointer, and the
// checks that stop a shader that is too slow.

import { Camera } from "./camera.js";
import { STEP } from "./graph.js";
import { drawTexture } from "./view.js";

const SCALES = [0.35, 0.5, 0.71, 1];
const MAX_PIXELS = 2560 * 1440;
const SLOW = 1000;
// The sizes of the first frames of a program that nobody has run yet.
const FIRST = [[64, 36], [128, 72], [256, 144], [512, 288]];
// The frames that one decision about the size looks at.
const WINDOW = 10;

const median = (list) => [...list].sort((a, b) => a - b)[list.length >> 1];
const sameJson = (a, b) => JSON.stringify(a) === JSON.stringify(b);

export class Player {
  playing = true;
  // The frames that make a still picture good.
  settled = 64;
  #scale = "auto";

  constructor(canvas, gpu, { onFrame, onStop }) {
    Object.assign(this, { canvas, gpu, onFrame, onStop });
    this.format = navigator.gpu.getPreferredCanvasFormat();
    this.context = canvas.getContext("webgpu");
    this.context.configure({ device: gpu.device, format: this.format, alphaMode: "opaque" });
    this.program = null;
    this.stopped = false;
    this.pending = 0;
    this.camera = new Camera();
    this.box = [canvas.clientWidth, canvas.clientHeight].map((n) => n * devicePixelRatio);
    this.visible = true;
    this.pointer = { at: null, down: false, from: null };
    this.resetClock();

    this.abort = new AbortController();
    this.sizes = new ResizeObserver(([entry]) => {
      const { inlineSize: w, blockSize: h } = entry.contentBoxSize[0];
      this.box = [w * devicePixelRatio, h * devicePixelRatio];
      this.dirty = true;
    });
    this.sizes.observe(canvas);
    this.views = new IntersectionObserver(([entry]) => { this.visible = entry.isIntersecting; });
    this.views.observe(canvas);
    this.listen();
    gpu.device.onuncapturederror = ({ error }) => this.stop("error", error.message);
    gpu.lost.then(({ reason, message }) => {
      if (reason !== "destroyed" || !this.destroyed) this.stop("lost", message);
    });
    this.raf = requestAnimationFrame((now) => this.tick(now));
  }

  // ---- Controls ----

  get scale() { return this.#scale; }
  set scale(scale) {
    this.#scale = scale;
    this.resetSize();
  }

  play() {
    this.playing = true;
    this.last = null;
  }

  pause() {
    this.playing = false;
    this.changed();
  }

  // One frame of 1/60 s.
  step() {
    this.playing = false;
    if (this.program && !this.stopped) this.frame(STEP, 1);
  }

  // Goes to a time and stays there. A simulation runs all its steps up to it.
  async seek(time) {
    const { program } = this;
    this.restart();
    this.playing = false;
    if (!program.stateful) this.clock.time = time;
    while (this.clock.time < time - 1e-6 && program === this.program && !this.stopped) {
      this.frame(2 * STEP, 2);
      if (this.clock.frame % 8 === 0) await this.gpu.device.queue.onSubmittedWorkDone();
    }
    this.changed();
  }

  // Also starts a program again that was stopped for its time.
  restart() {
    this.program?.restart();
    this.stopped = false;
    this.resetClock();
    this.resetSize();
  }

  // Turns the camera of the example, for the arrow keys: parts of the picture and notches.
  turn(dx, dy, notches = 0) {
    this.camera.turn(dx, dy, notches);
    this.dirty = true;
  }

  // Measures the program with small pictures, and shows it in place of the one before. That
  // one goes on until then. False when the program is too slow.
  async show(program) {
    const milliseconds = await this.measure(program);
    if (this.destroyed) return false;
    if (milliseconds > SLOW) {
      program.destroy();
      if (!this.program) this.stopped = true;
      this.onStop({ reason: "slow", message: `One frame took ${(milliseconds / 1000).toFixed(1)} s.`, milliseconds });
      return false;
    }
    const old = this.program;
    const same = old?.example.id === program.example.id && old?.example.id !== undefined;
    program.restart();
    if (old) {
      program.resize(old.size);
      if (same) program.adopt(old);
      old.destroy();
    }
    if (!sameJson(old?.example.camera, program.example.camera)) {
      this.camera = new Camera(program.example.camera);
    }
    this.program = program;
    this.canvas.style.touchAction = program.usesCamera || program.usesPointer ? "none" : "pan-y";
    this.stopped = false;
    this.seen = program.version;
    this.dirty = true;
    if (!same) {
      this.resetClock();
      this.resetSize();
    } else if (!this.playing) {
      this.changed();
    }
    return true;
  }

  // The time of a small frame. The picture grows as long as the next one cannot take long.
  async measure(program) {
    const { device } = this.gpu;
    let milliseconds = 0;
    for (const size of FIRST) {
      program.resize(size);
      const texture = device.createTexture({
        size, format: this.format, usage: GPUTextureUsage.RENDER_ATTACHMENT,
      });
      const start = performance.now();
      program.render(texture.createView(), { ...this.inputs(0, size), time: 0, frame: 0 });
      await device.queue.onSubmittedWorkDone();
      milliseconds = performance.now() - start;
      texture.destroy();
      if (milliseconds > 100 || this.destroyed) break;
    }
    return milliseconds;
  }

  // ---- The clock ----

  resetClock() {
    this.clock = { time: 0, frame: 0, still: 0 };
    this.last = null;
    this.debt = 0;
    this.camera.reset();
    this.dirty = true;
  }

  // The picture is another one from now on, so its mean starts again.
  changed() {
    this.clock.still = 0;
    this.dirty = true;
  }

  tick(now) {
    if (this.destroyed) return;
    this.raf = requestAnimationFrame((next) => this.tick(next));
    const { program } = this;
    if (!program || this.stopped || !this.visible || this.pending > 1) return;
    const seconds = this.last === null ? STEP : Math.min(0.1, (now - this.last) / 1000);
    this.last = now;
    if (this.seen !== program.version) {
      this.seen = program.version;
      this.changed();
    }
    if (this.camera.follow(seconds) && program.usesCamera) this.changed();
    const settles = this.growing || (program.accumulates && this.clock.still < this.settled);
    if (!(this.playing && program.moves) && !this.dirty && !settles) return;
    let steps = 0;
    if (this.playing) {
      this.debt = Math.min(2, this.debt + seconds / STEP);
      steps = Math.floor(this.debt + 0.01);
      this.debt = Math.max(0, this.debt - steps);
    }
    this.frame(this.playing ? seconds : 0, steps);
  }

  inputs(delta, size) {
    const { time, frame, still } = this.clock;
    return {
      time, delta, frame, framesStill: still, camera: this.camera.view(time, size[0] / size[1]),
      mouse: this.pointer.at ?? [0.5 + 0.28 * Math.sin(time * 0.5), 0.45 + 0.22 * Math.sin(time * 0.83 + 1)],
      mouseDown: this.pointer.down ? 1 : 0,
    };
  }

  frame(delta, steps) {
    const { program, gpu, canvas, clock } = this;
    this.dirty = false;
    clock.time += delta;
    const size = this.pictureSize();
    if (size.some((n, i) => n !== program.size[i])) {
      [canvas.width, canvas.height] = size;
      program.resize(size);
      clock.still = 0;
    }
    const start = performance.now();
    const times = program.render(this.context.getCurrentTexture().createView(),
      this.inputs(delta, size), steps);
    clock.frame++;
    clock.still++;
    this.snapshots?.splice(0).forEach((take) => take(createImageBitmap(canvas)));
    this.pending++;
    const { time, frame } = clock;
    Promise.all([gpu.device.queue.onSubmittedWorkDone(), times]).then(([, list]) => {
      this.pending--;
      const frameMilliseconds = performance.now() - start;
      if (this.destroyed || program !== this.program) return;
      const passes = (list ?? []).map((milliseconds, i) => ({
        name: program.blocks[i].passes.map((p) => p.name).join(", "), milliseconds,
      })).filter((p) => p.milliseconds !== null);
      const gpuMilliseconds = list && passes.reduce((sum, p) => sum + p.milliseconds, 0);
      const cost = gpuMilliseconds ?? frameMilliseconds;
      this.onFrame({ frame, time, width: size[0], height: size[1], gpuMilliseconds, frameMilliseconds, passes });
      if (cost > SLOW && !document.hidden) {
        this.stop("slow", `One frame took ${(cost / 1000).toFixed(1)} s.`, cost);
      } else {
        this.adapt(cost);
      }
    }, (e) => this.stop("lost", e.message));
  }

  // ---- The size ----

  resetSize() {
    this.level = 0;
    this.most = SCALES.length - 1;
    this.growing = this.#scale === "auto";
    this.costs = [];
    this.dirty = true;
  }

  pictureSize() {
    const scale = this.#scale === "auto" ? SCALES[this.level] : this.#scale;
    const fit = Math.min(1, Math.sqrt(MAX_PIXELS / Math.max(1, this.box[0] * this.box[1])));
    return this.box.map((n) => Math.max(1, Math.round(n * scale * fit)));
  }

  // A step up has twice the pixels. A size that was too slow is not tried again.
  adapt(cost) {
    if (this.#scale !== "auto") return;
    this.costs.push(cost);
    if (this.costs.length < WINDOW) return;
    const usual = median(this.costs);
    this.costs = [];
    if (usual > 22 && this.level > 0) {
      this.most = --this.level;
      this.dirty = true;
    } else if (usual < 7 && this.level < this.most) {
      this.level++;
      this.dirty = true;
    } else {
      this.growing = false;
    }
  }

  // ---- The pointer ----

  listen() {
    const { canvas, pointer } = this;
    const place = (e) => {
      const { left, top, width, height } = canvas.getBoundingClientRect();
      return [(e.clientX - left) / width, (e.clientY - top) / height];
    };
    const on = (type, listener, options) =>
      canvas.addEventListener(type, listener, { signal: this.abort.signal, ...options });
    on("pointerdown", (e) => {
      if (e.button) return;
      canvas.setPointerCapture(e.pointerId);
      Object.assign(pointer, { at: place(e), down: true, from: place(e) });
      this.dirty = true;
    });
    on("pointermove", (e) => {
      const at = place(e);
      if (pointer.down && this.program?.usesCamera) this.turn(at[0] - pointer.from[0], at[1] - pointer.from[1]);
      Object.assign(pointer, { at, from: at });
      if (this.program?.usesPointer) this.changed();
    });
    const up = () => {
      pointer.down = false;
      if (this.program?.usesPointer) this.changed();
    };
    on("pointerup", up);
    on("pointercancel", up);
    on("wheel", (e) => {
      if (!this.program?.example.camera || this.camera.settings.eye) return;
      e.preventDefault();
      this.turn(0, 0, Math.sign(e.deltaY) * Math.min(1, Math.abs(e.deltaY) / 100));
    }, { passive: false });
  }

  // ---- What the page asks for ----

  // The picture as an ImageBitmap. A canvas has its picture only in the task that drew it.
  snapshot() {
    if (this.stopped || !this.program) return Promise.reject(new Error("No shader runs."));
    return new Promise((take) => {
      (this.snapshots ??= []).push(take);
      this.dirty = true;
    });
  }

  // A buffer as { kind: "buffer", count, columns, rows }, or a texture as
  // { kind: "texture", image }.
  async read(name) {
    const found = await this.program?.read(name);
    if (!found || found.kind === "buffer") return found ?? null;
    const { width, height } = found.texture.texture;
    const scale = Math.min(1, 640 / width);
    const size = [width, height].map((n) => Math.max(1, Math.round(n * scale)));
    const canvas = new OffscreenCanvas(...size);
    const context = canvas.getContext("webgpu");
    context.configure({ device: this.gpu.device, format: this.format, alphaMode: "opaque" });
    const encoder = this.gpu.device.createCommandEncoder();
    drawTexture(this.gpu, encoder, found.texture, context.getCurrentTexture().createView(), this.format, size);
    this.gpu.device.queue.submit([encoder.finish()]);
    return { kind: "texture", image: await createImageBitmap(canvas) };
  }

  stop(reason, message, milliseconds = null) {
    if (this.stopped || this.destroyed) return;
    this.stopped = true;
    this.onStop({ reason, message, milliseconds });
  }

  destroy() {
    this.destroyed = true;
    cancelAnimationFrame(this.raf);
    this.abort.abort();
    this.sizes.disconnect();
    this.views.disconnect();
    this.program?.destroy();
    this.context.unconfigure();
  }
}
