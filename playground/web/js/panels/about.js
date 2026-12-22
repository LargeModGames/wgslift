import { $, REPOSITORY, element, marked } from "../dom.js";

const box = $("panel-about");
const COSTS = {
  low: "It runs well on a phone.", medium: "A phone draws it with fewer pixels.",
  high: "It needs a fast graphics card.",
};
const link = (href, textContent) => element("a", { href, textContent });

export function showAbout({ title, summary, about = [], shows = [], cost }, openHelp) {
  const help = element("button", { type: "button", textContent: "Keyboard", className: "json" });
  help.onclick = openHelp;
  box.replaceChildren(
    element("h2", { className: "title", textContent: title }),
    ...[summary, ...about].filter(Boolean).map((text) => element("p", {}, ...marked(text))),
    ...(shows.length ? [element("h2", { textContent: "HLSL in this example" }),
      element("p", { className: "tokens", textContent: shows.join(", ") })] : []),
    ...(COSTS[cost] ? [element("p", { className: "dim", textContent: COSTS[cost] })] : []),
    element("h2", { textContent: "wgslift" }),
    element("p", { textContent: "wgslift is a compiler in Rust that translates HLSL to WGSL, the shader language of WebGPU. On this page it runs as WebAssembly, next to naga, which checks each result. Your source stays in this browser. A link that you share holds the source itself." }),
    element("div", { className: "links" }, link(REPOSITORY, "Source and documentation"),
      link("https://crates.io/crates/wgslift", "crates.io"), link(`${REPOSITORY}/issues`, "Issues"), help),
  );
}
