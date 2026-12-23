import { $, element } from "../dom.js";
import { DIALECTS, STAGES, isName } from "../share.js";

const form = $("options");
const opener = $("open-options");

const select = (list, value) => element("select", {}, ...Object.entries(list)
  .map(([key, text]) => element("option", { value: key, textContent: text, selected: key === value })));
const row = (text, field) => element("label", { className: "row" }, element("span", { textContent: text }), field);

// `options` is what the user chose. `change(changes)` translates again.
export function showOptions({ options, free, entries, theme, changed }, { change, setTheme, reset, help }) {
  const { dialect, target, bounds_checks: checks, loop_limit: limit, entry, stage } = options;
  const on = (field, run) => {
    field.addEventListener("change", run);
    return field;
  };
  const dialects = select(DIALECTS, dialect);
  const targets = select({ webgpu: "Browsers", naga: "naga and wgpu" }, target);
  const limits = element("input", { inputMode: "numeric", placeholder: "none", value: limit ?? "", autocomplete: "off" });
  const bounds = element("input", { type: "checkbox", checked: checks });
  const themes = select({ "": "System", dark: "Dark", light: "Light" }, theme);
  const rows = [row("Dialect", on(dialects, () => change({ dialect: dialects.value })))];
  if (free) {
    const names = element("datalist", { id: "entries" }, ...entries.map((e) => element("option", { value: e.name })));
    const name = element("input", { value: entry ?? "", placeholder: "automatic", autocomplete: "off", spellcheck: false });
    name.setAttribute("list", "entries");
    name.setAttribute("autocapitalize", "off");
    const stages = select(Object.fromEntries(STAGES.map((s) => [s, s[0].toUpperCase() + s.slice(1)])), stage);
    rows.push(row("Entry point", on(name, () => {
      const value = name.value.trim();
      const known = entries.find((e) => e.name === value);
      if (known) stages.value = known.stage;
      if (!value || isName(value)) change({ entry: value || undefined, stage: stages.value });
      else name.value = entry ?? "";
    })), row("Stage", on(stages, () => {
      const { value } = stages;
      name.value = entries.find((e) => e.stage === value)?.name ?? (name.value.trim() || entries[0]?.name || "main");
      change({ entry: name.value, stage: value });
    })), names);
  }
  rows.push(
    row("WGSL for", on(targets, () => change({ target: targets.value }))),
    row("Loop limit", on(limits, () => {
      const n = Math.trunc(Number(limits.value));
      const next = n >= 1 && n < 2 ** 32 ? n : null;
      limits.value = next ?? "";
      change({ loop_limit: next });
    })),
    row("Bounds checks", on(bounds, () => change({ bounds_checks: bounds.checked }))),
    element("p", { textContent: "The loop limit and the bounds checks add code to the WGSL. The picture always runs with a loop limit." }),
    row("Page colors", on(themes, () => setTheme(themes.value))),
  );
  const button = (textContent, run, disabled = false) => {
    const b = element("button", { type: "button", textContent, disabled });
    b.onclick = () => {
      form.hidePopover();
      run();
    };
    return b;
  };
  form.replaceChildren(...rows, element("div", { className: "foot" },
    button("Reset the example", reset, !changed), button("Keyboard", help)));
}

form.addEventListener("submit", (event) => event.preventDefault());
form.addEventListener("beforetoggle", (event) => {
  if (event.newState !== "open") return;
  form.style.right = `${Math.max(8, innerWidth - opener.getBoundingClientRect().right)}px`;
});
