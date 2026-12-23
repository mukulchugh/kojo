#!/usr/bin/env node
// Usage: node scripts/check-site.mjs <mode> [base-ref]
// Prints "PASS <mode>" and exits 0, or "FAIL <mode>: <file>: <reason>" lines and exits 1.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { delimiter, dirname, extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const siteDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoDir = resolve(siteDir, "../..");
const PLACEHOLDER = "https://github.com/your-org/kojo";
const BUILT = ["index.html", "styles.css", "copy.js", "kojo.svg", "kojo-header.svg", "license.txt"];
const SOURCES = [...BUILT, "vercel.json", "README.md", ".gitignore", "scripts/build.mjs", "scripts/check-site.mjs"];
const BRAND_COPIES = [
  ["kojo.svg", "assets/kojo.svg"],
  ["kojo-header.svg", "assets/kojo-header.svg"],
  ["license.txt", "LICENSE"],
];
const SECTIONS = ["what", "stations", "workflow", "quickstart", "license"];
const STATIONS = [
  "Desk", "Inquiry", "Spec", "Maker", "Critic", "Sentinel",
  "Witness", "Foreman", "Scribe", "Recorder", "Watch",
];
const WORKFLOW = ["Desk", "Spec", "Maker", "Critic", "Witness", "Owner merges"];
const COMMANDS = [
  "cargo build --release",
  "sudo install -m 0755 target/release/kojo /usr/local/bin/kojo",
  "kojo init",
  "kojo guard reset --repo .",
  "kojo doctor",
  "kojo try",
];
const PALETTE_HEX = ["#ffebc8", "#122b39", "#ef3919", "#ffebc866"];
const PALETTE_RGBA = "rgba(255,235,200,0.4)";

const failures = [];
function expect(ok, file, reason) {
  if (!ok) failures.push(`${file}: ${reason}`);
  return Boolean(ok);
}

const read = (file) => readFileSync(join(siteDir, file), "utf8");
const same = (a, b) => existsSync(a) && existsSync(b) && readFileSync(a).equals(readFileSync(b));

function siteFiles(dir = siteDir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    if (["dist", "node_modules", ".vercel"].includes(entry.name)) return [];
    const path = join(dir, entry.name);
    return entry.isDirectory() ? siteFiles(path) : [relative(siteDir, path)];
  });
}

function git(...args) {
  const run = spawnSync("git", args, { cwd: repoDir, encoding: "utf8" });
  if (run.status !== 0) throw new Error(`git ${args.join(" ")} failed: ${run.stderr.trim()}`);
  return run.stdout.split("\n").filter(Boolean);
}

function buildEnv(repoUrl) {
  const env = { ...process.env };
  delete env.PUBLIC_REPO_URL;
  if (repoUrl !== undefined) env.PUBLIC_REPO_URL = repoUrl;
  return env;
}

function runBuild(outDir, repoUrl) {
  return spawnSync(process.execPath, [join(siteDir, "scripts/build.mjs"), outDir], {
    env: buildEnv(repoUrl),
    encoding: "utf8",
  });
}

function withTempDir(use) {
  const dir = mkdtempSync(join(tmpdir(), "kojo-site-"));
  const done = () => rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  let result;
  try {
    result = use(dir);
  } catch (error) {
    done();
    throw error;
  }
  if (result instanceof Promise) return result.finally(done);
  done();
  return result;
}

function withBuild(use) {
  return withTempDir((dir) => {
    const run = runBuild(dir);
    if (!expect(run.status === 0, "scripts/build.mjs", `build failed: ${run.stderr.trim()}`)) return undefined;
    return use(dir);
  });
}

// ---------------------------------------------------------------- HTML and CSS readers

