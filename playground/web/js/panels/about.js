import { $, element, marked } from "../dom.js";

const COSTS = {
  low: "It runs well on a phone.", medium: "A phone draws it with fewer pixels.",
  high: "It needs a fast graphics card.",
};

export function showAbout({ title, summary, about = [], shows = [], cost }) {
  $("about-example").replaceChildren(
    element("h2", { className: "title", textContent: title }),
    ...[summary, ...about].filter(Boolean).map((text) => element("p", {}, ...marked(text))),
    ...(shows.length ? [element("h2", { textContent: "HLSL in this example" }),
      element("p", { className: "tokens", textContent: shows.join(", ") })] : []),
    ...(COSTS[cost] ? [element("p", { className: "dim", textContent: COSTS[cost] })] : []),
  );
}
