// Reads reflection.d.ts and gives a test for each of its types: whether a value has this shape.
// It knows only the part of TypeScript that the file uses.
import { readFile } from "node:fs/promises";

const text = await readFile(new URL("./reflection.d.ts", import.meta.url), "utf8");
const tokens = text.replace(/\/\/.*/g, "").match(/"[^"]*"|\w+|[^\s\w]/g);
const take = (token) => tokens[0] === token && tokens.shift();
export const types = {};

function union() {
  take("|");
  const tests = [single()];
  while (take("|")) tests.push(single());
  return (value) => tests.some((test) => test(value));
}

function single() {
  const token = tokens.shift();
  let test;
  if (token === "{") test = object();
  else if (token === "[") test = tuple();
  else if (token === "null") test = (value) => value === null;
  else if (token[0] === '"') test = (value) => value === token.slice(1, -1);
  else if (/^(string|number|boolean)$/.test(token)) test = (value) => typeof value === token;
  else test = (value) => types[token](value);
  if (!take("[")) return test;
  take("]");
  return (value) => Array.isArray(value) && value.every(test);
}

function tuple() {
  const tests = [union()];
  while (take(",")) tests.push(union());
  take("]");
  return (value) => value?.length === tests.length && tests.every((test, i) => test(value[i]));
}

function object() {
  const fields = new Map();
  while (!take("}")) {
    const name = tokens.shift();
    take(":");
    fields.set(name, union());
    take(";");
  }
  return (value) =>
    Object.keys(value ?? {}).length === fields.size &&
    [...fields].every(([name, test]) => name in value && test(value[name]));
}

while (take("export")) {
  const kind = tokens.shift();
  const name = tokens.shift();
  tokens.shift();
  types[name] = kind === "interface" ? object() : union();
  take(";");
}
if (tokens.length) throw new Error(`cannot read reflection.d.ts at ${tokens.slice(0, 5).join(" ")}`);
