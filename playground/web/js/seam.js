// The line where HLSL and WGSL meet: it links their blocks, and it is the splitter.
import { blocks, link } from "./languages.js";

const SPACE = "http://www.w3.org/2000/svg";

// The longest list of pairs whose blocks have the same order on both sides.
function ordered(pairs) {
  const best = pairs.map(() => ({ length: 1, before: -1 }));
  let last = -1;
  pairs.forEach(([, y], i) => {
    for (let j = 0; j < i; j++) {
      if (pairs[j][1] < y && best[j].length >= best[i].length) {
        best[i] = { length: best[j].length + 1, before: j };
      }
    }
    if (last < 0 || best[i].length > best[last].length) last = i;
  });
  const list = [];
  for (; last >= 0; last = best[last].before) list.unshift(pairs[last]);
  return list;
}

export function createSeam(box, left, right) {
  const svg = box.querySelector("svg");
  let pairs = [];
  let hovered = null;
  let lit = null;
  // The side that the user scrolls. The other one follows it.
  let driver = left;
  let anchors = null;
  let shift = 0;
  let linked = false;
  let waits = false;

  const inside = ({ from, to }, at) => from <= at && at <= to;
  // The smallest block at a place, so a method wins over its struct.
  const find = (side, at) => {
    let found = null;
    for (const pair of pairs) {
      const block = (side === left ? [pair.left] : pair.right).find((b) => inside(b, at));
      if (block && (!found || block.to - block.from < found.size)) {
        found = { pair, size: block.to - block.from };
      }
    }
    return found?.pair ?? null;
  };
  const place = (side, block) => side.line(block.from)[0];

  function light(pair) {
    if (pair === lit) return;
    lit = pair;
    left.paint("lit", pair ? [pair.left] : []);
    right.paint("lit", pair ? pair.right : []);
    drawSoon();
  }

  // The block under the pointer, else under the caret, else at the reading line.
  function choose() {
    if (hovered) return light(find(...hovered));
    const { scrollDOM } = driver.view;
    for (const side of [left, right]) {
      if (!side.view.hasFocus) continue;
      const { head } = side.view.state.selection.main;
      const area = side.view.scrollDOM.getBoundingClientRect();
      const y = side.line(head)[0];
      if (!linked || (y >= area.top && y < area.bottom)) return light(find(side, head));
    }
    const y = scrollDOM.scrollTop + reading(scrollDOM) * scrollDOM.clientHeight;
    light(linked ? find(driver, driver.view.lineBlockAtHeight(y).from) : null);
  }

  // ---- Scrolling ----

  // 0 at the top of the text and 1 at its end, so both texts start and end together.
  const reading = ({ scrollTop, scrollHeight, clientHeight }) =>
    Math.min(1, scrollTop / Math.max(1, scrollHeight - clientHeight));

  function findAnchors() {
    const height = (side, at) => side.view.lineBlockAt(at).top;
    const middle = pairs.slice(0, 400).map(({ left: a, right: [b] }) => [height(left, a.from), height(right, b.from)]);
    return [[0, 0], ...ordered(middle.sort(([a], [b]) => a - b)),
      [left.view.contentHeight, right.view.contentHeight]];
  }

  function follow() {
    anchors ??= findAnchors();
    const other = driver === left ? right : left;
    const [from, to] = driver === left ? [0, 1] : [1, 0];
    const { scrollDOM } = driver.view;
    const ratio = reading(scrollDOM);
    const y = scrollDOM.scrollTop + ratio * scrollDOM.clientHeight;
    let i = anchors.findIndex((a, n) => n && a[from] >= y);
    if (i < 0) i = anchors.length - 1;
    const [a, b] = [anchors[i - 1], anchors[i]];
    const part = Math.min(1, (y - a[from]) / Math.max(1, b[from] - a[from]));
    const target = a[to] + part * (b[to] - a[to]) - ratio * other.view.scrollDOM.clientHeight;
    other.scrollTo(target + shift);
    shift = Math.abs(shift) < 2 ? 0 : shift * 0.8;
  }

  // Brings the partner of the lit block next to it, or to the top of its editor.
  function meet(side = left) {
    if (!lit) return;
    const other = side === left ? right : left;
    const [own, partner] = side === left ? [lit.left, lit.right[0]] : [lit.right[0], lit.left];
    const area = other.view.scrollDOM.getBoundingClientRect();
    if (!area.height) return;
    const wanted = linked ? Math.max(place(side, own), area.top + 8) : area.top + 8;
    const before = other.view.scrollDOM.scrollTop;
    const target = before + place(other, partner) - wanted;
    driver = side;
    if (linked) shift = target - before;
    other.scrollTo(target, true);
  }

  // ---- Drawing ----

  function drawSoon() {
    if (waits) return;
    waits = true;
    requestAnimationFrame(() => {
      waits = false;
      draw();
    });
  }

  function draw() {
    const area = box.getBoundingClientRect();
    if (!linked || !area.width) return svg.replaceChildren();
    const middle = area.width / 2;
    const visible = (y) => y > -10 && y < area.height;
    const paths = [];
    const add = (className, d) => {
      const path = document.createElementNS(SPACE, "path");
      path.setAttribute("class", className);
      path.setAttribute("d", d);
      paths.push(path);
    };
    const curve = (a, b) => `C${middle} ${a} ${middle} ${b}`;
    for (const pair of pairs) {
      if (pair === lit) continue;
      const [a, b] = [left.line(pair.left.from), right.line(pair.right[0].from)]
        .map(([top, bottom]) => (top + bottom) / 2 - area.top);
      if (visible(a) && visible(b)) add("", `M0 ${a}${curve(a, b)} ${area.width} ${b}`);
    }
    for (const block of lit?.right ?? []) {
      const ends = (side, { from, to }) => [side.line(from)[0] - area.top, side.line(to)[1] - area.top];
      const [a, a2] = ends(left, lit.left);
      const [b, b2] = ends(right, block);
      if (a2 < 0 && b2 < 0) continue;
      add("band", `M-10 ${a}H0${curve(a, b)} ${area.width} ${b}V${b2}${curve(b2, a2)} 0 ${a2}H-10Z`);
      add("edge", `M0 ${a}${curve(a, b)} ${area.width} ${b}`);
    }
    svg.replaceChildren(...paths);
  }

  for (const side of [left, right]) {
    for (const type of ["pointerenter", "wheel", "touchstart", "focusin"]) {
      side.view.dom.addEventListener(type, () => (driver = side), { passive: true });
    }
  }

  return {
    // Reads both texts again.
    update() {
      pairs = link(blocks(left.text), blocks(right.text));
      anchors = null;
      light(null);
      choose();
      drawSoon();
    },
    // `linked`: the texts are next to each other.
    arrange(value) {
      linked = value;
      anchors = null;
      if (linked) follow();
      choose();
      drawSoon();
    },
    moved() {
      if (linked) {
        anchors = null;
        drawSoon();
      }
    },
    scrolled(side) {
      if (linked && side === driver) follow();
      if (!hovered) choose();
      drawSoon();
    },
    hover(side, at) {
      hovered = at === null ? null : [side, at];
      choose();
    },
    caret: choose,
    press(side) {
      choose();
      meet(side);
    },
    // Lights a block by its name in the HLSL.
    name(name) {
      if (name === null) return choose();
      light(pairs.find((p) => p.left.name === name) ?? null);
    },
    meet,
  };
}
