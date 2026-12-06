import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { tempDir } from "./temp-path.js";

const script = join(import.meta.dirname, "..", ".github", "scripts", "e2e-scope.py");

// A scenario tree: each key a path under the repository, each value its text.
function repo(t, files) {
  const dir = tempDir(t, "e2e-scope-");
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), text);
  }
  return dir;
}

// The scope's output for a pull request's paths: each platform it runs, with
// its leaf names ("" for every leaf).
function scope(dir, changed) {
  return parse(execFileSync("python3", [script, "changed"], { cwd: dir, input: changed.join("\n") + "\n", encoding: "utf8" }));
}

function parse(output) {
  const lines = Object.fromEntries(output.trim().split("\n").map((line) => line.split(/=(.*)/s, 2)));
  const platforms = Object.fromEntries(JSON.parse(lines.matrix).map((entry) => [entry.platform, entry.scenarios]));
  assert.equal(lines.run, String(Object.keys(platforms).length > 0));
  return platforms;
}

const ci = "scripts/scenarios/ci";
const helpers = "scripts/scenarios/helpers";

test("a changed leaf runs only that leaf", (t) => {
  const dir = repo(t, {
    [`${ci}/control-click-menu.win.ps1`]: "",
    [`${ci}/question-bubble.win.ps1`]: "",
  });
  assert.deepEqual(scope(dir, [`${ci}/control-click-menu.win.ps1`]), { windows: "control-click-menu" });
});

test("a changed leaf runs only on its own platform", (t) => {
  const dir = repo(t, {
    [`${ci}/thinking-row.macos.sh`]: "",
    [`${ci}/thinking-row.x11.sh`]: "",
    [`${ci}/thinking-row.win.ps1`]: "",
  });
  assert.deepEqual(scope(dir, [`${ci}/thinking-row.x11.sh`, `${ci}/thinking-row.win.ps1`]), {
    linux: "thinking-row",
    windows: "thinking-row",
  });
});

test("a deleted leaf is not run", (t) => {
  const dir = repo(t, { [`${ci}/thinking-row.x11.sh`]: "" });
  assert.deepEqual(scope(dir, [`${ci}/gone.x11.sh`, `${ci}/thinking-row.x11.sh`]), { linux: "thinking-row" });
});

test("a helper a leaf uses runs every leaf", (t) => {
  const dir = repo(t, {
    [`${ci}/thinking-row.win.ps1`]: `$h = "$root/scripts/scenarios/helpers/fixture-harness.sh"\n`,
    [`${ci}/glass-tint.win.ps1`]: "",
    [`${helpers}/fixture-harness.sh`]: "",
  });
  assert.deepEqual(scope(dir, [`${helpers}/fixture-harness.sh`, `${ci}/glass-tint.win.ps1`]), { windows: "" });
});

test("a helper another helper loads runs every leaf", (t) => {
  const dir = repo(t, {
    [`${ci}/chat-level.macos.sh`]: `. "$root/scripts/scenarios/helpers/wait-helpers.macos.sh"\n`,
    [`${helpers}/wait-helpers.macos.sh`]: `. "$(dirname "$0")/wait-helpers.sh"\n`,
    [`${helpers}/wait-helpers.sh`]: "",
  });
  assert.deepEqual(scope(dir, [`${helpers}/wait-helpers.sh`]), { macos: "" });
});

test("a helper runs only the platforms whose leaves load it", (t) => {
  const dir = repo(t, {
    [`${ci}/thinking-row.win.ps1`]: `. "$PSScriptRoot/../helpers/wait-helpers.win.ps1"\n`,
    [`${ci}/thinking-row.x11.sh`]: `. "$root/scripts/scenarios/helpers/wait-helpers.linux.sh"\n`,
    [`${helpers}/wait-helpers.win.ps1`]: "",
    [`${helpers}/wait-helpers.linux.sh`]: "",
  });
  assert.deepEqual(scope(dir, [`${helpers}/wait-helpers.linux.sh`]), { linux: "" });
});

test("a tool in scripts/ a leaf builds runs every leaf", (t) => {
  const dir = repo(t, {
    [`${ci}/chat-level.macos.sh`]: `swiftc -o "$tools/ax" "$root/scripts/ax-settings.swift"\n`,
    [`${ci}/thinking-row.macos.sh`]: "",
    "scripts/ax-settings.swift": "",
  });
  assert.deepEqual(scope(dir, ["scripts/ax-settings.swift"]), { macos: "" });
});

// A label or a dispatch names the platforms and leaves itself.
function run(dir, ...args) {
  return parse(execFileSync("python3", [script, "run", ...args], { cwd: dir, encoding: "utf8" }));
}

test("a label runs every leaf of its platform only", (t) => {
  assert.deepEqual(run(repo(t, {}), "linux"), { linux: "" });
});

test("a dispatch runs each named leaf on the platforms that have it", (t) => {
  const dir = repo(t, {
    [`${ci}/thinking-row.macos.sh`]: "",
    [`${ci}/thinking-row.x11.sh`]: "",
    [`${ci}/thinking-row.win.ps1`]: "",
    [`${ci}/glass-tint.win.ps1`]: "",
  });
  assert.deepEqual(run(dir, "all", " thinking-row glass-tint "), {
    linux: "thinking-row",
    macos: "thinking-row",
    windows: "thinking-row glass-tint",
  });
});

test("a dispatch naming a leaf no picked platform has is refused", (t) => {
  const dir = repo(t, { [`${ci}/glass-tint.win.ps1`]: "" });
  assert.throws(() => execFileSync("python3", [script, "run", "linux", "glass-tint"], { cwd: dir, stdio: "pipe" }), /glass-tint/);
});

test("each platform runs on its own runner", (t) => {
  const dir = repo(t, { [`${ci}/thinking-row.macos.sh`]: "", [`${ci}/thinking-row.x11.sh`]: "", [`${ci}/thinking-row.win.ps1`]: "" });
  const output = execFileSync("python3", [script, "changed"], {
    cwd: dir,
    input: ["macos.sh", "x11.sh", "win.ps1"].map((suffix) => `${ci}/thinking-row.${suffix}`).join("\n"),
    encoding: "utf8",
  });
  const matrix = JSON.parse(output.match(/^matrix=(.*)$/m)[1]);
  assert.deepEqual(Object.fromEntries(matrix.map((entry) => [entry.platform, entry.os])), {
    linux: "ubuntu-latest",
    macos: "macos-latest",
    windows: "windows-latest",
  });
});

test("an unknown platform is refused", () => {
  assert.throws(() => execFileSync("python3", [script, "run", "beos"], { stdio: "pipe" }), /usage/);
});
