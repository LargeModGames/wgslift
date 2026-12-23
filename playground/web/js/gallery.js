import { $, element } from "./dom.js";

const box = $("gallery");

const picture = ({ id, poster }) => (poster
  ? element("img", { src: `examples/${id}/${poster}`, alt: "", loading: "lazy", width: 176, height: 99 })
  : element("span", { className: "none", textContent: "HLSL" }));

const row = (e) => element("a", { href: `#e=${e.id}` }, picture(e), element("span", {},
  element("b", { textContent: e.title }), element("span", { textContent: e.summary }),
  element("small", { className: "tokens", textContent: (e.shows ?? []).join(", ") })));

// `own()` gives the names of the own shaders, each with a function that opens it.
export function fillGallery(examples, own) {
  const groups = Map.groupBy(examples, (e) => e.group);
  const mine = element("div", { className: "own" });
  // There can be others each time.
  box.onbeforetoggle = ({ newState }) => newState === "open" && mine.replaceChildren(
    element("p", { textContent: "Your own HLSL" }),
    ...Object.entries(own()).map(([textContent, open]) => element("button", { type: "button", textContent, onclick() {
      box.hidePopover();
      open();
    } })),
  );
  box.replaceChildren(
    mine,
    ...[...groups].flatMap(([group, list]) => [element("h2", { textContent: group }), ...list.map(row)]),
  );
}

export function markExample(id) {
  for (const link of box.querySelectorAll("a")) {
    const is = link.getAttribute("href") === `#e=${id}`;
    link.setAttribute("aria-current", is);
    link.autofocus = is;
  }
}

box.addEventListener("click", (event) => {
  // The same example again gives no change of the address.
  if (event.target.closest("a") && !event.ctrlKey && !event.metaKey) box.hidePopover();
});
box.addEventListener("keydown", (event) => {
  const links = [...box.querySelectorAll("a, button")];
  const at = links.indexOf(document.activeElement);
  const next = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: links.length - 1 }[event.key];
  if (next === undefined) return;
  event.preventDefault();
  links[Math.min(links.length - 1, Math.max(0, next))].focus();
});
