// Usage: node scripts/check-site.mjs <mode> [base-ref]
// Prints "PASS <mode>" and exits 0, or one "FAIL <mode>: <file>: <reason>" line per problem and exits 1.
import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const siteDir = resolve(import.meta.dirname, "..");
const repoDir = resolve(siteDir, "../..");
const PLACEHOLDER = "https://github.com/your-org/kojo";
const EXAMPLE = "https://example.com/acme/kojo";
const PALETTE = { "--paper": "#ffebc8", "--ink": "#122b39", "--vermilion": "#ef3919", "--hairline": "rgba(255,235,200,0.4)" };
const STATIONS = ["Desk", "Inquiry", "Spec", "Maker", "Critic", "Sentinel", "Witness", "Foreman", "Scribe", "Recorder", "Watch"];
const WORKFLOW = ["Desk", "Spec", "Maker", "Critic", "Witness", "Owner merges"];
const COMMANDS = ["cargo build --release", "sudo install -m 0755 target/release/kojo /usr/local/bin/kojo", "kojo init", "kojo guard reset --repo .", "kojo doctor", "kojo try"];

const failures = [];
const expect = (ok, file, reason) => {
  if (!ok) failures.push(`${file}: ${reason}`);
};
const read = (file, dir = siteDir) => readFileSync(join(dir, file), "utf8");
const has = (file, dir = siteDir) => existsSync(join(dir, file));
const same = (copy, original) => has(copy) && readFileSync(join(siteDir, copy)).equals(readFileSync(join(repoDir, original)));
const siteFiles = () =>
  readdirSync(siteDir, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => join(entry.parentPath, entry.name).slice(siteDir.length + 1))
    .filter((file) => !/^(dist|\.vercel)\//.test(file));

function git(...args) {
  const run = spawnSync("git", args, { cwd: repoDir, encoding: "utf8" });
  if (run.status !== 0) throw new Error(`git ${args[0]} failed: ${run.stderr.trim()}`);
  return run.stdout.split("\n").filter(Boolean);
}

// The child gets only PATH, so every build here also proves that no other variable is needed.
function runBuild({ args = [], env = {}, site = siteDir } = {}) {
  return spawnSync(process.execPath, [join(site, "scripts/build.mjs"), ...args], { env: { PATH: process.env.PATH, ...env }, encoding: "utf8" });
}

function withTemp(use) {
  const dir = mkdtempSync(join(tmpdir(), "kojo-site-"));
  try {
    use(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function withBuild(env, use) {
  withTemp((out) => {
    const run = runBuild({ args: [out], env });
    if (run.status !== 0) throw new Error(`build failed: ${run.stderr}`);
    use(read("index.html", out), out);
  });
}

// HTML and CSS readers. The html mode rejects the syntax they do not handle.
function tags(html, name = "[a-z][a-z0-9]*") {
  return [...html.matchAll(new RegExp(`<(${name})(\\s[^>]*)?>`, "gi"))].map(([, tag, raw = ""]) => ({
    tag: tag.toLowerCase(),
    ...Object.fromEntries([...raw.matchAll(/([^\s="]+)(?:="([^"]*)")?/g)].map(([, key, value = ""]) => [key.toLowerCase(), value.replaceAll("&amp;", "&")])),
  }));
}
const inner = (html, name) => [...html.matchAll(new RegExp(`<${name}(?:\\s[^>]*)?>([\\s\\S]*?)</${name}>`, "g"))].map((m) => m[1]);
const text = (html = "") => html.replace(/<[^>]*>/g, "").replaceAll("&nbsp;", " ").replace(/\s+/g, " ").trim();
const section = (html, id) => html.match(new RegExp(`<section id="${id}"[\\s\\S]*?</section>`))?.[0] ?? "";
const repoLinks = (html) => tags(html).filter((el) => "data-repo-link" in el);

function cssRules() {
  const css = read("styles.css").replace(/\/\*[\s\S]*?\*\//g, "");
  const stack = [];
  const rules = [];
  for (const [, chunk, end] of css.matchAll(/([^{};]*)([{};])/g)) {
    if (end === "{") stack.push(chunk.trim().replace(/\s+/g, " "));
    const [, prop, value] = (end !== "{" && chunk.match(/^\s*([\w-]+)\s*:\s*([\s\S]+?)\s*$/)) || [];
    if (prop) rules.push({ selector: stack.at(-1), dark: stack.some((s) => s.includes("dark")), prop, value });
    if (end === "}") stack.pop();
  }
  return rules;
}
const cssValue = (selector, prop, dark = false) => cssRules().find((r) => r.selector === selector && r.prop === prop && r.dark === dark)?.value;

function contrast(...hexes) {
  const [low, high] = hexes
    .map((hex) => hex.match(/[0-9a-f]{2}/gi).map((pair) => parseInt(pair, 16) / 255))
    .map((rgb) => rgb.map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)))
    .map(([r, g, b]) => 0.2126 * r + 0.7152 * g + 0.0722 * b)
    .sort((a, b) => a - b);
  return (high + 0.05) / (low + 0.05);
}

const MODES = {
  layout() {
    for (const file of ["index.html", "styles.css", "vercel.json", "README.md", "scripts/build.mjs", "scripts/check-site.mjs"]) expect(has(file), file, "missing");
    for (const file of ["copy.js", "package.json"]) expect(!has(file), file, "must not exist in this slice");
    expect(!has("vercel.json", repoDir), "vercel.json", "must not exist at the repository root");
    const config = JSON.parse(read("vercel.json"), (key, value) => {
      expect(!/^(env|build)$|secret|token|password|api.?key/i.test(key), "vercel.json", `forbidden key ${key}`);
      return value;
    });
    expect(config.buildCommand === "node scripts/build.mjs" && config.outputDirectory === "dist", "vercel.json", "must run scripts/build.mjs into dist");
  },
  build() {
    withBuild({}, (html) => {
      const links = repoLinks(html);
      expect(links.length > 0 && links.every((a) => a.href === PLACEHOLDER), "dist/index.html", `every data-repo-link must point to ${PLACEHOLDER}`);
      expect(html === read("index.html"), "dist/index.html", "differs from the source without PUBLIC_REPO_URL");
    });
  },
  isolation(base = "origin/main") {
    const [mergeBase] = git("merge-base", base, "HEAD");
    const changed = [...git("diff", "--name-only", "--no-renames", mergeBase), ...git("ls-files", "--others", "--exclude-standard")];
    for (const file of changed) expect(file.startsWith("packages/site/"), file, "changed outside packages/site");
    // Joined so that this file does not contain the strings it looks for.
    const banned = [["", "kojo-edge"], ["@kojo", "edge"]].map((parts) => parts.join("/")).concat(["KOJO", ""].join("_"), ["", "vercel", "app"].join("."));
    for (const file of siteFiles()) for (const word of banned) expect(!read(file).includes(word), file, `contains ${word}`);
  },
  secrets() {
    for (const file of [...siteFiles(), ...git("ls-files", "packages/site")]) expect(!/(^|\/)(\.env[^/]*$|\.vercel\/|dist\/)/.test(file), file, "must not be committed");
    const patterns = {
      "private key": /-----BEGIN [A-Z ]*PRIVATE KEY-----/,
      "access token": /\b(AKIA[0-9A-Z]{16}|gh[pousr]_\w{20,}|github_pat_\w{20,}|(sk|rk|whsec|xox[abprs])[-_][\w-]{16,}|eyJ[\w-]{8,}\.eyJ[\w-]{8,})/,
      "hard-coded credential": /(password|secret|token|api[_-]?key)["']?\s*[:=]\s*["'][^"'\s]{8,}["']/i,
      "committed repository URL": /PUBLIC_REPO_URL["'`]?\s*[:=]\s*["'`]?https?:|github\.com\/(?!your-org\/kojo\b)\w/,
    };
    for (const file of siteFiles()) for (const [label, pattern] of Object.entries(patterns)) expect(!pattern.test(read(file)), file, `looks like a ${label}`);
  },
  content() {
    const html = read("index.html");
    const need = (ok, reason) => expect(ok, "index.html", reason);
    for (const id of ["what", "stations", "workflow", "quickstart", "license"]) need(section(html, id), `missing section #${id}`);
    need(/reviewed pull request/.test(text(html)) && /AI agents/.test(text(section(html, "what"))), "must say what Kojo is");
    const headings = (id) => inner(section(html, id), "h3").map(text).join(", ");
    need(headings("stations") === STATIONS.join(", "), `#stations must list ${STATIONS.join(", ")}`);
    for (const item of inner(section(html, "stations"), "li")) need(/^[A-Z][^.!?]+\.$/.test(text(inner(item, "p").join(" "))), `needs one plain sentence: ${text(item)}`);
    need(headings("workflow") === WORKFLOW.join(", "), `#workflow must run ${WORKFLOW.join(", ")}`);
    for (const phrase of [/Sentinel joins when the change is flagged/, /new push voids old verdicts/, /Kojo never merges/]) need(phrase.test(text(section(html, "workflow"))), `#workflow must match ${phrase}`);
    const shown = inner(section(html, "quickstart"), "pre").flatMap((pre) => pre.replace(/<[^>]*>/g, "").split("\n"));
    need(shown.join("\n") === COMMANDS.join("\n"), "#quickstart commands changed");
    for (const command of shown) expect(read("README.md", repoDir).includes(command), "README.md", `quick start no longer has: ${command}`);
    need(repoLinks(section(html, "quickstart")).length > 0, "#quickstart needs a repo link");
    for (const a of [...tags(html, "a"), ...repoLinks(html)]) {
      if (/^https?:/.test(a.href) || "data-repo-link" in a) need(a.tag === "a" && "data-repo-link" in a && a.href === PLACEHOLDER, `repo links must be <a data-repo-link href="${PLACEHOLDER}">`);
    }
    need(tags(section(html, "license"), "a").some((a) => a.href === "license.txt") && /MIT license/.test(text(section(html, "license"))), "#license must link license.txt");
    expect(same("license.txt", "LICENSE"), "license.txt", "is not byte-identical to LICENSE");
  },
  domain() {
    for (const { "data-repo-link": repoLink, ...el } of tags(read("index.html"))) {
      expect(el.rel !== "canonical" && el.property !== "og:url" && el.tag !== "base", "index.html", `sets the site address in <${el.tag}>`);
      if (repoLink !== undefined) delete el.href;
      for (const value of Object.values(el)) expect(!/^\/|^[a-z]+:\/\//i.test(value), "index.html", `not relative: ${value}`);
    }
  },
  links() {
    withBuild({}, (html, out) => {
      const ids = tags(html).map((el) => el.id);
      for (const value of tags(html).flatMap((el) => [el.href, el.src]).filter((v) => v !== undefined && v !== PLACEHOLDER)) {
        expect(value.startsWith("#") ? ids.includes(value.slice(1)) : value && has(value, out), "index.html", `broken link: ${value}`);
      }
    });
  },
  html() {
    const html = read("index.html");
    const need = (ok, reason) => expect(ok, "index.html", reason);
    need(/^<!doctype html>\s*<html lang="en">/i.test(html), 'must start with a doctype and <html lang="en">');
    need(!html.includes("<!--") && !/<[^>]*=\s*[^"\s][^>]*>/.test(html.replace(/"[^"]*"/g, '""')), "use double-quoted attributes and no comments");
    for (const tag of ["title", "h1", "header", "nav", "main", "footer"]) need(tags(html, tag).length === 1, `needs exactly one <${tag}>`);
    for (const name of ["description", "viewport"]) need(tags(html, "meta").some((m) => m.name === name && m.content), `missing meta ${name}`);
    for (const img of tags(html, "img")) need(img.alt || img["aria-label"], `image without a text alternative: ${img.src}`);
    need(tags(html, "a")[0]?.href === "#main" && /^Skip to/.test(text(inner(html, "a")[0])) && tags(html, "main")[0]?.id === "main", "the first link must skip to #main");
    const ids = tags(html).flatMap((el) => el.id ?? []);
    need(new Set(ids).size === ids.length, "duplicate id");
  },
  palette() {
    const colorProp = /^(color|fill|stroke|background.*|border.*|outline.*|box-shadow|text-shadow|.*-color)$/;
    for (const { selector, prop, value } of cssRules()) {
      const where = `${selector} { ${prop}: ${value} }`;
      if (prop in PALETTE) expect(value.replace(/\s/g, "").toLowerCase() === PALETTE[prop], "styles.css", `wrong brand color: ${where}`);
      else expect(!/#[0-9a-f]{3}|\b(rgb|hsl|hwb|lab|lch|oklab|oklch|color|color-mix|light-dark)a?\(/i.test(value), "styles.css", `color outside the palette: ${where}`);
      if (/^--(bg|fg)$/.test(prop)) expect(/^var\(--(paper|ink)\)$/.test(value), "styles.css", `must be paper or ink: ${where}`);
      if (/^(color|-webkit-text-fill-color)$/.test(prop)) expect(/^(inherit|var\(--(bg|fg|paper|ink)\))$/.test(value), "styles.css", `text must be paper or ink: ${where}`);
      if (colorProp.test(prop) && !/(radius|width|offset)$/.test(prop)) {
        const names = value.replace(/var\(--[\w-]+\)/g, "").match(/[a-z]{3,}/gi) ?? [];
        expect(names.every((name) => ["solid", "none", "inherit"].includes(name)), "styles.css", `named color: ${where}`);
      }
    }
    for (const dark of [false, true]) {
      const [bg, fg] = ["--bg", "--fg"].map((name) => PALETTE[cssValue(":root", name, dark)?.slice(4, -1)]);
      expect(bg === PALETTE[dark ? "--ink" : "--paper"] && fg && contrast(bg, fg) >= 4.5, "styles.css", `${dark ? "dark" : "light"} theme colors or contrast are wrong`);
    }
    expect(cssValue("body", "background") === "var(--bg)" && cssValue("body", "color") === "var(--fg)", "styles.css", "body must use --bg and --fg");
    for (const el of tags(read("index.html"))) {
      expect(!["style", "fill", "stroke", "color", "bgcolor"].some((key) => key in el), "index.html", `inline color on <${el.tag}>`);
      if (el.name === "theme-color") expect([PALETTE["--paper"], PALETTE["--ink"]].includes(el.content), "index.html", "theme-color is off palette");
    }
  },
  assets() {
    for (const file of siteFiles().filter((f) => f.endsWith(".svg"))) expect(has(`assets/${file}`, repoDir) && same(file, `assets/${file}`), file, `is not byte-identical to assets/${file}`);
    const html = read("index.html");
    expect(!/<(svg|path)\b/i.test(html), "index.html", "contains redrawn artwork");
    expect(tags(html, "link").some((l) => l.rel === "icon" && l.href === "kojo.svg"), "index.html", "favicon must be kojo.svg");
    for (const src of ["kojo.svg", "kojo-header.svg"]) expect(tags(html, "img").some((img) => img.src === src), "index.html", `${src} is not shown`);
    expect(!cssRules().some((r) => r.prop === "object-fit"), "styles.css", "artwork must be shown whole");
  },
  "no-third-party"() {
    for (const el of tags(read("index.html"))) {
      expect(!["script", "iframe", "object", "embed", "form", "style"].includes(el.tag), "index.html", `<${el.tag}> is not allowed`);
      expect(!Object.keys(el).some((key) => /^on|^srcset$/.test(key)) && !/^(javascript|data):/i.test(el.href ?? el.src ?? ""), "index.html", `script or remote attribute on <${el.tag}>`);
      if (el.tag !== "a") expect(!/^([a-z]+:|\/\/)/i.test(el.href ?? el.src ?? ""), "index.html", `remote resource on <${el.tag}>`);
    }
    expect(!/@import|@font-face|url\(/i.test(read("styles.css")), "styles.css", "loads another resource");
    for (const file of siteFiles()) expect(!/\.(js|ts|jsx|tsx|woff2?|ttf|otf)$/.test(file), file, "scripts and fonts are not allowed");
  },
  readme() {
    const facts = [/separate Vercel project/, /Root Directory\*\* to `packages\/site`/, /no required environment variables/, /optional build-time variable `PUBLIC_REPO_URL`/, /must start with `https:\/\/`/, /owner attaches the domain later/, /separate from any kojo-edge deployment/];
    for (const fact of facts) expect(fact.test(read("README.md")), "README.md", `must match ${fact}`);
  },
  "layout-rhythm"() {
    for (const { selector, prop, value } of cssRules()) {
      const where = `${selector} { ${prop}: ${value} }`;
      if (/^(margin|padding|gap|row-gap|column-gap)/.test(prop)) expect(value.split(" ").every((v) => v === "0" || v === "auto" || (/^\d+px$/.test(v) && parseInt(v) % 8 === 0)), "styles.css", `off the 8px grid: ${where}`);
      if (prop === "border-radius") expect(["4px", "50%"].includes(value), "styles.css", `radius must be 4px: ${where}`);
      if (prop === "text-align") expect(["left", "start"].includes(value), "styles.css", `not left aligned: ${where}`);
    }
    for (const [prop, value] of [["background", "var(--ink)"], ["color", "var(--paper)"], ["--line", "var(--hairline)"]]) expect(cssValue(".band", prop) === value, "styles.css", `.band ${prop} must be ${value}`);
    expect(tags(read("index.html"), "footer")[0]?.class === "band", "index.html", "the footer must be the ink band");
  },
  "repo-url-set"() {
    const snapshot = () => siteFiles().map((file) => file + read(file)).join();
    const before = snapshot();
    withBuild({ PUBLIC_REPO_URL: EXAMPLE }, (html) => {
      const links = repoLinks(html);
      expect(links.length === repoLinks(read("index.html")).length && links.every((a) => a.href === EXAMPLE), "dist/index.html", "a data-repo-link was not rewritten");
      expect(!html.includes(PLACEHOLDER), "dist/index.html", "still has the placeholder URL");
    });
    expect(snapshot() === before, "packages/site", "the build changed a source file");
  },
  "repo-url-invalid"() {
    for (const url of ["http://example.com/acme/kojo", "https://", "https:///kojo", "https://a b.com", "https://a.com/ ", 'https://a.com/"', "https://a.com/'", "https://a.com/<b>", "https://me:pw@a.com", "javascript:alert(1)"]) {
      withTemp((out) => {
        const run = runBuild({ args: [out], env: { PUBLIC_REPO_URL: url } });
        expect(run.status === 1 && run.stderr.includes("PUBLIC_REPO_URL"), "scripts/build.mjs", `must exit 1 and name PUBLIC_REPO_URL for ${url}`);
        expect(readdirSync(out).length === 0, "scripts/build.mjs", `wrote output for ${url}`);
      });
    }
  },
  "clean-dist"() {
    const dist = join(siteDir, "dist");
    withTemp((dir) => {
      for (const [out, args] of [[dist, []], [join(dir, "out"), [join(dir, "out")]]]) {
        mkdirSync(out, { recursive: true });
        writeFileSync(join(out, "stale.txt"), "stale");
        expect(runBuild({ args }).status === 0 && has("index.html", out), out, "build failed");
        expect(!has("stale.txt", out), out, "stale.txt survived the build");
      }
      // Runs on a copy, because a broken guard would delete the source.
      const site = join(dir, "repo/site");
      cpSync(siteDir, site, { recursive: true });
      for (const bad of [site, join(dir, "repo"), join(site, "scripts")]) {
        expect(runBuild({ args: [bad], site }).status === 1 && has("index.html", site) && has("scripts/build.mjs", site), "scripts/build.mjs", `must refuse ${bad} as output`);
      }
    });
  },
  headers() {
    const rule = JSON.parse(read("vercel.json")).headers?.find((r) => r.source === "/(.*)" && !r.has && !r.missing);
    const header = (key) => rule?.headers.find((h) => h.key.toLowerCase() === key)?.value ?? "";
    const csp = header("content-security-policy").split(/;\s*/);
    for (const directive of ["default-src 'none'", "frame-ancestors 'none'"]) expect(csp.includes(directive), "vercel.json", `CSP needs ${directive}`);
    expect(header("x-content-type-options") === "nosniff", "vercel.json", "needs X-Content-Type-Options: nosniff");
    expect(header("referrer-policy"), "vercel.json", "needs a Referrer-Policy");
  },
};

const [mode, argument] = process.argv.slice(2);
if (!Object.hasOwn(MODES, mode ?? "")) {
  console.log(`FAIL usage: check-site.mjs <mode>, one of: ${Object.keys(MODES).join(", ")}`);
  process.exit(1);
}
try {
  MODES[mode](argument);
} catch (error) {
  expect(false, "check-site.mjs", error.message);
}
for (const failure of failures) console.log(`FAIL ${mode}: ${failure}`);
if (failures.length) process.exit(1);
console.log(`PASS ${mode}`);
