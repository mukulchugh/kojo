// Copies the static site into dist/, or into the folder given as the first argument.
// PUBLIC_REPO_URL, when set, replaces the placeholder repository links in the built HTML.
import { copyFileSync, existsSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve, sep } from "node:path";

const siteDir = resolve(import.meta.dirname, "..");
const distDir = join(siteDir, "dist");
const COPIED = ["styles.css", "kojo.svg", "kojo-header.svg", "license.txt"];

function fail(message) {
  console.error(`build failed: ${message}`);
  process.exit(1);
}

function isValidRepoUrl(value) {
  return (
    /^https:\/\/[^/?#]/.test(value) &&
    !/[\s\p{Cc}"'`<>\\]/u.test(value) &&
    !/^https:\/\/[^/?#]*@/.test(value) &&
    URL.canParse(value)
  );
}

// The output folder is deleted first, so it must never hold, or sit among, the source files.
function resolveOutDir(argument) {
  const path = resolve(argument ?? distDir);
  const outDir = existsSync(path) ? realpathSync(path) : path;
  const holdsSource = `${siteDir}${sep}`.startsWith(outDir.endsWith(sep) ? outDir : `${outDir}${sep}`);
  const insideSource = outDir.startsWith(`${siteDir}${sep}`) && outDir !== distDir;
  if (holdsSource || insideSource) fail("the output folder must not contain or overlap the site source.");
  return outDir;
}

const repoUrl = process.env.PUBLIC_REPO_URL ?? "";
if (repoUrl && !isValidRepoUrl(repoUrl)) {
  // The value is not printed: it can hold credentials.
  fail("PUBLIC_REPO_URL must be a valid https:// URL without spaces, quotes, angle brackets or credentials.");
}

const outDir = resolveOutDir(process.argv[2]);
let html = readFileSync(join(siteDir, "index.html"), "utf8");
if (repoUrl) {
  const href = ` href="${repoUrl.replaceAll("&", "&amp;")}"`;
  html = html.replace(/<a\b[^>]*\sdata-repo-link\b[^>]*>/g, (tag) => tag.replace(/\shref="[^"]*"/, () => href));
}

rmSync(outDir, { recursive: true, force: true });
mkdirSync(outDir, { recursive: true });
writeFileSync(join(outDir, "index.html"), html);
for (const file of COPIED) copyFileSync(join(siteDir, file), join(outDir, file));
console.log(`built ${COPIED.length + 1} files into ${outDir}`);
