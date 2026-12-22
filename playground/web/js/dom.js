export const $ = (id) => document.getElementById(id);

// Text goes into the page through `textContent` only.
export function element(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

// `code` in a message gets the font of the source.
export const marked = (text) => text.split(/`([^`\n]+)`/).map((part, i) =>
  (i % 2 ? element("code", { textContent: part }) : part));

export function icon(name) {
  const make = (tag) => document.createElementNS("http://www.w3.org/2000/svg", tag);
  const [svg, use] = [make("svg"), make("use")];
  use.setAttribute("href", `#i-${name}`);
  svg.append(use);
  return svg;
}

// The shortest number that gives the same f32, so 0.1 is not 0.10000000149.
export function shortFloat(x) {
  for (let digits = 1; digits < 9; digits++) {
    const short = Number(x.toPrecision(digits));
    if (Math.fround(short) === Math.fround(x)) return short;
  }
  return x;
}

export const count = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
export const calm = matchMedia("(prefers-reduced-motion: reduce)");
export const narrow = matchMedia("(max-width: 899px), (max-width: 1000px) and (max-height: 500px)");
export const wide = matchMedia("(min-width: 1200px)");
export const REPOSITORY = "https://github.com/LargeModGames/wgslift";
