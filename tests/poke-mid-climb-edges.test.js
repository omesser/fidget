// poke-mid-climb.win.ps1 picks a place target from overlay "covers WxH at (x,y)"
// lines. Get-ClimbEdges is loaded through the parser, so the leaf's launch never runs.
// The two lines are a primary at the origin and a portrait display to its left.
// The X11 leaf's press checks run on trace lines from e2e-linux runs.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { resolvePwsh } from "./pwsh-resolve.js";
import { tempDir } from "./temp-path.js";

const script = join(import.meta.dirname, "..", "scripts", "scenarios", "ci", "poke-mid-climb.win.ps1");

const resolved = resolvePwsh();
const skip = resolved.kind === "ready" ? false : resolved.reason;

const LINES = [
  "overlay: overlay-0 covers 3440x1440 at (0,0)",
  "overlay: overlay-1 covers 1200x1920 at (-1200,-209)",
];

function loader(body) {
  return `
$tokens = $null; $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:CLIMB_SCRIPT, [ref]$tokens, [ref]$errors)
if ($errors.Count -gt 0) { throw "parse errors: $($errors | Out-String)" }
foreach ($name in @("Get-ClimbEdges", "Get-RestDecision")) {
  $fn = $ast.FindAll({ $args[0] -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $args[0].Name -eq $name }, $true)
  if ($fn.Count -ne 1) { throw "missing function $name" }
  Invoke-Expression $fn[0].Extent.Text
}
$ceiling = $ast.FindAll({ $args[0] -is [System.Management.Automation.Language.AssignmentStatementAst] -and $args[0].Left.Extent.Text -eq '$RestCeilingMs' }, $true)
if ($ceiling.Count -ne 0) { throw "RestCeilingMs is back: no wall-clock limit on the rest wait" }
${body}
`;
}

const EDGES = loader(`
$edges = Get-ClimbEdges ($env:CLIMB_LINES -split "\`n")
if ($null -eq $edges) { throw "no edges" }
Write-Output "$($edges.Left) $($edges.Right) $($edges.LeftTarget) $($edges.RightTarget)"
`);

// Get-RestDecision <state> <moved> <still> <ms since progress>
const REST = loader(`
$climbAfterAMinute = Get-RestDecision "Climbing" $true $false 0
$fallStuck = Get-RestDecision "Falling" $false $false 3000
$climbPaused = Get-RestDecision "Climbing" $false $false 2900
$groundedStill = Get-RestDecision "Grounded" $false $true 0
$walkingLong = Get-RestDecision "Walking" $true $false 3000
$walkingStuck = Get-RestDecision "Walking" $false $false 3000
Write-Output "$climbAfterAMinute $fallStuck $climbPaused $groundedStill $walkingLong $walkingStuck"
`);

const PWSH_HOST_ABORT =
  /FileLoadException|Microsoft\.Management\.Infrastructure|Abort trap|not properly handled/;

function pwshHostAborted(run) {
  return PWSH_HOST_ABORT.test(`${run?.stdout ?? ""}\n${run?.stderr ?? ""}`);
}

function runLeaf(t, command) {
  const run = spawnSync(resolved.command, [...(resolved.args ?? []), "-NoProfile", "-NonInteractive", "-Command", command], {
    encoding: "utf8",
    env: { ...process.env, CLIMB_SCRIPT: script, CLIMB_LINES: LINES.join("\n") },
  });
  if (run.status !== 0 && pwshHostAborted(run)) {
    t.skip("pwsh aborted before the climb leaf ran");
    return null;
  }
  assert.equal(run.status, 0, `pwsh failed:\n${run.stdout}\n${run.stderr}`);
  return run.stdout.trim();
}

function edges(t) {
  const line = runLeaf(t, EDGES);
  if (line == null) return null;
  const [left, right, leftTarget, rightTarget] = line.split(/\s+/).map(Number);
  return { left, right, leftTarget, rightTarget };
}

test("the right edge target is the far side of the wide display", { skip }, (t) => {
  const got = edges(t);
  if (got == null) return;
  assert.deepEqual(got, { left: -1200, right: 3440, leftTarget: -1200, rightTarget: 3439 });
});

test("a frame that moved (walking, climbing or falling) is progress; 3 s with none gives up", { skip }, (t) => {
  const got = runLeaf(t, REST);
  if (got == null) return;
  assert.equal(got, "progress give-up wait done progress give-up");
});

const x11 = join(import.meta.dirname, "..", "scripts", "scenarios", "ci", "poke-mid-climb.x11.sh");

// Loads the leaf's one-line trace readers into bash, so the launch never runs.
function x11Press(t, lines) {
  const src = readFileSync(x11, "utf8");
  const fns = src.match(/^(presses|press_missed)\(\) \{.*\}$/gm) ?? [];
  assert.equal(fns.length, 2, "missing presses or press_missed");
  const trace = join(tempDir(t, "poke-x11-"), "app.log");
  writeFileSync(trace, lines.join("\n") + "\n");
  const run = spawnSync("bash", ["-c", `trace="$1"\n${fns.join("\n")}\necho "$(presses) $(press_missed && echo missed || echo hit)"`, "-", trace], {
    encoding: "utf8",
  });
  assert.equal(run.status, 0, run.stderr);
  return run.stdout.trim();
}

const DRAG_UP =
  "click: up hits=[true] target=Some(0) cursor=(0,1035)->(0,1035) press=(0,1035) scale=1.0 visible=true sprite=(-67,990)";

// Run 47859713311: the press landed on row 13, above the solid art, and the
// leaf waited out a Poke that could not come.
test("X11: a press that missed the climbing sprite reads as a miss", (t) => {
  const got = x11Press(t, [
    DRAG_UP,
    "click: down hits=[false] target=None cursor=(11,971)->(11,971) press=(11,971) scale=1.0 visible=true sprite=untargeted(-45,958)",
    "click: up hits=[true] target=Some(0) cursor=(11,971)->(11,971) press=(11,971) scale=1.0 visible=true sprite=(-45,945)",
  ]);
  assert.equal(got, "1 missed");
});

test("X11: a press on the climbing sprite reads as a hit", (t) => {
  const got = x11Press(t, [
    DRAG_UP,
    "click: down hits=[true] target=Some(0) cursor=(11,971)->(11,971) press=(11,971) scale=1.0 visible=true sprite=(-45,953)",
  ]);
  assert.equal(got, "1 hit");
});

// The press lands at least click_at's 0.12 s hold of climb (about 20 px) after
// the read, so aiming above the read top can land above the solid art at row 15.
test("X11: the click aims below the read top of the sprite", () => {
  const src = readFileSync(x11, "utf8");
  const aim = src.match(/^ {2}click_at "\$px" "\$\(\(sy ([+-]) (\d+)\)\)"/m);
  assert.ok(aim, "click_at no longer aims at sy +/- N");
  assert.equal(aim[1], "+", `aims ${aim[1]}${aim[2]} px from the read top`);
});
