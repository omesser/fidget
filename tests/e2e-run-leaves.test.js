import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { test } from "node:test";
import { resolvePwsh } from "./pwsh-resolve.js";
import { tempDir } from "./temp-path.js";

const scripts = join(import.meta.dirname, "..", ".github", "scripts");
const pwsh = resolvePwsh();

// Each runner as the e2e job starts it; the pwsh one skips where pwsh is missing.
const runners = [
  { name: "e2e-run-leaves.sh", command: "bash", args: [join(scripts, "e2e-run-leaves.sh"), ".x11.sh"], skip: false },
  {
    name: "e2e-run-leaves.ps1",
    command: pwsh.command,
    args: [...(pwsh.args ?? []), "-NoProfile", "-File", join(scripts, "e2e-run-leaves.ps1"), ".win.ps1"],
    skip: pwsh.kind === "ready" ? false : pwsh.reason,
  },
];

// Runs the leaves with a stand-in `cargo` whose exit code is the leaf's name:
// `pass` 0, `skip` 2, anything else 1. The name is its 7th argument, as in
// `cargo run -q -p fidget-verify -- scenario <name> --go`.
function runLeaves(t, runner, scenarios) {
  const dir = tempDir(t, "e2e-run-leaves-");
  mkdirSync(join(dir, "bin"));
  const cargo = join(dir, "bin", "cargo");
  writeFileSync(cargo, '#!/bin/sh\ncase "$7" in pass) exit 0 ;; skip) exit 2 ;; *) exit 1 ;; esac\n');
  chmodSync(cargo, 0o755);
  const summary = join(dir, "summary.md");
  const run = spawnSync(runner.command, runner.args, {
    cwd: dir,
    encoding: "utf8",
    env: {
      ...process.env,
      PATH: `${join(dir, "bin")}${delimiter}${process.env.PATH}`,
      SCENARIOS: scenarios,
      RUNNER_TEMP: dir,
      GITHUB_STEP_SUMMARY: summary,
    },
  });
  return { status: run.status, output: run.stdout + run.stderr, summary: readFileSync(summary, "utf8") };
}

const verdicts = (text) => (text.match(/^\S+ +(PASS|SKIP|FAIL \(\d+\))$/gm) ?? []).map((line) => line.replace(/ +/, " "));

for (const runner of runners) {
  test(`${runner.name}: each leaf gets its verdict, in the log and the step summary`, { skip: runner.skip }, (t) => {
    const run = runLeaves(t, runner, "pass skip broken");
    assert.equal(run.status, 1, run.output);
    const expected = ["pass PASS", "skip SKIP", "broken FAIL (1)"];
    assert.deepEqual(verdicts(run.output), expected);
    assert.deepEqual(verdicts(run.summary), expected);
    assert.match(run.summary, /^```\n[^]*```\n?$/);
  });

  test(`${runner.name}: a SKIP alone fails the run`, { skip: runner.skip }, (t) => {
    const run = runLeaves(t, runner, "pass skip");
    assert.equal(run.status, 1, run.output);
  });

  test(`${runner.name}: a run whose every leaf passes succeeds`, { skip: runner.skip }, (t) => {
    const run = runLeaves(t, runner, "pass");
    assert.equal(run.status, 0, run.output);
    assert.deepEqual(verdicts(run.summary), ["pass PASS"]);
  });
}
