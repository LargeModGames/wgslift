import { $, count, element } from "../dom.js";

const box = $("values");

export const table = (heads, rows) => element("table", {},
  element("thead", {}, element("tr", {}, ...heads.map((h) => element("th", { scope: "col", textContent: h })))),
  element("tbody", {}, ...rows.map((cells) =>
    element("tr", {}, ...cells.map((cell) => element("td", { textContent: cell }))))));

const short = (x) => (Number.isInteger(x) ? String(x) : String(Number(x.toPrecision(5))));

let shown = "[]";

// The values that a compute shader left in its buffers.
export function showValues(buffers) {
  const now = JSON.stringify(buffers);
  if (now === shown) return;
  shown = now;
  box.hidden = !buffers.length;
  box.replaceChildren(...buffers.flatMap(({ name, columns, rows, count: all }) => [
    element("h3", { textContent: name }),
    table(["", ...columns.map((c) => c.path || c.type)],
      rows.map((cells, i) => [i, ...cells.map((list) => list.map(short).join(", "))])),
    ...(all > rows.length ? [element("p", { textContent: `The first ${rows.length} of ${count(all, "element")}.` })] : []),
  ]));
}
