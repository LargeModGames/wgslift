// The camera of an example. The pointer turns it around a target, or turns the view at a
// fixed place, and it follows with some delay. y is up and z goes into the picture, as
// in Direct3D.

const RADIANS = Math.PI / 180;
const clamp = (x, [low, high]) => Math.min(high, Math.max(low, x));
export const cross = ([a, b, c], [d, e, f]) => [b * f - c * e, c * d - a * f, a * e - b * d];
const dot = (a, b) => a.reduce((sum, x, i) => sum + x * b[i], 0);
const unit = (a) => a.map((x) => x / Math.sqrt(dot(a, a)));
const along = (a, b, t) => a.map((x, i) => x + b[i] * t);

export const DEFAULTS = {
  start: [18, 28, 4.2], pitch: [-85, 85], yaw: [-Infinity, Infinity], distance: [1.5, 12],
  target: [0, 0, 0], eye: null, roll: 0, fov: 40, drift: null,
};

export class Camera {
  constructor(settings = {}) {
    this.settings = { ...DEFAULTS, ...settings };
    this.reset();
  }

  reset() {
    this.goal = [...this.settings.start];
    this.now = [...this.settings.start];
  }

  // The pointer moved by a part of the picture, or the wheel by a number of notches.
  turn(dx, dy, notches = 0) {
    const { pitch, yaw, distance, eye } = this.settings;
    const sign = eye ? -1 : 1;
    this.goal[0] = clamp(this.goal[0] + sign * dy * 90, pitch);
    this.goal[1] = clamp(this.goal[1] + sign * dx * 180, yaw);
    this.goal[2] = clamp(this.goal[2] * 1.12 ** notches, distance);
  }

  // Moves towards the goal. True while that changes the picture.
  follow(seconds) {
    const part = 1 - Math.exp(-seconds * 9);
    const moves = this.goal.some((g, i) => Math.abs(g - this.now[i]) > 1e-3);
    this.now = moves ? this.now.map((x, i) => x + (this.goal[i] - x) * part) : [...this.goal];
    return moves;
  }

  // What the shaders get at a time.
  view(time, aspect) {
    const { target, eye: place, roll, fov, drift } = this.settings;
    const turn = drift ? 2 * Math.PI * time / drift.seconds : 0;
    const pitch = (this.now[0] + (drift?.pitch ?? 0) * Math.sin(turn * 0.71 + 1)) * RADIANS;
    const yaw = (this.now[1] + (drift?.yaw ?? 0) * Math.sin(turn)) * RADIANS;
    const forward = [
      Math.cos(pitch) * Math.sin(yaw), -Math.sin(pitch), Math.cos(pitch) * Math.cos(yaw),
    ];
    const eye = place ?? along(target, forward, -this.now[2]);
    const flat = unit(cross([0, 1, 0], forward));
    const top = cross(forward, flat);
    const [c, s] = [Math.cos(roll * RADIANS), Math.sin(roll * RADIANS)];
    const right = flat.map((x, i) => x * c + top[i] * s);
    const up = top.map((x, i) => x * c - flat[i] * s);
    const zoom = Math.tan(fov * RADIANS / 2);
    const [near, far] = [0.05, 2000];
    const depth = far / (far - near);
    // The rows of a matrix for mul(matrix, vector). `fov` is the angle across the width.
    const viewProjection = [
      ...along([0, 0, 0], right, 1 / zoom), -dot(right, eye) / zoom,
      ...along([0, 0, 0], up, aspect / zoom), -dot(up, eye) * aspect / zoom,
      ...along([0, 0, 0], forward, depth), -dot(forward, eye) * depth - near * depth,
      ...forward, -dot(forward, eye),
    ];
    return { eye, basis: [right, up, forward], zoom, viewProjection };
  }
}
