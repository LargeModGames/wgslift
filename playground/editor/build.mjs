// Writes web/vendor/ and web/fonts/ from the packages of package-lock.json.
import { copyFileSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { build } from "esbuild";

const web = join(import.meta.dirname, "../web");
const modules = join(import.meta.dirname, "node_modules");
const { metafile } = await build({
  entryPoints: [join(import.meta.dirname, "entry.js")],
  absWorkingDir: import.meta.dirname,
  outfile: join(web, "vendor/codemirror.js"),
  bundle: true, minify: true, format: "esm", target: "es2022", legalComments: "none",
  metafile: true,
});

const licence = (name) => {
  const folder = join(modules, name);
  const { version, license } = JSON.parse(readFileSync(join(folder, "package.json"), "utf8"));
  const file = readdirSync(folder).find((f) => /^licen[cs]e/i.test(f));
  const text = readFileSync(join(folder, file), "utf8").replaceAll("\r\n", "\n").trim();
  return `${name} ${version}, ${license}\n\n${text}\n`;
};
const names = new Set(Object.keys(metafile.inputs)
  .map((path) => /node_modules\/((?:@[^/]+\/)?[^/]+)\//.exec(path)?.[1]).filter(Boolean));
writeFileSync(join(web, "vendor/LICENSES.txt"),
  [...names].sort().map(licence).join(`\n${"-".repeat(72)}\n\n`));

const FONTS = {
  "@fontsource-variable/martian-mono": { "martian-mono-latin-standard-normal": "martian-mono" },
  "@fontsource/ibm-plex-sans-condensed": {
    "ibm-plex-sans-condensed-latin-400-normal": "plex-condensed-400",
    "ibm-plex-sans-condensed-latin-600-normal": "plex-condensed-600",
  },
};
for (const [name, files] of Object.entries(FONTS)) {
  for (const [from, to] of Object.entries(files)) {
    copyFileSync(join(modules, name, "files", `${from}.woff2`), join(web, "fonts", `${to}.woff2`));
  }
}
writeFileSync(join(web, "fonts/LICENSES.txt"),
  Object.keys(FONTS).map(licence).join(`\n${"-".repeat(72)}\n\n`));
