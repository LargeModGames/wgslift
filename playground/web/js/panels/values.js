import { $, count, element, shortFloat } from "../dom.js";

const box = $("values");

export const table = (heads, rows) => element("table", {},
  element("thead", {}, element("tr", {}, ...heads.map((h) => element("th", { scope: "col", textContent: h })))),
  element("tbody", {}, ...rows.map((cells) =>
    element("tr", {}, ...cells.map((cell) => element("td", { textContent: cell }))))));

export const numbers = ({ columns, rows, count: all }) => [
  table(["", ...columns.map((c) => c.path || c.type)],
    rows.map((cells, i) => [i, ...cells.map((list, c) =>
      list.map((x) => (columns[c].type.startsWith("float") ? shortFloat(x) : x)).join(", "))])),
  ...(all > rows.length ? [element("p", { textContent: `The first ${rows.length} of ${count(all, "element")}.` })] : []),
];

let shown = "[]";

// The values that a compute shader left in its buffers.
export function showValues(buffers) {
  const now = JSON.stringify(buffers);
  if (now === shown) return;
  shown = now;
  box.hidden = !buffers.length;
  box.replaceChildren(...buffers.map((buffer) =>
    element("section", {}, element("h3", { textContent: buffer.name }), ...numbers(buffer))));
}
