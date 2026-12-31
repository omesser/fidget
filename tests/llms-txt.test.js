// llms.txt is Generated (ADR-0011) from README.md. These tests assemble the site
// with the script pages.yml runs, so the file AI answer engines fetch is the one checked.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { tempDir } from "./temp-path.js";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SITE_URL = "https://omesser.github.io/fidget/";

let site;
let text;

before((t) => {
  site = join(tempDir(t, "llms-txt-"), "_site");
  execFileSync(join(ROOT, "scripts", "assemble-site.sh"), [site, "/dev/null"], { cwd: ROOT, stdio: "pipe" });
  text = readFileSync(join(site, "llms.txt"), "utf8");
});

test("the generator self-check passes", () => {
  const out = execFileSync("python3", [join(ROOT, "scripts", "make-llms-txt.py"), "--self-check"],
    { cwd: ROOT, encoding: "utf8" });
  assert.match(out, /self-check:/);
});

test("it opens with the project name and says Fidget is a desktop pet", () => {
  assert.ok(text.startsWith("# Fidget\n\n> Fidget is a desktop pet "), text.slice(0, 80));
});

test("Optional is the last section, as llmstxt.org reads it", () => {
  const headings = [...text.matchAll(/^## (.+)$/gm)].map((m) => m[1]);
  assert.equal(headings.at(-1), "Optional");
});

test("every README FAQ question is linked", () => {
  const readme = readFileSync(join(ROOT, "README.md"), "utf8");
  const faq = readme.split(/^## FAQ$/m)[1].split(/^## /m)[0];
  const questions = [...faq.matchAll(/^### (.+)$/gm)].map((m) => m[1]);
  assert.ok(questions.length > 0);
  for (const question of questions) assert.ok(text.includes(`[${question}](`), `llms.txt lacks: ${question}`);
});

test("every site link is a page the site publishes", () => {
  const pages = [...text.matchAll(/\]\((https:\/\/omesser\.github\.io\/fidget\/[^)]*)\)/g)].map((m) => m[1]);
  assert.ok(pages.length > 0);
  for (const url of pages) {
    const page = url.slice(SITE_URL.length) || "index.html";
    assert.ok(existsSync(join(site, page)), `llms.txt links ${url}, which _site lacks`);
  }
});
