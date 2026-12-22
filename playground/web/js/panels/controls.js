import { $, element } from "../dom.js";

const box = $("panel-controls");

// The shortest number that gives the same f32, so 0.1 is not 0.10000000149.
export function shortFloat(x) {
  for (let digits = 1; digits < 9; digits++) {
    const short = Number(x.toPrecision(digits));
    if (Math.fround(short) === Math.fround(x)) return short;
  }
  return x;
}

const hex = (list) => `#${list.slice(0, 3).map((x) =>
  Math.round(Math.min(1, Math.max(0, x)) * 255).toString(16).padStart(2, "0")).join("")}`;
const fromHex = (text) => [1, 3, 5].map((at) => parseInt(text.slice(at, at + 2), 16) / 255);

let last = 0;

// One parameter. `change(path, list)` gets every new value, and null for the first one.
function control(parameter, change) {
  const { path, label = path, type, size = 1, unit = "", curve } = parameter;
  const initial = [parameter.initial].flat();
  let value = [parameter.value ?? parameter.initial].flat();
  const float = type === "float" || type === "color";
  const { min = Math.min(0, 2 * initial[0]), max = Math.max(1, 2 * initial[0]) } = parameter;
  const step = parameter.step ?? (float ? null : 1);
  const id = `parameter-${++last}`;
  const inputs = [];
  let range = null;

  const log = curve === "log" && min > 0;
  const toRange = (x) => (log ? Math.log(x / min) / Math.log(max / min) : (x - min) / (max - min));
  const fromRange = (t) => {
    const x = log ? min * (max / min) ** t : min + t * (max - min);
    return step ? Math.round(x / step) * step : Number(x.toPrecision(3));
  };
  const show = () => {
    for (const [i, input] of inputs.entries()) {
      if (input !== document.activeElement || input.dataset.held) input.value = float ? shortFloat(value[i]) : value[i];
    }
    if (range) {
      const t = Math.min(1, Math.max(0, toRange(value[0])));
      range.value = t;
      range.style.setProperty("--fill", `${t * 100}%`);
      range.setAttribute("aria-valuetext", `${inputs[0].value} ${unit}`);
    }
    line.classList.toggle("moved", value.some((x, i) => x !== initial[i]));
  };
  const put = (next) => {
    value = next;
    show();
    change(path, value.every((x, i) => x === initial[i]) ? null : value);
  };

  const line = element("div", { className: "control" });
  const name = element("label", { textContent: label, htmlFor: id, title: "Double click for the first value" });
  name.addEventListener("dblclick", () => put([...initial]));
  line.append(name);

  if (type === "bool" && size === 1) {
    const input = element("input", { type: "checkbox", id, checked: !!value[0] });
    input.onchange = () => put([+input.checked]);
    name.addEventListener("dblclick", () => (input.checked = !!initial[0]));
    line.append(input);
    return line;
  }
  if (type === "color") {
    const input = element("input", { type: "color", id, value: hex(value) });
    input.oninput = () => put([...fromHex(input.value), ...value.slice(3)]);
    name.addEventListener("dblclick", () => (input.value = hex(initial)));
    line.append(input);
    return line;
  }

  const numbers = element("span", { className: "value" });
  for (let i = 0; i < size; i++) {
    const input = element("input", {
      type: "text", inputMode: "decimal", autocomplete: "off", ariaLabel: size > 1 ? `${label} ${"xyzw"[i] ?? i}` : label,
    });
    const set = (x) => {
      if (Number.isFinite(x)) put(value.with(i, float ? x : Math.round(x)));
    };
    input.onchange = () => {
      set(input.value.trim() ? Number(input.value.replace(",", ".")) : NaN);
      input.value = float ? shortFloat(value[i]) : value[i];
    };
    input.addEventListener("keydown", (event) => {
      const way = { ArrowUp: 1, ArrowDown: -1 }[event.key];
      if (event.key === "Enter") input.onchange();
      if (!way) return;
      event.preventDefault();
      const size = (step ?? (max - min) / 100) * (event.shiftKey ? 10 : 1);
      set(Number((value[i] + way * size).toPrecision(6)));
      input.value = value[i];
    });
    // A drag on the number changes it.
    input.addEventListener("pointerdown", (event) => {
      if (input === document.activeElement || event.pointerType === "touch") return;
      event.preventDefault();
      input.setPointerCapture(event.pointerId);
      const start = value[i];
      let moved = false;
      const drag = (e) => {
        const way = e.clientX - event.clientX;
        moved ||= Math.abs(way) > 2;
        if (!moved) return;
        line.classList.add("moving");
        const x = size === 1 && range ? fromRange(Math.min(1, Math.max(0, toRange(start) + way / 240)))
          : start + way * (step ?? (max - min) / 240);
        set(Number(x.toPrecision(4)));
      };
      input.addEventListener("pointermove", drag);
      input.addEventListener("lostpointercapture", () => {
        input.removeEventListener("pointermove", drag);
        line.classList.remove("moving");
        if (!moved) input.focus();
      }, { once: true });
    });
    input.addEventListener("focus", () => input.select());
    inputs.push(input);
    numbers.append(input);
  }
  if (unit) numbers.append(element("i", { textContent: unit }));
  line.append(numbers);

  if (size === 1) {
    range = element("input", { type: "range", id, min: 0, max: 1, step: "any" });
    if (step) range.step = step / (max - min);
    range.addEventListener("input", () => {
      line.classList.add("moving");
      put([fromRange(range.valueAsNumber)]);
    });
    range.addEventListener("change", () => line.classList.remove("moving"));
    line.append(range);
  } else {
    inputs[0].id = id;
  }
  show();
  return line;
}

export function showControls(parameters, hint, change) {
  box.replaceChildren(...parameters.map((p) => control(p, change)));
  if (hint) box.append(element("p", { className: "hint", textContent: hint }));
}
