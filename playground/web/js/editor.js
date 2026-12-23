// The two editors. Each one is in a shadow root: there CodeMirror needs no inline style,
// so the Content-Security-Policy stays strict.
import {
  Decoration, EditorSelection, EditorState, EditorView, GutterMarker, HighlightStyle, Prec, RangeSet,
  StateEffect, StateField, bracketMatching, codeFolding, defaultKeymap, drawSelection, foldGutter,
  foldKeymap, foldService, gutterLineClass, highlightActiveLine, highlightActiveLineGutter,
  highlightSelectionMatches, highlightSpecialChars, history, historyKeymap, indentOnInput, indentUnit,
  indentWithTab, isolateHistory, keymap, lineNumbers, search, searchKeymap, setDiagnostics,
  syntaxHighlighting, tags,
} from "../vendor/codemirror.js";
import { calm, element, marked } from "./dom.js";
import { foldRange } from "./languages.js";

const sheet = new CSSStyleSheet();
sheet.replaceSync(await (await fetch(new URL("../css/code.css", import.meta.url))).text());

const colors = HighlightStyle.define([
  { tag: tags.comment, class: "c" }, { tag: tags.keyword, class: "k" },
  { tag: tags.typeName, class: "t" }, { tag: tags.number, class: "n" }, { tag: tags.meta, class: "r" },
]);

// A class on whole lines and on their numbers. The value is the start of each line.
function lineClass(name) {
  const set = StateEffect.define();
  const line = Decoration.line({ class: name });
  const mark = new class extends GutterMarker {
    elementClass = name;
  }();
  const ranges = (range) => (starts) => RangeSet.of(starts.map((at) => range.range(at)));
  const field = StateField.define({
    create: () => [],
    update(starts, transaction) {
      const { doc } = transaction.state;
      for (const effect of transaction.effects) if (effect.is(set)) return effect.value;
      if (!transaction.docChanged || !starts.length) return starts;
      return [...new Set(starts.map((at) => doc.lineAt(transaction.changes.mapPos(at)).from))];
    },
    provide: (f) => [
      EditorView.decorations.from(f, ranges(line)), gutterLineClass.from(f, ranges(mark)),
    ],
  });
  return { set, field };
}
const CLASSES = Object.fromEntries(["lit", "wrong", "doubt", "fresh"].map((name) => [name, lineClass(name)]));

// The starts of the lines that a range touches.
function lineStarts(doc, from, to) {
  const starts = [];
  for (let line = doc.lineAt(Math.min(from, doc.length)); ; line = doc.line(line.number + 1)) {
    starts.push(line.from);
    if (line.to >= to || line.number === doc.lines) return starts;
  }
}

// The one change that makes `next` from `text`.
function difference(text, next) {
  let from = 0;
  const least = Math.min(text.length, next.length);
  while (from < least && text[from] === next[from]) from++;
  let end = 0;
  while (end < least - from && text.at(-1 - end) === next.at(-1 - end)) end++;
  return { from, to: text.length - end, insert: next.slice(from, next.length - end) };
}

