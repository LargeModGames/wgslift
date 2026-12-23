// The bytes of a buffer: where each value of a layout lies, and what the page writes there.

// The vectors and matrices of a layout, each with the offsets of its components in the
// order of HLSL: one row after the other.
export function* leaves(layout, offset, path) {
  const { type, rows = 1, stride } = layout;
  if (type === "struct") {
    for (const m of layout.members) {
      yield* leaves(m.layout, offset + m.offset, path ? `${path}.${m.name}` : m.name);
    }
  } else if (type === "array") {
    for (let i = 0; i < layout.len; i++) {
      yield* leaves(layout.element, offset + i * stride, `${path}[${i}]`);
    }
  } else {
    const columns = layout.columns ?? layout.components;
    const offsets = Array.from({ length: rows * columns }, (_, i) => {
      const [row, column] = [Math.floor(i / columns), i % columns];
      if (type === "vector") return offset + 4 * column;
      return offset + (layout.columnMajor
        ? column * stride + 4 * row
        : row * stride + 4 * column);
    });
    yield { path, scalar: layout.scalar, rows, columns, matrix: type === "matrix", offsets };
  }
}

export function read(view, { scalar, offsets }) {
  return offsets.map((at) =>
    scalar === "float" ? view.getFloat32(at, true)
      : scalar === "int" ? view.getInt32(at, true) : view.getUint32(at, true));
}

export function write(view, { scalar, offsets }, values) {
  offsets.forEach((at, i) => {
    if (scalar === "float") view.setFloat32(at, values[i], true);
    else view.setInt32(at, values[i], true);
  });
}

export const identity = ({ offsets, columns }) =>
  offsets.map((_, i) => (Math.floor(i / columns) === i % columns ? 1 : 0));

export const typeOf = ({ scalar, rows, columns, matrix }) =>
  scalar + (matrix ? `${rows}x${columns}` : columns > 1 ? columns : "");

// The names that the page fills in each step of a pass. Each has the names in HLSL, the
// text for the page, the values, and what makes them change: "time", "view" or "step".
const LIVE = [
  ["time", /^(time|seconds|(total|elapsed|global|game|current)time)$/, "seconds",
    (f) => Array(4).fill(f.time), "time"],
  ["delta", /^(delta|deltatime|timedelta|frametime|dt)$/, "seconds since the last frame",
    (f) => Array(4).fill(f.delta), "time"],
  ["frame", /^frame(count|index|number)?$/, "the number of the frame",
    (f) => Array(4).fill(f.frame), "time"],
  ["framesStill", /^framesstill$/, "frames since the view or a value changed",
    (f) => Array(4).fill(f.framesStill), "view"],
  ["iteration", /^iteration$/, "the number of the step in this frame",
    (f) => Array(4).fill(f.iteration), "step"],
  ["resolution", /^(resolution|viewport|(screen|viewport|render|target|output|window)size)$/,
    "size of the image that the pass writes",
    ({ size: [w, h] }, n) => [w, h, ...(n === 3 ? [1] : [1 / w, 1 / h])], "step"],
  ["texelSize", /^((texel|pixel)size|(inv|inverse|rcp)resolution)$/, "1 / resolution",
    ({ size: [w, h] }) => [1 / w, 1 / h, w, h], "step"],
  ["mouse", /^(mouse|cursor|pointer)(pos|position)?$/, "the pointer, 0 to 1",
    (f) => [...f.mouse, 0, 0], "view"],
  ["mouseDown", /^(mouse|cursor|pointer)(down|pressed)$/, "1 while the pointer is down",
    (f) => Array(4).fill(f.mouseDown), "view"],
  ["eye", /^(eye|camera|view)(pos|position)?$/, "the position of the camera",
    (f) => [...f.camera.eye, 1], "view"],
  ["zoom", /^zoom$/, "the tangent of half the angle of view", (f) => Array(4).fill(f.camera.zoom),
    "view"],
];
const LIVE_MATRIX = [
  ["camera", 3, /^(camera|view)(rotation|basis)?$/, "rows: right, up and forward of the camera",
    (f) => f.camera.basis.flat(), "view"],
  // A `view` beside a `projection` keeps 1 on its diagonal, so the product is right.
  ["viewProjection", 4, /^(unity|[gu])?(m|mat(rix)?)?((model|world)?(view)?proj(ection)?|[mw]?vp)(mat(rix)?)?$/,
    "from the world to the screen, for mul(matrix, vector)", (f) => f.camera.viewProjection,
    "view"],
];

function liveOf(leaf, simple) {
  if (leaf.matrix) {
    return LIVE_MATRIX.find(([, n, names]) =>
      n === leaf.rows && n === leaf.columns && names.test(simple));
  }
  const found = LIVE.find(([, names]) => names.test(simple));
  return found && [found[0], 0, ...found.slice(1)];
}

// `mul(vector, matrix)` takes the columns of what `mul(matrix, vector)` takes the rows.
const isSecond = (name, text) => new RegExp(`,\\s*(\\w+\\.)?${name}\\s*\\)`).test(text);
const turned = (matrix) => matrix.map((_, i) => matrix[i % 4 * 4 + (i >> 2)]);

// One value in a uniform buffer: a leaf with its path in the page, its first value, and
// for a name that the page fills, how. `text` is the HLSL that uses it.
export function uniformField(buffer, member, leaf, text = "") {
  const last = leaf.path.split(".").pop();
  const simple = last.replace(/[^a-z0-9]/gi, "").toLowerCase()
    .replace(/^[giuf](?=time|resolution|mouse|frame)/, "");
  const [liveName, , , liveText, live, moves] = liveOf(leaf, simple) ?? [];
  const float = leaf.scalar === "float";
  const color = float && !leaf.matrix && leaf.columns > 2 && /colou?r|tint|albedo/.test(simple);
  const initial = member.default
    ? read(new DataView(Uint8Array.from(member.default).buffer),
      { ...leaf, offsets: leaf.offsets.map((at) => at - member.offset) })
    : leaf.matrix ? identity(leaf)
      : leaf.offsets.map((_, i) => (float && i < 3 && !color ? 0.5 : 1));
  return {
    ...leaf, path: buffer === "$Globals" ? leaf.path : `${buffer}.${leaf.path}`, last, color,
    initial, liveName, liveText, moves,
    live: liveName === "viewProjection" && isSecond(last, text) ? (f) => turned(live(f)) : live,
  };
}

// A step of about 1/200 of the range: 1, 2 or 5 times a power of ten.
function stepOf(range) {
  const power = 10 ** Math.floor(Math.log10(range / 200));
  return power * [1, 2, 5, 10].find((n) => n * power >= range / 200 * 0.999);
}

// The control for a field: `given` is what the example says about it. A value there is for
// Direct3D 9, where wgslift makes a constant of a global with an initial value.
export function parameterOf(field, given = {}) {
  const initial = given.value === undefined ? field.initial : [given.value].flat();
  const type = given.color || (field.color && given.color !== false) ? "color"
    : field.scalar === "uint" ? "int" : field.scalar;
  const largest = Math.max(...initial.map(Math.abs));
  const least = Math.min(...initial) < 0 ? -2 * largest : 0;
  const { min = least, max = type === "color" ? 1 : Math.max(1, 2 * largest) } = given;
  const value = field.columns === 1 ? initial[0] : initial;
  return {
    path: field.path, label: given.label ?? field.last, type, size: field.columns, min, max,
    step: given.step ?? (type === "float" || type === "color" ? stepOf(max - min) : 1),
    unit: given.unit ?? "", curve: given.curve ?? "linear", value, initial: value,
  };
}
