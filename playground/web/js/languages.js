import { StreamLanguage } from "../vendor/codemirror.js";

const words = (text) => new RegExp(`^(?:${text.trim().split(/\s+/).join("|")})$`);

const HLSL = {
  keyword: words(`if else for while do switch case default break continue return discard struct
    class enum namespace typedef using template typename static const uniform extern groupshared
    globallycoherent inline inout in out cbuffer tbuffer row_major column_major nointerpolation
    noperspective linear centroid sample precise true false this operator export technique pass
    compile sampler_state unroll loop branch flatten fastopt allow_uav_condition earlydepthstencil`),
  type: /^(?:void|dword|vector|matrix|string|(?:bool|half|float|double|u?int|min\d\dfloat|min\d\du?int|u?int\d\d_t|float\d\d_t)(?:[1-4](?:x[1-4])?)?|(?:RW|Append|Consume|RasterizerOrdered|Feedback)?(?:Texture|Structured|ByteAddress)\w+|(?:RW)?Buffer|ConstantBuffer|Sampler\w*|sampler\w*|texture\w*)$/,
  contract: /^(?:register|packoffset|numthreads|shader|SV_\w+)$/i,
  // After a colon.
  semantic: /^(?:(?:TEXCOORD|COLOR|POSITION|NORMAL|TANGENT|BINORMAL|DEPTH|PSIZE|FOG)\d*|VPOS|VFACE)$/i,
};
const WGSL = {
  keyword: words(`if else for while loop switch case default break continue continuing return discard
    struct fn let var const const_assert override alias enable requires diagnostic true false`),
  type: /^(?:bool|[iuf]32|f16|vec[234][iufh]?|mat\dx\d[fh]?|array|atomic|ptr|function|private|workgroup|uniform|storage|read|write|read_write|sampler\w*|texture_\w+)$/,
  contract: /^@/,
  semantic: /^$/,
};