const VOID = new Set(["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"]);
const TOKEN = /<!--[\s\S]*?-->|<!doctype[^>]*>|<\/([a-z][a-z0-9-]*)\s*>|<([a-z][a-z0-9-]*)((?:\s+[^\s"'<>/=]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>`]+))?)*)\s*\/?>|[^<]+|</gi;
const ATTR = /([^\s"'<>/=]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;

function decode(text) {
  return text
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&quot;", '"')
    .replaceAll("&#39;", "'")
    .replaceAll("&amp;", "&");
}

function parseHtml(source) {
  const root = { tag: "#root", attrs: {}, children: [] };
  const stack = [root];
  const errors = [];
  for (const [token, close, open, rawAttrs] of source.matchAll(TOKEN)) {
    const parent = stack.at(-1);
    if (close) {
      if (parent.tag === close.toLowerCase()) stack.pop();
      else errors.push(`</${close}> closes <${parent.tag}>`);
    } else if (open) {
      const attrs = {};
      for (const m of rawAttrs.matchAll(ATTR)) attrs[m[1].toLowerCase()] = decode(m[2] ?? m[3] ?? m[4] ?? "");
      const node = { tag: open.toLowerCase(), attrs, children: [] };
      parent.children.push(node);
      if (!VOID.has(node.tag)) stack.push(node);
    } else if (token === "<") {
      errors.push("stray <");
    } else if (!token.startsWith("<!")) {
      parent.children.push({ text: decode(token) });
    }
  }
  if (stack.length > 1) errors.push(`unclosed <${stack.at(-1).tag}>`);
  return { root, errors };
}

function elements(node, match = () => true) {
  return (node.children ?? []).flatMap((child) =>
    child.tag ? [...(match(child) ? [child] : []), ...elements(child, match)] : [],
  );
}
const byTag = (node, tag) => elements(node, (el) => el.tag === tag);
const byId = (node, id) => elements(node, (el) => el.attrs.id === id)[0];
const textOf = (node) => (node.text ?? (node.children ?? []).map(textOf).join(""));
const clean = (node) => textOf(node).replace(/\s+/g, " ").trim();

// Returns every declaration with its selector and enclosing at-rules.
function parseCss(source) {
  const css = source.replace(/\/\*[\s\S]*?\*\//g, "");
  const declarations = [];
  const atRules = [];
  const stack = [];
  let buffer = "";
  const flush = () => {
    const text = buffer.trim();
    buffer = "";
    if (!text) return;
    if (text.startsWith("@")) return void atRules.push(text);
    const colon = text.indexOf(":");
    declarations.push({
      selector: stack.filter((p) => !p.startsWith("@")).join(" "),
      context: stack.filter((p) => p.startsWith("@")),
      prop: text.slice(0, colon).trim().toLowerCase(),
      value: text.slice(colon + 1).trim(),
    });
  };
  for (let i = 0; i < css.length; i++) {
    const ch = css[i];
    if (ch === '"' || ch === "'") {
      const end = css.indexOf(ch, i + 1);
      buffer += css.slice(i, end + 1);
      i = end;
    } else if (ch === "{") {
      const prelude = buffer.trim().replace(/\s+/g, " ");
      if (prelude.startsWith("@")) atRules.push(prelude);
      stack.push(prelude);
      buffer = "";
    } else if (ch === "}") {
      flush();
      stack.pop();
    } else if (ch === ";") {
      flush();
    } else {
      buffer += ch;
    }
  }
  return { declarations, atRules, unbalanced: stack.length !== 0 };
}

const selectorList = (decl) => decl.selector.split(",").map((s) => s.trim());
const lookup = (decls, selector, prop) =>
  decls.filter((d) => d.context.length === 0 && d.prop === prop && selectorList(d).includes(selector)).at(-1)?.value;

function page() {
  return parseHtml(read("index.html")).root;
}

// ---------------------------------------------------------------- modes

function layout() {
  for (const file of SOURCES) expect(existsSync(join(siteDir, file)), file, "missing");
  expect(!existsSync(join(repoDir, "vercel.json")), "vercel.json", "must not exist at the repository root");
  expect(git("ls-files", "packages/site/dist").length === 0, "dist", "build output is committed");
  expect(!existsSync(join(siteDir, "package.json")), "package.json", "the site has no npm package");
  const config = JSON.parse(read("vercel.json"));
  expect(config.buildCommand === "node scripts/build.mjs", "vercel.json", "buildCommand must run scripts/build.mjs");
  expect(config.outputDirectory === "dist", "vercel.json", "outputDirectory must be dist");
}

function build() {
  const config = JSON.parse(read("vercel.json"));
  const outDir = join(siteDir, config.outputDirectory);
  const existed = existsSync(outDir);
  // Only PATH: the build must need no environment variables.
  const run = spawnSync(config.buildCommand, {
    cwd: siteDir,
    shell: true,
    env: { PATH: `${dirname(process.execPath)}${delimiter}${process.env.PATH}` },
    encoding: "utf8",
  });
  if (!expect(run.status === 0, "vercel.json", `buildCommand failed: ${run.stderr.trim()}`)) return;
  for (const file of BUILT) {
    expect(same(join(siteDir, file), join(outDir, file)), `${config.outputDirectory}/${file}`, "missing or differs from the source");
  }
  if (!existed) rmSync(outDir, { recursive: true, force: true });
}

function isolation(base) {
  if (!expect(base, "isolation", "give a base ref, for example origin/main")) return;
  const [mergeBase] = git("merge-base", base, "HEAD");
  const changed = new Set([
    ...git("diff", "--name-only", "--no-renames", mergeBase, "HEAD"),
    ...git("status", "--porcelain", "--no-renames", "--untracked-files=all").map((line) => line.slice(3)),
  ]);
  expect(changed.size > 0, "isolation", "no changes found against the base");
  for (const file of changed) expect(file.startsWith("packages/site/"), file, "changed outside packages/site");

  // Joined so this file does not contain the strings it searches for.
  const banned = [["packages", "kojo-edge"].join("/"), ["@kojo", "edge"].join("/"), ["KOJO", ""].join("_")];
  for (const file of siteFiles()) {
    const text = read(file);
    for (const word of banned) expect(!text.includes(word), file, `contains ${word}`);
  }
}

function secrets() {
  const patterns = [
    [/-----BEGIN [A-Z ]*PRIVATE KEY-----/, "private key"],
    [/(^|[^A-Za-z0-9])(AKIA|ASIA)[0-9A-Z]{16}([^A-Za-z0-9]|$)/, "cloud access key"],
    [/(^|[^A-Za-z0-9])(gh[pousr]_|github_pat_|glpat-)[A-Za-z0-9_-]{20,}/, "source host token"],
    [/(^|[^A-Za-z0-9])(sk-|[sr]k_(live|test)_|whsec_|xox[abprs]-)[A-Za-z0-9_-]{10,}/, "service key"],
    [/(^|[^A-Za-z0-9])AIza[0-9A-Za-z_-]{35}/, "cloud API key"],
    [/eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/, "JWT"],
    [/(passw(or)?d|passwd|secret|token|api[_-]?key)["']?\s*[:=]\s*["'][^"'\s]{8,}["']/i, "hard-coded credential"],
  ];
  for (const file of siteFiles()) {
    expect(!/(^|\/)\.env/.test(file), file, "environment files are not allowed");
    const text = read(file);
    for (const [pattern, label] of patterns) expect(!pattern.test(text), file, `looks like a ${label}`);
  }
  const walkKeys = (value, path) => {
    if (!value || typeof value !== "object") return;
    for (const [key, child] of Object.entries(value)) {
      if (!Array.isArray(value)) {
        expect(!/^(env|build)$|secret|token|password|api.?key/i.test(key), "vercel.json", `forbidden key ${path}${key}`);
      }
      walkKeys(child, `${path}${key}.`);
    }
  };
  walkKeys(JSON.parse(read("vercel.json")), "");
}

function content() {
  const root = page();
  const file = "index.html";
  const need = (ok, reason) => expect(ok, file, reason);
  need(byTag(root, "html")[0]?.attrs.lang === "en", 'html must have lang="en"');
  for (const tag of ["h1", "header", "nav", "main", "footer", "title"]) {
    need(byTag(root, tag).length === 1, `needs exactly one <${tag}>`);
  }
  const metas = byTag(root, "meta");
  for (const name of ["description", "viewport"]) {
    need(metas.some((m) => m.attrs.name === name && m.attrs.content), `missing meta ${name}`);
  }
  const firstLink = byTag(byTag(root, "body")[0] ?? root, "a")[0];
  need(firstLink?.attrs.href === "#main" && /skip/i.test(clean(firstLink)), "the first link must skip to #main");
  need(byTag(root, "main")[0]?.attrs.id === "main", "main needs id=main");

  const sections = Object.fromEntries(SECTIONS.map((id) => [id, byId(root, id)]));
  for (const id of SECTIONS) need(sections[id]?.tag === "section", `missing section #${id}`);
  if (failures.length) return;

  need(/pull request/i.test(clean(sections.what)), "#what must say what Kojo does");

  const stations = byTag(sections.stations, "li");
  need(stations.length === STATIONS.length, `#stations needs ${STATIONS.length} stations`);
  for (const name of STATIONS) {
    const item = stations.find((li) => clean(byTag(li, "h3")[0] ?? { text: "" }) === name);
    if (!need(item, `#stations is missing ${name}`)) continue;
    const sentence = byTag(item, "p").map(clean).join(" ");
    need(/^[A-Z].*\.$/.test(sentence) && !/[.!?]\s/.test(sentence), `${name} needs exactly one sentence`);
  }

  const steps = byTag(byTag(sections.workflow, "ol")[0] ?? { children: [] }, "li");
  const names = steps.map((li) => clean(byTag(li, "h3")[0] ?? { text: "" }));
  need(names.join(" > ") === WORKFLOW.join(" > "), `workflow order must be ${WORKFLOW.join(" > ")}, got ${names.join(" > ")}`);
  need(steps[3] && /Sentinel.*flag/i.test(clean(steps[3])), "the Critic step must say Sentinel joins when flagged");
  const workflow = clean(sections.workflow);
  need(/new push voids old verdicts/i.test(workflow), "#workflow must say a new push voids old verdicts");
  need(/Kojo never merges/.test(workflow), "#workflow must say Kojo never merges");

  const readme = readFileSync(join(repoDir, "README.md"), "utf8");
  const shown = byTag(sections.quickstart, "pre").flatMap((pre) => textOf(pre).split("\n"));
  for (const line of shown) need(readme.includes(line.trim()), `command not in the root README: ${line}`);
  for (const command of COMMANDS) need(shown.includes(command), `#quickstart is missing: ${command}`);
  need(byTag(sections.quickstart, "a").some((a) => "data-repo-link" in a.attrs), "#quickstart needs a repo link");

  need(byTag(sections.license, "a").some((a) => a.attrs.href === "license.txt"), "#license must link license.txt");
  need(/MIT license/.test(clean(sections.license)), "#license must name the MIT license");
  need(clean(byTag(root, "main")[0]).includes("Agents build. You merge."), "missing the statement line");
}

function domain() {
  const root = page();
  expect(!byTag(root, "link").some((l) => /canonical/i.test(l.attrs.rel ?? "")), "index.html", "canonical link");
  expect(!byTag(root, "meta").some((m) => m.attrs.property === "og:url"), "index.html", "og:url");
  expect(byTag(root, "base").length === 0, "index.html", "<base> element");
  for (const el of elements(root)) {
    for (const key of ["href", "src", "content", "action", "poster", "srcset"]) {
      const value = el.attrs[key];
      if (value === undefined) continue;
      if (key !== "content") expect(!value.startsWith("/"), "index.html", `root-relative ${key}: ${value}`);
      if (/^[a-z][a-z0-9+.-]*:\/\/|^\/\//i.test(value)) {
        expect(key === "href" && el.tag === "a" && "data-repo-link" in el.attrs, "index.html", `absolute URL: ${value}`);
      }
    }
  }
  const host = [".vercel", "app"].join(".");
  for (const file of siteFiles()) expect(!read(file).includes(host), file, `names a ${host} host`);
}

function links() {
  withBuild((out) => {
    const root = parseHtml(readFileSync(join(out, "index.html"), "utf8")).root;
    const all = elements(root);
    for (const el of all) {
      for (const value of [el.attrs.href, el.attrs.src]) {
        if (value === undefined || /^https:/.test(value)) continue;
        if (value.startsWith("#")) expect(byId(root, value.slice(1)), "index.html", `no element for ${value}`);
        else expect(value && existsSync(join(out, value)), "index.html", `missing file: ${value}`);
      }
    }
    const repoLinks = all.filter((el) => "data-repo-link" in el.attrs);
    expect(repoLinks.length > 0, "index.html", "no data-repo-link");
    for (const el of repoLinks) {
      expect(el.tag === "a" && el.attrs.href === PLACEHOLDER, "index.html", `data-repo-link must be <a href="${PLACEHOLDER}">`);
    }
    for (const el of byTag(root, "a")) {
      if (/github/i.test(el.attrs.href) || /github/i.test(clean(el))) {
        expect("data-repo-link" in el.attrs, "index.html", `GitHub link without data-repo-link: ${el.attrs.href}`);
      }
    }
  });
}

function html() {
  const source = read("index.html");
  const { root, errors } = parseHtml(source);
  const need = (ok, reason) => expect(ok, "index.html", reason);
  for (const error of errors) need(false, error);
  need(/^<!doctype html>/i.test(source), "missing doctype");
  need(byTag(root, "meta").some((m) => m.attrs.charset?.toLowerCase() === "utf-8"), "missing utf-8 charset");
  const ids = elements(root).map((el) => el.attrs.id).filter(Boolean);
  need(new Set(ids).size === ids.length, "duplicate id");
  for (const img of byTag(root, "img")) {
    need(img.attrs.alt?.trim() || img.attrs["aria-label"]?.trim(), `image without alt text: ${img.attrs.src}`);
    need(img.attrs.width && img.attrs.height, `image without width and height: ${img.attrs.src}`);
  }
  let level = 0;
  for (const heading of elements(root, (el) => /^h[1-6]$/.test(el.tag))) {
    const next = Number(heading.tag[1]);
    need(next <= level + 1, `heading level jumps to ${heading.tag}: ${clean(heading)}`);
    level = next;
  }
  for (const el of elements(root)) {
    need(!("style" in el.attrs), `inline style on <${el.tag}>`);
    need(!Object.keys(el.attrs).some((key) => key.startsWith("on")), `inline event handler on <${el.tag}>`);
    if (el.attrs["aria-hidden"] === "true") need(byTag(el, "a").length === 0, "link inside aria-hidden");
  }
  need(!parseCss(read("styles.css")).unbalanced, "styles.css has unbalanced braces");
}

const NAMED_COLORS = `aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue blueviolet brown
burlywood cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray
darkgreen darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen darkslateblue
darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue firebrick floralwhite
forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow grey honeydew hotpink indianred indigo ivory
khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan lightgoldenrodyellow lightgray lightgreen
lightgrey lightpink lightsalmon lightseagreen lightskyblue lightslategray lightslategrey lightsteelblue lightyellow lime
limegreen linen magenta maroon mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen mediumslateblue
mediumspringgreen mediumturquoise mediumvioletred midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive
olivedrab orange orangered orchid palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum
powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue
slateblue slategray slategrey snow springgreen steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke
yellow yellowgreen transparent canvas canvastext linktext visitedtext activetext buttonface buttontext buttonborder field
fieldtext highlight highlighttext graytext mark marktext selecteditem selecteditemtext accentcolor accentcolortext`.split(/\s+/);

function colorProblems(value) {
  const bare = value.replace(/"[^"]*"|'[^']*'/g, "").replace(/--[\w-]+/g, "").toLowerCase();
  const problems = (bare.match(/#[0-9a-f]{3,8}\b/g) ?? []).filter((hex) => !PALETTE_HEX.includes(hex));
  for (const fn of bare.match(/\b(rgba?|hsla?|hwb|lab|lch|oklab|oklch|color|color-mix|device-cmyk|light-dark)\([^)]*\)/g) ?? []) {
    if (fn.replace(/\s/g, "") !== PALETTE_RGBA) problems.push(fn);
  }
  for (const word of bare.match(/(?<![\w-])[a-z]+(?![\w(-])/g) ?? []) {
    if (NAMED_COLORS.includes(word)) problems.push(word);
  }
  return problems;
}

function contrast(a, b) {
  const luminance = (rgb) =>
    rgb
      .map((v) => v / 255)
      .map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
      .reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

function palette() {
  const { declarations } = parseCss(read("styles.css"));
  for (const d of declarations) {
    for (const color of colorProblems(d.value)) expect(false, "styles.css", `off-palette color ${color} in ${d.selector} { ${d.prop} }`);
  }

  const vermilion = new Set(["#ef3919"]);
  const mentionsVermilion = (value) => [...vermilion].some((v) => value.toLowerCase().includes(v));
  let size = 0;
  while (size !== vermilion.size) {
    size = vermilion.size;
    for (const d of declarations) if (d.prop.startsWith("--") && mentionsVermilion(d.value)) vermilion.add(`var(${d.prop})`);
  }
  for (const d of declarations) {
    if (["color", "-webkit-text-fill-color"].includes(d.prop)) {
      expect(!mentionsVermilion(d.value), "styles.css", `vermilion used as text color in ${d.selector}`);
    }
  }

  const root = page();
  for (const el of elements(root)) {
    for (const [key, value] of Object.entries(el.attrs)) {
      const colorAttr = ["style", "color", "bgcolor", "fill", "stroke"].includes(key) || (key === "content" && value.startsWith("#"));
      if (colorAttr) for (const color of colorProblems(value)) expect(false, "index.html", `off-palette color ${color}`);
    }
  }
  for (const hex of read("index.html").replace(/href="#[^"]*"/g, "").match(/#[0-9a-f]{3,8}\b/gi) ?? []) {
    expect(PALETTE_HEX.includes(hex.toLowerCase()), "index.html", `off-palette color ${hex}`);
  }

  const rootVar = (name, dark) =>
    declarations.find(
      (d) => d.selector === ":root" && d.prop === name && (dark ? d.context.includes("@media (prefers-color-scheme: dark)") : d.context.length === 0),
    )?.value;
  expect(rootVar("--bg") === "var(--paper)" && rootVar("--fg") === "var(--ink)", "styles.css", "light mode must be paper with ink text");
  expect(rootVar("--bg", true) === "var(--ink)" && rootVar("--fg", true) === "var(--paper)", "styles.css", "dark mode must be ink with paper text");
  expect(lookup(declarations, "body", "background") === "var(--bg)" && lookup(declarations, "body", "color") === "var(--fg)", "styles.css", "body must use --bg and --fg");
  const rgb = (name) => rootVar(name)?.match(/[0-9a-f]{2}/gi)?.map((h) => parseInt(h, 16)) ?? [0, 0, 0];
  expect(contrast(rgb("--ink"), rgb("--paper")) >= 4.5, "styles.css", "body contrast is under 4.5:1");
}

function typography() {
  const { declarations, atRules } = parseCss(read("styles.css"));
  const need = (ok, reason) => expect(ok, "styles.css", reason);
  const rootVar = (name) => lookup(declarations, ":root", name);
  need(rootVar("--sans") === '"Helvetica Neue", Helvetica, Arial, sans-serif', "--sans must be the Helvetica stack");
  need(/^Menlo,.*\bmonospace$/.test(rootVar("--mono") ?? ""), "--mono must start with Menlo and end with monospace");
  need(lookup(declarations, "body", "font-family") === "var(--sans)", "body must use --sans");
  for (const tag of ["code", "pre"]) need(lookup(declarations, tag, "font-family") === "var(--mono)", `${tag} must use --mono`);
  need(parseFloat(lookup(declarations, "body", "font-size")) >= 16, "body font-size must be at least 16px");
  need(parseFloat(lookup(declarations, "body", "line-height")) >= 24, "body line-height must be at least 24px");
  for (const tag of ["h1", "h2", "h3"]) {
    need(lookup(declarations, tag, "font-weight") === "700", `${tag} weight must be 700`);
    need(lookup(declarations, tag, "letter-spacing")?.startsWith("-"), `${tag} needs negative letter-spacing`);
  }
  need(lookup(declarations, ".tagline", "font-weight") === "500", "tagline weight must be 500");
  need(!atRules.some((rule) => rule.startsWith("@font-face")), "@font-face is not allowed");
  for (const d of declarations) {
    if (d.prop === "font-family") need(/^var\(--(sans|mono)\)$/.test(d.value), `unexpected font-family in ${d.selector}`);
    if (d.prop === "font") need(/var\(--(sans|mono)\)$/.test(d.value), `unexpected font in ${d.selector}`);
    if (d.prop === "text-transform") need(!/uppercase|capitalize/.test(d.value), `${d.selector} is not sentence case`);
    if (d.prop.startsWith("font-variant")) need(!/caps/.test(d.value), `${d.selector} uses small caps`);
    const pixels = d.prop === "font-size" ? d.value.match(/^(\d+)px$/) : d.prop === "font" ? d.value.match(/(\d+)px\//) : null;
    if (pixels) need(Number(pixels[1]) >= 16, `${d.selector} text is under 16px`);
  }
  const upper = byTag(page(), "h1").concat(byTag(page(), "h2"), byTag(page(), "h3")).map(clean);
  for (const text of upper) expect(text !== text.toUpperCase(), "index.html", `heading is all capitals: ${text}`);
}

function layoutRhythm() {
  const { declarations } = parseCss(read("styles.css"));
  const need = (ok, reason) => expect(ok, "styles.css", reason);
  const spacing = /^(margin|padding)(-(top|right|bottom|left|inline|block|inline-start|inline-end|block-start|block-end))?$|^(row-|column-)?gap$|^scroll-margin-top$/;
  for (const d of declarations) {
    if (spacing.test(d.prop)) {
      for (const part of d.value.split(/\s+/)) {
        const px = part.match(/^(-?\d+(\.\d+)?)px$/);
        need(part === "0" || part === "auto" || (px && Number(px[1]) % 8 === 0), `${d.selector} { ${d.prop}: ${d.value} } is off the 8px grid`);
      }
    }
    if (d.prop === "border-radius") {
      need(d.value === "4px" || d.value === "50%" || d.selector === ".tile", `${d.selector} radius must be 4px`);
    }
    if (d.prop === "text-align") need(!/center|right|justify/.test(d.value), `${d.selector} is not left-aligned`);
  }
  need(lookup(declarations, ".band", "background") === "var(--ink)" && lookup(declarations, ".band", "color") === "var(--paper)", "the band must be ink with paper text");
  need(lookup(declarations, ".band", "--line") === "var(--hairline)", "dividers on ink must use the paper hairline");
  need(lookup(declarations, "footer", "border-top") === "2px solid var(--hairline)", "footer needs a 2px hairline");
  need(lookup(declarations, ".print", "border-radius") === "4px", "boxes need a 4px radius");

  const root = page();
  expect(byTag(root, "footer")[0]?.attrs.class === "band", "index.html", "footer must be the ink band");
  expect(elements(root, (el) => el.attrs.class === "tile" && el.attrs.src === "kojo.svg").length === 1, "index.html", "hero needs the square mark tile");
}

function assets() {
  for (const [copy, original] of BRAND_COPIES) {
    expect(same(join(siteDir, copy), join(repoDir, original)), copy, `is not byte-identical to ${original}`);
  }
  const root = page();
  expect(!/<(svg|path)\b/i.test(read("index.html")), "index.html", "inline SVG artwork");
  const icon = byTag(root, "link").find((l) => l.attrs.rel === "icon");
  expect(icon?.attrs.href === "kojo.svg", "index.html", "favicon must be kojo.svg");
  const images = byTag(root, "img").map((img) => img.attrs.src);
  expect(images.includes("kojo.svg") && images.includes("kojo-header.svg"), "index.html", "missing brand artwork");
  withBuild((out) => {
    for (const [copy, original] of BRAND_COPIES) {
      expect(same(join(out, copy), join(repoDir, original)), `dist/${copy}`, `is not byte-identical to ${original}`);
    }
  });
}

function noThirdParty() {
  const root = page();
  for (const el of elements(root, (e) => ["script", "link", "img", "iframe", "video", "audio", "source", "object", "embed", "form"].includes(e.tag))) {
    const url = el.attrs.src ?? el.attrs.href ?? el.attrs.data ?? el.attrs.action ?? "";
    expect(!["iframe", "object", "embed", "form"].includes(el.tag), "index.html", `<${el.tag}> is not allowed`);
    expect(!/^([a-z][a-z0-9+.-]*:|\/\/)/i.test(url), "index.html", `remote resource: ${url}`);
    if (el.tag === "script") expect(el.attrs.src && !clean(el), "index.html", "inline script");
  }
  const css = read("styles.css");
  for (const banned of ["@import", "@font-face", "url("]) expect(!css.includes(banned), "styles.css", `contains ${banned}`);
  const script = read("copy.js");
  for (const banned of [/\bfetch\s*\(/, /XMLHttpRequest/, /WebSocket/, /sendBeacon/, /document\.cookie/, /localStorage|sessionStorage|indexedDB/, /\bimport\b/, /https?:\/\//]) {
    expect(!banned.test(script), "copy.js", `matches ${banned}`);
  }
  for (const file of ["package.json", "package-lock.json", "node_modules"]) {
    expect(!existsSync(join(siteDir, file)), file, "npm dependencies are not allowed");
  }
  for (const file of siteFiles().filter((f) => f.endsWith(".mjs"))) {
    for (const [, specifier] of read(file).matchAll(/^import\s[^"']*["']([^"']+)["']/gm)) {
      expect(specifier.startsWith("node:"), file, `imports ${specifier}`);
    }
  }
}

function readmeMode() {
  const text = read("README.md");
  const need = (pattern, what) => expect(pattern.test(text), "README.md", `must explain ${what}`);
  need(/separate Vercel project/i, "the separate Vercel project");
  need(/Root Directory\*{0,2} to `packages\/site`/, "Root Directory packages/site");
  need(/needs no environment variables/i, "that no environment variables are required");
  need(/optional build-time variable `PUBLIC_REPO_URL`/, "PUBLIC_REPO_URL");
  need(/must start with `https:\/\/`/, "the https:// rule");
  need(/attaches the domain later/i, "that the domain is attached later");
  need(/separate from the edge service/i, "the separation from the edge service");
}

function repoUrlSet() {
  const url = "https://example.com/team/kojo?tab=readme&ref=site";
  const source = read("index.html");
  withTempDir((out) => {
    const run = runBuild(out, url);
    if (!expect(run.status === 0, "scripts/build.mjs", `failed for a valid URL: ${run.stderr.trim()}`)) return;
    const before = byTag(page(), "a").filter((a) => "data-repo-link" in a.attrs);
    const built = readFileSync(join(out, "index.html"), "utf8");
    const after = byTag(parseHtml(built).root, "a").filter((a) => "data-repo-link" in a.attrs);
    expect(after.length === before.length && after.length > 0, "dist/index.html", "repo link count changed");
    for (const a of after) expect(a.attrs.href === url, "dist/index.html", `not rewritten: ${a.attrs.href}`);
    expect(!built.includes(PLACEHOLDER), "dist/index.html", "placeholder URL left in the output");
  });
  expect(read("index.html") === source, "index.html", "the build changed a source file");
}

function repoUrlInvalid() {
  const invalid = [
    "http://example.com/kojo",
    "HTTPS://example.com/kojo",
    "javascript:alert(1)",
    "https://",
    "https:///kojo",
    "https://exa mple.com/kojo",
    "https://example.com/kojo ",
    'https://example.com/"kojo',
    "https://example.com/'kojo",
    "https://example.com/<kojo>",
    "https://someone:pw@example.com/kojo",
    "https://someone@example.com/kojo",
  ];
  for (const url of invalid) {
    withTempDir((out) => {
      const run = runBuild(out, url);
      const label = JSON.stringify(url);
      expect(run.status === 1, "scripts/build.mjs", `${label} exited ${run.status}, expected 1`);
      expect(run.stderr.includes("PUBLIC_REPO_URL"), "scripts/build.mjs", `${label}: message must name PUBLIC_REPO_URL`);
      expect(readdirSync(out).length === 0, "scripts/build.mjs", `${label}: wrote output`);
    });
  }
}

// ---------------------------------------------------------------- browser

function findChrome() {
  if (process.env.CHROME_BIN) return process.env.CHROME_BIN;
  const names = ["google-chrome-stable", "chromium", "chromium-browser", "google-chrome"];
  const onPath = names.flatMap((name) => (process.env.PATH ?? "").split(delimiter).map((dir) => join(dir, name)));
  return [...onPath, "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"].find((p) => existsSync(p));
}

function serve(dir) {
  const types = { ".html": "text/html; charset=utf-8", ".css": "text/css", ".js": "text/javascript", ".svg": "image/svg+xml", ".txt": "text/plain; charset=utf-8" };
  const headers = Object.fromEntries(
    JSON.parse(read("vercel.json")).headers.flatMap((rule) => rule.headers.map((h) => [h.key, h.value])),
  );
  const server = createServer((request, response) => {
    const name = new URL(request.url, "http://localhost").pathname.slice(1) || "index.html";
    if (!BUILT.includes(name)) return void response.writeHead(404).end();
    response.writeHead(200, { ...headers, "Content-Type": types[extname(name)] });
    response.end(readFileSync(join(dir, name)));
  });
  return new Promise((done) => server.listen(0, "127.0.0.1", () => done(server)));
}

function startChrome(binary, profile) {
  const chrome = spawn(binary, [
    "--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--no-first-run", "--no-default-browser-check", "--disable-gpu", "--no-sandbox", "--hide-scrollbars", "about:blank",
  ], { stdio: ["ignore", "ignore", "pipe"] });
  const endpoint = new Promise((done, reject) => {
    let log = "";
    const timer = setTimeout(() => reject(new Error(`Chrome did not start: ${log.slice(-400)}`)), 30000);
    chrome.on("error", reject);
    chrome.stderr.on("data", (chunk) => {
      log += chunk;
      const match = log.match(/DevTools listening on (ws:\/\/\S+)/);
      if (match) {
        clearTimeout(timer);
        done(match[1]);
      }
    });
  });
  return { chrome, endpoint };
}

async function connect(url) {
  const socket = new WebSocket(url);
  await new Promise((done, reject) => {
    socket.onopen = done;
    socket.onerror = () => reject(new Error("could not connect to Chrome"));
  });
  let id = 0;
  const pending = new Map();
  const listeners = new Set();
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    if (!message.id) return listeners.forEach((listen) => listen(message));
    const { done, reject } = pending.get(message.id);
    pending.delete(message.id);
    if (message.error) reject(new Error(message.error.message));
    else done(message.result);
  };
  return {
    listeners,
    close: () => socket.close(),
    send: (method, params = {}, sessionId) =>
      new Promise((done, reject) => {
        pending.set(++id, { done, reject });
        socket.send(JSON.stringify({ id, method, params, sessionId }));
      }),
  };
}

const PROBE = `JSON.stringify({
  scrollWidth: document.documentElement.scrollWidth,
  width: window.innerWidth,
  color: getComputedStyle(document.body).color,
  background: getComputedStyle(document.body).backgroundColor,
  font: getComputedStyle(document.body).fontFamily,
  headingWeight: getComputedStyle(document.querySelector("h1")).fontWeight,
  broken: [...document.images].filter((i) => !i.complete || !i.naturalWidth).map((i) => i.src),
  sections: document.querySelectorAll("section[id]").length,
  copyButtons: document.querySelectorAll("button.copy").length,
  crate: getComputedStyle(document.querySelector(".crate")).position,
  heroAnimation: getComputedStyle(document.querySelector(".print")).animationName,
})`;

async function openPage(cdp, url, { width, height, scheme, motion = "no-preference", script = true }) {
  const { targetId } = await cdp.send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await cdp.send("Target.attachToTarget", { targetId, flatten: true });
  const send = (method, params) => cdp.send(method, params, sessionId);
  const problems = [];
  let loaded;
  const load = new Promise((done) => (loaded = done));
  const listen = ({ method, params, sessionId: from }) => {
    if (from !== sessionId) return;
    if (method === "Page.loadEventFired") loaded();
    if (method === "Runtime.exceptionThrown") problems.push(`exception: ${params.exceptionDetails.text}`);
    if (method === "Runtime.consoleAPICalled" && params.type === "error") problems.push("console.error called");
    if (method === "Log.entryAdded" && params.entry.level === "error") problems.push(`console: ${params.entry.text}`);
    if (method === "Network.loadingFailed") problems.push(`request failed: ${params.errorText}`);
    if (method === "Network.responseReceived" && params.response.status >= 400) {
      problems.push(`${params.response.status} for ${params.response.url}`);
    }
  };
  cdp.listeners.add(listen);
  for (const domain of ["Page", "Runtime", "Log", "Network"]) await send(`${domain}.enable`);
  await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: width < 600 });
  await send("Emulation.setEmulatedMedia", {
    features: [{ name: "prefers-color-scheme", value: scheme }, { name: "prefers-reduced-motion", value: motion }],
  });
  await send("Emulation.setScriptExecutionDisabled", { value: !script });
  await send("Page.navigate", { url });
  await load;
  await new Promise((done) => setTimeout(done, 1200));
  const evaluate = async (expression) => {
    const { result } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true });
    return result.value;
  };
  const close = async () => {
    cdp.listeners.delete(listen);
    await cdp.send("Target.closeTarget", { targetId });
  };
  return { send, evaluate, problems, close };
}

async function browser() {
  const binary = findChrome();
  if (!expect(binary, "browser", "no Chrome or Chromium found (set CHROME_BIN)")) return;
  await withBuild((out) =>
    withTempDir(async (profile) => {
      const server = await serve(out);
      const url = `http://127.0.0.1:${server.address().port}/`;
      const { chrome, endpoint } = startChrome(binary, profile);
      const exited = new Promise((done) => chrome.once("exit", done));
      try {
        const cdp = await connect(await endpoint);
        const INK = "rgb(18, 43, 57)";
        const PAPER = "rgb(255, 235, 200)";
        for (const [width, height] of [[1280, 800], [375, 812]]) {
          for (const scheme of ["light", "dark"]) {
            const name = `${width}x${height} ${scheme}`;
            const tab = await openPage(cdp, url, { width, height, scheme });
            const state = JSON.parse(await tab.evaluate(PROBE));
            expect(state.width === width, name, `viewport is ${state.width}px wide`);
            expect(state.scrollWidth <= width, name, `horizontal scroll: ${state.scrollWidth}px`);
            const [fg, bg] = scheme === "light" ? [INK, PAPER] : [PAPER, INK];
            expect(state.color === fg && state.background === bg, name, `colors are ${state.color} on ${state.background}`);
            const channels = (rgb) => rgb.match(/\d+/g).slice(0, 3).map(Number);
            expect(contrast(channels(state.color), channels(state.background)) >= 4.5, name, "body contrast under 4.5:1");
            expect(state.font.startsWith('"Helvetica Neue"') && state.headingWeight === "700", name, "unexpected fonts");
            expect(state.broken.length === 0, name, `broken images: ${state.broken}`);
            expect(state.copyButtons === 3, name, `expected 3 copy buttons, found ${state.copyButtons}`);
            const { data } = await tab.send("Page.captureScreenshot", { format: "png" });
            const shot = join("/tmp", `kojo-site-${width}x${height}-${scheme}.png`);
            writeFileSync(shot, Buffer.from(data, "base64"));
            console.log(`screenshot ${shot}`);
            if (scheme === "light") {
              const status = await tab.evaluate(`(async () => {
                document.querySelector("button.copy").click();
                await new Promise((done) => setTimeout(done, 300));
                return document.querySelector("[role=status]").textContent;
              })()`);
              expect(/copied|selected/i.test(status), name, `copy button gave no feedback: "${status}"`);
            }
            for (const problem of tab.problems) expect(false, name, problem);
            await tab.close();
          }
        }
        for (const width of [1280, 375]) {
          const name = `${width}px without JavaScript`;
          const tab = await openPage(cdp, url, { width, height: 800, scheme: "light", script: false });
          const state = JSON.parse(await tab.evaluate(PROBE));
          expect(state.sections === SECTIONS.length && state.copyButtons === 0, name, "page is not complete without scripts");
          expect(state.scrollWidth <= width, name, `horizontal scroll: ${state.scrollWidth}px`);
          await tab.close();
        }
        const tab = await openPage(cdp, url, { width: 1280, height: 800, scheme: "light", motion: "reduce" });
        const state = JSON.parse(await tab.evaluate(PROBE));
        expect(state.crate === "relative" && state.heroAnimation === "none", "reduced motion", `crate ${state.crate}, hero animation ${state.heroAnimation}`);
        await tab.close();
        cdp.close();
      } finally {
        chrome.kill();
        await exited;
        server.close();
      }
    }),
  );
}

const MODES = {
  layout,
  build,
  isolation,
  secrets,
  content,
  domain,
  links,
  html,
  palette,
  browser,
  assets,
  "no-third-party": noThirdParty,
  readme: readmeMode,
  typography,
  "layout-rhythm": layoutRhythm,
  "repo-url-set": repoUrlSet,
  "repo-url-invalid": repoUrlInvalid,
};

const [mode, argument] = process.argv.slice(2);
if (!Object.hasOwn(MODES, mode ?? "")) {
  console.log(`FAIL usage: scripts/check-site.mjs: mode must be one of ${Object.keys(MODES).join(", ")}`);
  process.exit(1);
}
try {
  await MODES[mode](argument);
} catch (error) {
  expect(false, "scripts/check-site.mjs", error.message);
}
if (failures.length) {
  for (const failure of failures) console.log(`FAIL ${mode}: ${failure}`);
  process.exit(1);
}
console.log(`PASS ${mode}`);
