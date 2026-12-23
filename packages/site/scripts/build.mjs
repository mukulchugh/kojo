#!/usr/bin/env node
// Copies the static site into dist/ (or the folder given as the first argument).
// PUBLIC_REPO_URL, when set, replaces the placeholder repository links in the built HTML.
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const siteDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = resolve(process.argv[2] ?? join(siteDir, "dist"));
const COPIED = ["styles.css", "copy.js", "kojo.svg", "kojo-header.svg", "license.txt"];

function repoUrlProblem(value) {
  if (!value.startsWith("https://")) return "it must start with https://";
  if (/[\s\u0000-\u001f\u007f"'`<>\\]/.test(value)) {
    return "it must not contain spaces, control characters, quotes, angle brackets or backslashes";
  }
  if (!/^https:\/\/[^/?#]/.test(value) || !URL.canParse(value)) return "it is not a valid URL";
  if (/^https:\/\/[^/?#]*@/.test(value)) return "it must not contain a user name or password";
  return null;
}

function fail(message) {
  // The value is never printed: it can hold credentials.
  console.error(`build failed: ${message}`);
  process.exit(1);
}

const repoUrl = process.env.PUBLIC_REPO_URL ?? "";
if (repoUrl) {
  const problem = repoUrlProblem(repoUrl);
  if (problem) fail(`PUBLIC_REPO_URL is invalid: ${problem}.`);
}
if (outDir === siteDir) fail("the output folder must not be the source folder.");

let html = readFileSync(join(siteDir, "index.html"), "utf8");
if (repoUrl) {
  const href = repoUrl.replaceAll("&", "&amp;");
  html = html.replace(/<a\b[^>]*\sdata-repo-link\b[^>]*>/g, (tag) =>
    tag.replace(/\shref="[^"]*"/, () => ` href="${href}"`),
  );
}

mkdirSync(outDir, { recursive: true });
writeFileSync(join(outDir, "index.html"), html);
for (const file of COPIED) copyFileSync(join(siteDir, file), join(outDir, file));
console.log(`built ${COPIED.length + 1} files into ${outDir}`);