const tokenizer = ({ keyword, type, contract, semantic }) => ({
  startState: () => ({ comment: false, colon: false, depth: 0 }),
  token(stream, state) {
    if (state.comment || stream.match("/*")) {
      state.comment = !stream.match(/^.*?\*\//);
      if (state.comment) stream.skipToEnd();
      return "comment";
    }
    if (stream.eatSpace()) return null;
    if (stream.match("//")) {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.match(/^#\s*\w*/)) return "keyword";
    if (stream.match(/^"(?:[^"\\]|\\.)*"?/)) return "number";
    if (stream.match(/^(?:0x[\da-f]+|(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)\w*/i)) return "number";
    const word = stream.match(/^@?[a-z_]\w*/i)?.[0];
    if (word) {
      const { colon } = state;
      state.colon = false;
      if (contract.test(word) || (colon && semantic.test(word))) return "meta";
      return keyword.test(word) ? "keyword" : type.test(word) ? "typeName" : null;
    }
    const sign = stream.next();
    state.colon = sign === ":";
    state.depth = Math.max(0, state.depth + (sign === "{") - (sign === "}"));
    return null;
  },
  indent: ({ comment, depth }, after, { unit }) =>
    (comment ? null : Math.max(0, depth - /^\s*}/.test(after)) * unit),
  languageData: {
    commentTokens: { line: "//", block: { open: "/*", close: "*/" } },
    indentOnInput: /^\s*[{}]$/,
  },
});

export const hlsl = StreamLanguage.define(tokenizer(HLSL));
export const wgsl = StreamLanguage.define(tokenizer(WGSL));

// ---- Blocks: the functions, structs, buffers and globals of a text ----

const TOKEN = /\/\/[^\n]*|\/\*[^]*?(?:\*\/|$)|"(?:[^"\\\n]|\\.)*"|^[ \t]*#(?:\\[^]|[^\n\\])*|@?[A-Za-z_]\w*|[^\s\w]/gm;

const isWord = (token) => /^[A-Za-z_]/.test(token.text);

// Without the groups in square brackets, and without attributes such as `@group(0)`.
function withoutAttributes(tokens) {
  let at = 0;
  let depth = 0;
  for (; at < tokens.length; at++) {
    const { text } = tokens[at];
    if (text === "[" || text === "(") depth++;
    else if (text === "]" || text === ")") depth--;
    else if (!depth && !text.startsWith("@")) break;
  }
  return tokens.slice(at);
}

// The names that a declaration such as `static float a = 1, b[2]` gives.
function declared(tokens) {
  const names = [];
  let depth = 0;
  let last = null;
  let open = true;
  for (const token of [...tokens, { text: "," }]) {
    const { text } = token;
    if (open && !depth && isWord(token)) last = token;
    else if (/^[<([{]$/.test(text) && (open || text !== "<")) depth++;
    else if (/^[>)\]}]$/.test(text) && (open || text !== ">")) depth--;
    else if (!depth && /^[:=]$/.test(text)) open = false;
    if (!depth && text === "," && last) {
      names.push(last);
      last = null;
      open = true;
    }
  }
  return names;
}

function classify(head, block) {
  const tokens = withoutAttributes(head);
  const start = tokens[0]?.text;
  if (/^(struct|class|cbuffer|tbuffer)$/.test(start) && tokens[1]) {
    return { name: tokens[1].text, at: tokens[1].from, kind: start.length > 6 ? "buffer" : "struct", ...block };
  }
  const call = tokens.findIndex((t) => t.text === "(");
  if (call < 1 || /^(technique|pass|enum|namespace)/.test(start)) return null;
  let depth = 0;
  let commas = 0;
  const inside = tokens.slice(call + 1, tokens.findLastIndex((t) => t.text === ")"));
  for (const { text } of inside) {
    depth += /^[<([]$/.test(text) - /^[>)\]]$/.test(text);
    commas += text === "," && !depth;
  }
  return {
    name: tokens[call - 1].text, at: tokens[call - 1].from, kind: "function",
    entry: head.some((t) => /^@(vertex|fragment|compute)$/.test(t.text)),
    template: start === "template",
    arity: inside.length ? commas + 1 - (inside.at(-1).text === ",") : 0, ...block,
  };
}

// `from` and `to` are the range of a block, and `at` is the place of its name.
export function blocks(text) {
  const found = [];
  let head = [];
  let depth = 0; // of all brackets
  let opened = null;
  for (const match of text.matchAll(TOKEN)) {
    const token = { text: match[0], from: match.index };
    if (/^(\/[/*]|"|\s*#)/.test(token.text)) continue;
    const { text: t } = token;
    if (opened) {
      depth += (t === "{") - (t === "}");
      if (depth) continue;
      const block = classify(opened, { from: opened[0].from, to: token.from + 1 });
      if (block) found.push(block);
      if (block?.kind === "struct") found.push(...insides(text, block, opened.at(-1).from));
      opened = null;
      head = [];
    } else if (!depth && t === "{" && !head.some((h) => h.text === "=")) {
      if (head[0]?.text === "namespace") head = [];
      else {
        opened = head.length ? head : [token];
        depth = 1;
      }
    } else if (!depth && (t === ";" || t === "}")) {
      if (t === ";" && head.length > 1) {
        const block = { from: head[0].from, to: token.from + 1, kind: "global" };
        const tokens = withoutAttributes(head);
        const call = tokens.findIndex((h) => /^[(:=]$/.test(h.text));
        // Not a prototype, a typedef or `enable f16`.
        if (tokens[call]?.text !== "(" && !/^(typedef|using|enable|requires|struct)$/.test(tokens[0]?.text)) {
          for (const name of declared(tokens)) found.push({ ...block, name: name.text, at: name.from });
        }
      }
      head = [];
    } else {
      depth += /^[([{]$/.test(t) - /^[)\]}]$/.test(t);
      head.push(token);
    }
  }
  return found;
}

// The methods of a struct in HLSL, and the uniforms in the struct that wgslift makes of them.
function insides(text, { name, to }, start) {
  const from = text.indexOf("{", start) + 1;
  const body = text.slice(from, to - 1);
  if (name === "Uniforms") {
    return [...body.matchAll(/^\s*(\w+):.*$/gm)].map((m) => {
      const at = from + m.index + m[0].indexOf(m[1]);
      return { name: `Uniforms.${m[1]}`, kind: "global", from: at, at, to: from + m.index + m[0].length };
    });
  }
  return blocks(body).filter((b) => b.kind === "function").map((b) => ({
    ...b, name: `${name}_${b.name}`, from: b.from + from, to: b.to + from, at: b.at + from,
  }));
}

// Pairs of a block in the HLSL and its blocks in the WGSL.
export function link(left, right) {
  const named = Map.groupBy(right, (b) => b.name);
  const get = (...names) => names.flatMap((name) => named.get(name) ?? []);
  const functions = Map.groupBy(left.filter((b) => b.kind === "function"), (b) => b.name);
  const partners = (b) => {
    if (b.kind === "buffer") return get(`${b.name}_buffer`, b.name);
    if (b.kind === "struct") return get(b.name);
    if (b.kind === "global") {
      return get(b.name, `${b.name}_texture`, `${b.name}_sampler`, `Uniforms.${b.name}`);
    }
    const entry = get(b.name).filter((r) => r.entry);
    if (entry.length) return [...get(`${b.name}_1`), ...entry];
    if (functions.get(b.name).length === 1) {
      return b.template ? right.filter((r) => r.name.startsWith(`${b.name}_`)) : get(b.name);
    }
    const same = right.filter((r) => r.arity === b.arity && r.name.replace(/_\d+$/, "") === b.name);
    return same.length === 1 ? same : [];
  };
  return left.map((b) => ({ left: b, right: partners(b) })).filter((pair) => pair.right.length);
}

// The range that a click next to a line folds: its body in braces.
export function foldRange(state, from, to) {
  const line = state.doc.lineAt(from);
  const next = line.number < state.doc.lines ? state.doc.line(line.number + 1).text : "";
  const own = /\{[^{}]*$/.exec(line.text);
  const start = own ? from + own.index
    : /^\s*\{\s*$/.test(next) && /[\w)\]]\s*$/.test(line.text) ? to + 1 + next.indexOf("{") : -1;
  if (start < 0 || /^\s*(\/\/|\*)/.test(line.text)) return null;
  // A brace alone in its line folds with the line before it.
  if (own && !line.text.slice(0, own.index).trim() && line.number > 1
    && /[\w)\]]\s*$/.test(state.doc.line(line.number - 1).text)) return null;
  const text = state.sliceDoc(start, start + 200_000);
  let depth = 0;
  for (const { 0: token, index } of text.matchAll(TOKEN)) {
    depth += (token === "{") - (token === "}");
    if (!depth) {
      const end = start + index;
      return end > to ? { from: own ? start + 1 : to, to: end } : null;
    }
  }
  return null;
}