// `on`: change(), caret(), hover(position or null), press(position), submit(), scroll().
export function createEditor(host, { language, label, keys, readOnly = false, on }) {
  const root = host.attachShadow({ mode: "open" });
  root.adoptedStyleSheets = [sheet];
  const extensions = [
    language, syntaxHighlighting(colors), lineNumbers(),
    foldGutter({ markerDOM: (open) => element("span", { className: open ? "fold" : "fold shut" }) }),
    codeFolding(), foldService.of(foldRange), highlightSpecialChars(), drawSelection(),
    bracketMatching(), highlightSelectionMatches(), search({ top: true }),
    EditorState.tabSize.of(4), indentUnit.of("    "),
    EditorView.contentAttributes.of({ "aria-label": label, "aria-describedby": "keys" }),
    Object.values(CLASSES).map((c) => c.field),
    Prec.highest(keymap.of([{ key: "Mod-Enter", run: () => (on.submit(), true) }])),
    keymap.of([...searchKeymap, ...foldKeymap]),
    readOnly
      ? [EditorState.readOnly.of(true), EditorView.editable.of(false),
        EditorView.contentAttributes.of({ tabindex: "0" }), keymap.of(defaultKeymap)]
      : [history(), indentOnInput(), highlightActiveLine(), highlightActiveLineGutter(),
        keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab])],
    EditorView.updateListener.of((update) => {
      if (update.docChanged) on.change?.();
      if (update.selectionSet || update.focusChanged) on.caret?.();
      if (update.geometryChanged) on.scroll?.();
    }),
    EditorView.domEventHandlers({
      mousemove: (event, view) => on.hover?.(view.posAtCoords(event, false)),
      mouseleave: () => on.hover?.(null),
      click: (_, view) => on.press?.(view.state.selection.main.head),
    }),
  ];
  const stateOf = (doc) => EditorState.create({ doc, extensions });
  const view = new EditorView({ root, parent: root, state: stateOf("") });
  root.append(element("p", { id: "keys", className: "aside", textContent: keys }));
  view.scrollDOM.addEventListener("scroll", () => on.scroll?.(), { passive: true });

  // The texts that are not in the view, with their undo history and place.
  const others = new Map();
  let name = "";
  let freshTimer;

  const editor = {
    view,
    get text() {
      return view.state.doc.toString();
    },
    get name() {
      return name;
    },
    textOf: (file) => (file === name ? editor.text : others.get(file)?.state.doc.toString()),
    // Replaces all texts, without a way back.
    load(files, first) {
      others.clear();
      for (const [file, text] of Object.entries(files)) others.set(file, { state: stateOf(text) });
      name = "";
      editor.show(first);
    },
    show(file) {
      if (file === name) return;
      if (name) others.set(name, { state: view.state, place: view.scrollSnapshot() });
      const { state, place } = others.get(file);
      others.delete(file);
      name = file;
      view.setState(state);
      if (place) view.dispatch({ effects: place });
      else view.scrollDOM.scrollTo(0, 0);
    },
    // A change of the text that Undo takes back.
    edit(file, text) {
      if (editor.textOf(file) === text) return;
      const spec = {
        changes: difference(editor.textOf(file), text), annotations: isolateHistory.of("full"),
      };
      if (file === name) view.dispatch(spec);
      else others.get(file).state = others.get(file).state.update(spec).state;
    },
    // The next version of an output. Its new lines are lit for a moment.
    output(text, flash) {
      const old = editor.text;
      if (old === text) return;
      view.dispatch({ changes: difference(old, text) });
      editor.paint("fresh", []);
      clearTimeout(freshTimer);
      if (!flash) return;
      const before = new Set(old.split("\n"));
      const { doc } = view.state;
      const fresh = [];
      for (let n = 1; n <= doc.lines && fresh.length < 400; n++) {
        const line = doc.line(n);
        if (line.length && !before.has(line.text)) fresh.push(line.from);
      }
      view.dispatch({ effects: CLASSES.fresh.set.of(fresh) });
      freshTimer = setTimeout(() => editor.paint("fresh", []), 650);
    },
    // Gives the lines of the ranges the class `lit`, `wrong` or `doubt`.
    paint(kind, ranges) {
      const { doc } = view.state;
      const starts = ranges.flatMap(({ from, to }) => lineStarts(doc, from, to));
      view.dispatch({ effects: CLASSES[kind].set.of([...new Set(starts)].sort((a, b) => a - b)) });
    },
    diagnose(list) {
      const { length } = view.state.doc;
      const marks = list.filter((d) => d.from <= length)
        .map((d) => ({ ...d, to: Math.min(d.to, length), renderMessage: () => element("span", {}, ...marked(d.message)) }));
      view.dispatch(setDiagnostics(view.state, marks));
      for (const [kind, severity] of [["wrong", "error"], ["doubt", "warning"]]) {
        editor.paint(kind, marks.filter((d) => d.severity === severity)
          .map(({ from }) => ({ from, to: from })));
      }
    },
    // Goes to a place, and takes the focus when there is a keyboard for it.
    go(from, to = from, focus = true) {
      view.dispatch({
        selection: EditorSelection.single(from, Math.min(to, view.state.doc.length)),
        effects: EditorView.scrollIntoView(from, { y: "center" }),
      });
      if (focus) view.focus();
    },
    // The upper and the lower end of a line on the screen.
    line(at) {
      const { top, bottom } = view.lineBlockAt(Math.min(at, view.state.doc.length));
      return [view.documentTop + top, view.documentTop + bottom];
    },
    scrollTo(top, smooth) {
      view.scrollDOM.scrollTo({ top, behavior: smooth && !calm.matches ? "smooth" : "instant" });
    },
    stale: (is) => host.shadowRoot.querySelector(".cm-content").classList.toggle("stale", is),
  };
  return editor;
}
