// llms.txt is Generated (ADR-0011) from README.md. These tests assemble the site
// with the script pages.yml runs, so the file AI answer engines fetch is the one
// checked. Assembly already runs the generator's self-check and its link checks.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { tempDir } from "./temp-path.js";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

let text;

before((t) => {
  const site = join(tempDir(t, "llms-txt-"), "_site");
  execFileSync(join(ROOT, "scripts", "assemble-site.sh"), [site, "/dev/null"], { cwd: ROOT, stdio: "pipe" });
  text = readFileSync(join(site, "llms.txt"), "utf8");
});

test("it opens with the project name and says Fidget is a desktop pet", () => {
  assert.ok(text.startsWith("# Fidget\n\n> Fidget is a desktop pet "), text.slice(0, 80));
});

test("Optional is the last section, as llmstxt.org reads it", () => {
  const headings = [...text.matchAll(/^## (.+)$/gm)].map((m) => m[1]);
  assert.equal(headings.at(-1), "Optional");
});

test("every README FAQ question carries its whole first answer paragraph", () => {
  const readme = readFileSync(join(ROOT, "README.md"), "utf8");
  const faq = readme.split(/^## FAQ$/m)[1].split(/^## /m)[0];
  const rows = [...faq.matchAll(/^### (.+)\n\n(.+)$/gm)];
  assert.ok(rows.length > 0);
  for (const [, question, answer] of rows) {
    const plain = answer.replace(/\[([^\]]+)\]\([^)]+\)/g, "$1").replace(/[`*]/g, "").trim();
    assert.ok(text.includes(`[${question}](`) && text.includes(`: ${plain}\n`), `llms.txt cuts or lacks: ${question}`);
  }
});
