// The parts of CodeMirror that the page uses.
export {
  defaultKeymap, history, historyKeymap, indentWithTab, isolateHistory,
} from "@codemirror/commands";
export {
  HighlightStyle, StreamLanguage, bracketMatching, codeFolding, foldGutter, foldKeymap,
  foldService, indentOnInput, indentUnit, syntaxHighlighting,
} from "@codemirror/language";
export { setDiagnostics } from "@codemirror/lint";
export { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
export {
  Annotation, EditorSelection, EditorState, Prec, RangeSet, StateEffect, StateField,
} from "@codemirror/state";
export {
  Decoration, EditorView, GutterMarker, drawSelection, gutterLineClass, highlightActiveLine,
  highlightActiveLineGutter, highlightSpecialChars, keymap, lineNumbers,
} from "@codemirror/view";
export { tags } from "@lezer/highlight";
