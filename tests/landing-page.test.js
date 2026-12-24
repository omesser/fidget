// The landing page is Generated (ADR-0038): its words come from README.md and
// its cast from characters/. These tests assemble the site with the script
// pages.yml runs, so a page that names art the site lacks fails here, not after deploy.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { tempDir } from "./temp-path.js";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SCRIPT = join(ROOT, "scripts", "make-landing-page.py");
const PAGE = "index.html";

// scripts/assemble-site.sh is what pages.yml runs; it reads the file the step
// before it fetched from GitHub, here a fixture shaped like
// `gh release view --json tagName,assets`.
const ASSEMBLE = join(ROOT, "scripts", "assemble-site.sh");

const DOWNLOAD = "https://github.com/omesser/fidget/releases/download/v0.1.0";
const LATEST = "https://github.com/omesser/fidget/releases/latest";
const ASSETS = ["Fidget_0.1.0_aarch64.dmg", "Fidget_0.1.0_amd64.AppImage", "Fidget_0.1.0_amd64.deb",
  "Fidget_0.1.0_x64-setup.exe"];

function releaseFile(name, assets) {
  const path = join(scratch, name);
  writeFileSync(path, JSON.stringify({
    tagName: "v0.1.0",
    assets: assets.map((asset) => ({ name: asset, url: `${DOWNLOAD}/${asset}` })),
  }));
  return path;
}

const buttons = (page) =>
  [...page.match(/<div class="get" id="get"[^>]*>([\s\S]*?)<\/div>/)[1].matchAll(/href="([^"]+)"/g)].map((m) => m[1]);
// The lines under each button's OS name: the release tag when the button links
// that release's asset, then its format.
const lines = (page) =>
  [...page.match(/<div class="get" id="get"[^>]*>([\s\S]*?)<\/div>/)[1].matchAll(/<a [^>]*>([\s\S]*?)<\/a>/g)]
    .map((m) => [...m[1].matchAll(/<span[^>]*>([^<]*)<\/span>/g)].map((s) => s[1]));

let scratch;
let site;

before((t) => {
  scratch = tempDir(t, "landing-page-");
  site = join(scratch, "_site");
  const release = releaseFile("release.json", ASSETS);
  execFileSync(ASSEMBLE, [site, release], { cwd: ROOT, stdio: "pipe" });
});

const published = (name) => readFileSync(join(site, name), "utf8");

test("the generator self-check passes", () => {
  const out = execFileSync("python3", [SCRIPT, "--self-check"], { cwd: ROOT, encoding: "utf8" });
  assert.match(out, /self-check:/);
});

test("the page leads with the README headline", () => {
  const readme = readFileSync(join(ROOT, "README.md"), "utf8");
  const headline = readme.match(/^# (.+)$/m)[1];
  assert.ok(published(PAGE).includes(`<h1>${headline}</h1>`), `the page leads with: ${headline}`);
});

test("the page names every Character a manifest declares", () => {
  const page = published(PAGE);
  const names = readdirSync(join(ROOT, "characters"))
    .filter((dir) => existsSync(join(ROOT, "characters", dir, "character.manifest")))
    .map((dir) =>
      readFileSync(join(ROOT, "characters", dir, "character.manifest"), "utf8").match(/^name = "(.+)"$/m)[1],
    );
  assert.ok(names.length > 1, "characters/ holds the cast");
  // The hero picker names each one under its sprite; with JS on the name is
  // only visually hidden, so it stays the option's accessible name.
  const picker = page.match(/<ul class="k3-stage"[^>]*>([\s\S]*?)<\/ul>/)?.[1] ?? "";
  for (const name of names) {
    assert.ok(picker.includes(`<span>${name}</span>`), `the picker shows ${name}`);
  }
});

test("every frame the page names is in the assembled site", () => {
  const page = published(PAGE);
  const srcs = [...page.matchAll(/src="([^"]+)"/g)].map((m) => m[1]);
  // A <picture> source names its file only in srcset, so a missing copy there
  // breaks the image just for the browsers that pick that source.
  const sets = [...page.matchAll(/srcset="([^"]+)"/g)].flatMap((m) =>
    m[1].split(",").map((c) => c.trim().split(/\s+/)[0]),
  );
  assert.ok(sets.length > 0, "the hero banner names its sources");
  const loops = [...page.matchAll(/data-frames="([^"]+)"/g)].flatMap((m) =>
    JSON.parse(m[1].replaceAll("&quot;", '"')),
  );
  assert.ok(loops.length > srcs.length, "the cast and the hero carry their loops");
  // An off-site URL, protocol-relative ones such as GoatCounter's included, is not ours to publish.
  for (const path of [...srcs, ...sets, ...loops].filter((p) => !/^(https?:)?\/\//.test(p))) {
    assert.ok(existsSync(join(site, path)), `${path} is published`);
  }
});

// ADR-0006: the perched hero takes its generated size, so it stays on the
// integer scale the rest of the cast uses.
test("the Demo window clip uses the 23 / 13 aspect ratio of demo.mp4", () => {
  const page = published(PAGE);
  assert.match(page, /\.clip\s*\{[^}]*aspect-ratio:\s*23\s*\/\s*13\b/);
  assert.doesNotMatch(page, /\.clip\s*\{[^}]*aspect-ratio:\s*2\s*\/\s*1\b/);
});

test("the hero perched on the main window is drawn at Buddy Bot's generated size", () => {
  const page = published(PAGE);
  const data = JSON.parse(page.match(/<script type="application\/json" id="play-data">([\s\S]*?)<\/script>/)[1]);
  const tag = page.match(/<img [^>]*id="hero-sprite"[^>]*>/)[0];
  const [w, h] = data.cast["buddy-bot"].size;
  assert.match(tag, new RegExp(` width="${w}" height="${h}"`));
});

// The playground and the page character share one blob. The picker offers
// every Character, so each carries both players' loops, its size, and the
// lines its personality.txt quotes after "heard to say:" or "known to say:".
test("the playground data carries every Character, Buddy Bot first, each with its loops and its own lines", () => {
  const data = JSON.parse(published(PAGE).match(/<script type="application\/json" id="play-data">([\s\S]*?)<\/script>/)[1]);
  const ids = readdirSync(join(ROOT, "characters")).filter((id) => existsSync(join(ROOT, "characters", id, "character.manifest")));
  assert.deepEqual(Object.keys(data.cast), ["buddy-bot", ...ids.filter((id) => id !== "buddy-bot").sort()]);
  for (const [pkg, member] of Object.entries(data.cast)) {
    assert.deepEqual(Object.keys(member.loops).sort(),
      ["fall", "hold", "idle", "land", "react", "sit", "sleep", "talk", "walk"], `${pkg} carries every loop`);
    for (const frame of Object.values(member.loops).flatMap((loop) => loop.frames)) {
      assert.ok(existsSync(join(site, frame)), `${frame} is published`);
    }
    assert.ok(member.size.every((side) => side > 0), `${pkg} has a size`);
    const personality = readFileSync(join(ROOT, "characters", pkg, "personality.txt"), "utf8").replace(/\s+/g, " ");
    assert.ok(member.lines.length > 0 && member.lines.every((line) => personality.includes(`"${line}"`)),
      `${pkg}'s lines are quotes from its personality.txt: ${JSON.stringify(member.lines)}`);
  }
  assert.equal(data.cast["timber-wolf"].lines.includes("Mad Cat"), false, "a quote outside the lines paragraph is not a line");
  assert.deepEqual(data.cast.nim.size, [128, 128], "a pixel Character scales by the default scale");
});

test("a fixture README reaches the page, and one with no H1 fails the build", () => {
  const readme = join(scratch, "README.md");
  const out = join(scratch, "fixture");
  const rest = readFileSync(join(ROOT, "README.md"), "utf8").replace(/^# .+$/m, "");

  writeFileSync(readme, `# A fixture headline\n${rest}`);
  execFileSync("python3", [SCRIPT, "--readme", readme, "--out", out], { cwd: ROOT, stdio: "pipe" });
  assert.match(readFileSync(join(out, PAGE), "utf8"), /<h1>A fixture headline<\/h1>/);

  writeFileSync(readme, rest);
  assert.throws(
    () => execFileSync("python3", [SCRIPT, "--readme", readme, "--out", out], { cwd: ROOT, stdio: "pipe" }),
    (error) => /no H1/.test(error.stderr.toString()),
  );
});

// The hero video is the first attachment URL alone on its line, which is how
// GitHub embeds a video in the README. Without one the hero is the desk scene.
function heroFrom(videoLine) {
  const readme = join(scratch, "README.md");
  const out = join(scratch, "hero");
  const source = readFileSync(join(ROOT, "README.md"), "utf8")
    .replace(/^https:\/\/github\.com\/user-attachments\/.*$/gm, "")
    .replace("## What it does", `${videoLine}\n\n## What it does`);
  writeFileSync(readme, source);
  execFileSync("python3", [SCRIPT, "--readme", readme, "--out", out], { cwd: ROOT, stdio: "pipe" });
  return readFileSync(join(out, PAGE), "utf8");
}

test("an attachment line in the README becomes the hero video", () => {
  const page = heroFrom("https://github.com/user-attachments/assets/0a1b2c3d-4e5f-6789-abcd-ef0123456789");
  const videos = [...page.matchAll(/<video [^>]*src="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(videos, ["https://github.com/user-attachments/assets/0a1b2c3d-4e5f-6789-abcd-ef0123456789"]);
});

test("a README with no attachment line keeps the sprite hero", () => {
  const page = heroFrom("");
  assert.ok(!page.includes("<video"), "no video without an attachment line");
  assert.ok(page.includes('id="hero-sprite"'), "the desk scene holds the hero sprite");
});

test("a bare URL that is not an attachment is not a video", () => {
  const page = heroFrom("https://github.com/omesser/fidget/releases/download/v0.0.1-dev/demo.mp4");
  assert.ok(!page.includes("<video"), "only a user-attachments URL embeds as a video");
});

// The root is the landing page, the directory moves to
// /design.html, and every design page it lists stays published.
test("the root is the landing page and every design page stays reachable", () => {
  const pages = ["characters.html", "cues.html", "bubble.html", "chat.html", "chat-mockups.html",
    "expression.html", "window-titles-hint.html"];
  const root = published("index.html");
  const directory = published("design.html");
  assert.match(root, /<link rel="canonical" href="https:\/\/omesser\.github\.io\/fidget\/">/);
  assert.match(root, /<a href="design\.html">Design pages<\/a>/);
  assert.match(directory, /<title>Fidget design pages<\/title>/);
  for (const page of pages) {
    assert.ok(existsSync(join(site, page)), `${page} is published`);
    assert.ok(directory.includes(`href="${page}"`), `design.html links ${page}`);
  }
  assert.ok(!existsSync(join(site, "landing.html")), "nothing publishes landing.html");
});

// the README links Fidget Cues, so the landing page does too.
test("the landing page links the published Fidget Cues page", () => {
  const root = published("index.html");
  assert.match(root, /<a href="cues\.html">Fidget Cues<\/a>/);
  assert.ok(existsSync(join(site, "cues.html")), "cues.html is published");
});

test("the root carries a description and an Open Graph image the site publishes", () => {
  const root = published("index.html");
  const description = root.match(/<meta name="description" content="([^"]+)">/);
  assert.ok(description, "the root has a description");
  assert.ok(root.includes(`<meta property="og:description" content="${description[1]}">`), "og:description matches");
  const image = root.match(/<meta property="og:image" content="https:\/\/omesser\.github\.io\/fidget\/([^"]+\.png)">/);
  assert.ok(image, "og:image is an absolute PNG URL on the site");
  assert.ok(existsSync(join(site, image[1])), `${image[1]} is published`);
});

// Each id is a link people share, e.g. https://omesser.github.io/fidget/#features,
// so renaming one breaks those links.
// Packaged Fidgets is the hero's character picker now (#2386), not a section,
// and it keeps the #characters anchor the nav and the gallery link to.
test("every section on the root has its own stable anchor", () => {
  const page = published(PAGE);
  const sections = [...page.matchAll(/<section\b[^>]*>/g)].map((m) => m[0].match(/ id="([^"]*)"/)?.[1]);
  assert.deepEqual(sections, ["features", "play", "harnesses", "twist", "how-it-works",
    "same-moment", "your-own", "faq"]);
  const picker = page.indexOf('<div class="k3-picker" id="characters"');
  assert.ok(picker > page.indexOf("<h1>") && picker < page.indexOf('<section id="features">'),
    "#characters is the hero's picker, above the features");
});

// The asset names carry the version, so each button finds its asset by suffix
// in the Latest release that pages.yml reads at build time.
test("each download button links its asset in the release", () => {
  assert.deepEqual(buttons(published(PAGE)), [
    `${DOWNLOAD}/Fidget_0.1.0_aarch64.dmg`,
    `${DOWNLOAD}/Fidget_0.1.0_x64-setup.exe`,
    `${DOWNLOAD}/Fidget_0.1.0_amd64.AppImage`,
  ]);
});

function pageWith(release) {
  const out = join(scratch, "downloads");
  execFileSync("python3", [SCRIPT, "--out", out, "--release", release], { cwd: ROOT, stdio: "pipe" });
  return readFileSync(join(out, PAGE), "utf8");
}

test("each download button names the release tag above its format", () => {
  assert.deepEqual(lines(published(PAGE)), [
    ["v0.1.0", "Apple Silicon · .dmg"],
    ["v0.1.0", "x86_64 · installer"],
    ["v0.1.0", "x86_64 · AppImage"],
  ]);
});

test("a release without an asset sends only that button to the Latest release page", () => {
  const page = pageWith(releaseFile("no-windows.json", ASSETS.filter((asset) => !asset.endsWith(".exe"))));
  assert.deepEqual(buttons(page), [`${DOWNLOAD}/Fidget_0.1.0_aarch64.dmg`, LATEST,
    `${DOWNLOAD}/Fidget_0.1.0_amd64.AppImage`]);
  assert.deepEqual(lines(page), [["v0.1.0", "Apple Silicon · .dmg"], ["x86_64 · installer"],
    ["v0.1.0", "x86_64 · AppImage"]], "a button that links no asset names no version");
});

test("no release file sends every button to the Latest release page", () => {
  const page = pageWith(join(scratch, "absent.json"));
  assert.deepEqual(buttons(page), [LATEST, LATEST, LATEST]);
  assert.deepEqual(lines(page), [["Apple Silicon · .dmg"], ["x86_64 · installer"], ["x86_64 · AppImage"]],
    "no release, no version");
});

// The OS lead happens in the browser. The generated page must stay the
// default one, with every row the lead script can pick and every note it can
// unhide present but hidden.
test("the static download group keeps three equal buttons and three hidden install lines", () => {
  const page = published(PAGE);
  assert.match(page, /<p class="download-label" id="download-label">Download for<\/p>/,
    "the lead script has no label to name the row it leads with");
  const group = page.match(/<div class="get" id="get"[^>]*>([\s\S]*?)<\/div>/)[1];
  const rows = [...group.matchAll(/data-os="([a-z]+)"/g)].map((m) => m[1]);
  assert.deepEqual(rows, ["macos", "windows", "linux"], "the lead script cannot find its rows in order");
  assert.ok(!page.includes('class="btn primary"') && !page.includes('class="btn quiet"'),
    "a static page led with a row before any OS was known");
  assert.ok(page.includes('<p class="note" data-os-note="macos" hidden>Or install with Homebrew: <span class="cmd">'
    + "<code>brew install --cask omesser/fidget/fidget</code> "
    + '<button type="button" class="copy" data-copy="brew install --cask omesser/fidget/fidget">Copy</button></span></p>'),
    "the macOS brew note lost its command or its Copy button");
  assert.ok(page.includes('<p class="note" data-os-note="linux" hidden>Prefer a .deb? '
    + '<a href="https://github.com/omesser/fidget/releases">Get it from Releases</a>.</p>'),
    "the Linux .deb note is wrong or not hidden");
  assert.ok(page.includes("<p class=\"note\" data-os-note=\"unsupported\" hidden>There's no build for your machine yet. "
    + 'You can <a href="https://github.com/omesser/fidget#get-it">run it from source</a>.</p>'),
    "the run-from-source note is wrong or not hidden");
});

test("the OS lead runs as a second plain script with no network calls", () => {
  const page = published(PAGE);
  // The look script heads <head>; these are the body's plain scripts.
  const blocks = page.slice(page.indexOf("<body>")).match(/<script>\n[\s\S]*?<\/script>/g) ?? [];
  assert.equal(blocks.length, 2);
  assert.ok(blocks[1].includes("download-label"), "the OS lead is not the second script");
  assert.ok(!blocks[1].includes("fetch(") && !blocks[1].includes("XMLHttpRequest"),
    "the OS lead reached the network");
});

test("a README that stops advertising Homebrew empties the install line", () => {
  const readme = join(scratch, "README.md");
  const out = join(scratch, "no-brew");
  writeFileSync(readme, readFileSync(join(ROOT, "README.md"), "utf8")
    .replace("brew install --cask omesser/fidget/fidget", ""));
  execFileSync("python3", [SCRIPT, "--readme", readme, "--out", out], { cwd: ROOT, stdio: "pipe" });
  const page = readFileSync(join(out, PAGE), "utf8");
  assert.ok(page.includes('<p class="note" data-os-note="macos" hidden></p>'),
    "the empty Homebrew note did not stay empty and hidden");
  assert.ok(!page.includes("Or install with Homebrew"),
    "the page claimed a Homebrew line the README does not make");
});

test("the How it works section is a two-lane picture from the README", () => {
  const page = published(PAGE);
  const section = page.match(/<section id="how-it-works">([\s\S]*?)<\/section>/)?.[1];
  assert.ok(section, "the page has no How it works section");
  assert.match(section, /<h2>How it works<\/h2>/);
  assert.match(section, /Fidget is a pet first\./);
  assert.ok(section.includes("<svg"), "the picture is not inline SVG");
  assert.ok(!/mermaid/i.test(section), "the section shipped mermaid");
  assert.ok(!/<script[^>]*(src="[^"]*mermaid|class="[^"]*mermaid)/i.test(page),
    "the page loaded a mermaid script");

  const always = section.match(/<svg[^>]*data-lane="always"[^>]*>[\s\S]*?<\/svg>/)?.[0];
  const director = section.match(/<svg[^>]*data-lane="director"[^>]*>[\s\S]*?<\/svg>/)?.[0];
  assert.ok(always, "lane 1 is not its own svg");
  assert.ok(director, "lane 2 is not its own svg");
  assert.ok(always.includes(">Frame loop</") && always.includes(">You</") && always.includes(">Your fidget</"),
    "lane 1 svg lost a name");
  assert.ok(director.includes(">Personality</") && director.includes(">Instance Prompt</")
    && director.includes(">Window titles</") && director.includes(">Director</")
    && director.includes(">ACP</") && director.includes(">MCP</"),
    "lane 2 svg lost a name");
  assert.ok(director.includes(">Your fidget</"),
    "lane 2 svg lost the sink the outputs land on");

  const sheets = section.match(/<dl class="how-sheet">([\s\S]*?)<\/dl>/g) ?? [];
  assert.equal(sheets.length, 2, "the section's captions are not two per-lane sheets");
  assert.ok(sheets[0].includes("Walking, falling, landing, and perching") && sheets[0].includes("Poke, throw, drag, and summon."),
    "lane 1's captions left the page");
  assert.ok(sheets[1].includes("Who the character is, in a plain-text file.") && sheets[1].includes("Your own instructions, added on top.")
    && sheets[1].includes("Only if you allow it. Never pixels.") && sheets[1].includes("Wakes up every so often")
    && sheets[1].includes("Nap, prowl, patrol, and so on.") && sheets[1].includes("A line")
    && sheets[1].includes("Fidget attaches to your agent over ACP on stdio") && sheets[1].includes("Your agent calls back into Fidget over MCP")
    && sheets[1].includes("Your agent"),
    "lane 2's captions left the page");

  const withoutSheets = section.replace(/<dl[\s\S]*?<\/dl>/g, "");
  const bareAlways = withoutSheets.match(/<svg[^>]*data-lane="always"[^>]*>[\s\S]*?<\/svg>/)?.[0];
  assert.ok(bareAlways?.includes(">Frame loop</"),
    "lane names were only in the caption sheet");

  assert.match(section, /data-lane="always"/);
  assert.match(section, /data-lane="director"/);
  assert.match(section, /data-light="frame"/);
  assert.match(section, /data-light="director"/);
  assert.match(section, /data-light="behavior"/);
  assert.ok(!/class="[^"]*how-motion/.test(page) && !/class="[^"]*how-lit-/.test(page),
    "the published page armed the light-up classes");
  assert.ok(section.includes('aria-label="Always on. No AI needed. Frame loop, You, Your fidget"')
    && section.includes('>Your fidget</') && !section.includes('<dt>Your fidget</dt>'),
    "the picture or its label lost Your fidget, or the sheet kept an empty term");
  const directorLabel = director.match(/aria-label="([^"]*)"/)?.[1] ?? "";
  assert.ok(directorLabel.startsWith("Optional: the Director.") && directorLabel.endsWith("ACP, MCP, Your fidget"),
    "lane 2's spoken label does not match its drawn picture");
  const labels = [...section.matchAll(/aria-label="([^"]*)"/g)].map((match) => match[1]);
  assert.ok(labels.every((label) => !label.includes(".:")),
    "a lane label reads a period straight into a colon");

  // The look script heads <head>; these are the body's plain scripts.
  const blocks = page.slice(page.indexOf("<body>")).match(/<script>\n[\s\S]*?<\/script>/g) ?? [];
  assert.equal(blocks.length, 2);
  assert.ok(blocks[0].includes("IntersectionObserver"), "the observer is not in the first script");
  assert.match(blocks[0], /if \(how && !still\)/);
  assert.match(blocks[0], /\[[^\]]*"frame"[^\]]*"director"[^\]]*"behavior"[^\]]*\]/);
  assert.ok(!blocks[0].includes("fetch(") && !blocks[1].includes("fetch("),
    "a How it works script reached the network");

  assert.match(section, /<a href="design\.html">The full design →<\/a>/);
  assert.match(section, /<p class="how-wake-lead">Here's a made-up example of what the Director sees on its first wake and on a later one:<\/p>\s*<pre[^>]*>/);
  assert.match(section, /<pre[^>]*>[\s\S]*Opening wake/);
  assert.match(section, /<dl class="how-sheet">[\s\S]*?<\/dl>/);
});

// The FAQ is the README's own `## FAQ`: each `### Question?` and the answer
// under it, so the site and the README never drift.
function readmeQuestions(readme) {
  const faq = readme.split(/^## FAQ$/m)[1]?.split(/^## /m)[0] ?? "";
  return [...faq.matchAll(/^### (.+)$/gm)].map((match) => match[1].trim());
}

test("the Questions section is the README FAQ as details rows just above the footer", () => {
  const page = published(PAGE);
  const questions = readmeQuestions(readFileSync(join(ROOT, "README.md"), "utf8"));
  assert.ok(questions.length >= 5 && questions.length <= 10, `the README FAQ asks ${questions.length} questions`);

  const section = page.match(/<section id="faq">([\s\S]*?)<\/section>/)?.[1];
  assert.ok(section, "the page has no section with id faq");
  assert.match(section, /<h2>Questions<\/h2>/);
  const rows = [...section.matchAll(/<details>\s*<summary>([^<]+)<\/summary>([\s\S]*?)<\/details>/g)];
  assert.deepEqual(rows.map((row) => row[1]), questions, "the rows are not the README questions in order");
  assert.ok(rows.every((row) => /<p>[^<]/.test(row[2])), "a question rendered with no answer");
  assert.ok(!section.includes("<script"), "the Questions section needs a script");
  assert.ok(section.includes('href="https://github.com/omesser/fidget#computer-use"'),
    "the screen answer lost its Computer Use link");
  assert.ok(section.includes('href="https://github.com/omesser/fidget#get-it"'),
    "the install answer lost its Get it link");

  const after = page.slice(page.indexOf('<section id="faq">'));
  assert.ok(after.indexOf("</section>") < after.indexOf("<footer>")
    && !after.slice(after.indexOf("</section>") + 1, after.indexOf("<footer>")).includes("<section"),
    "the Questions section is not the last one before the footer");
});

test("a README with no FAQ fails the build", () => {
  const readme = join(scratch, "README.md");
  const out = join(scratch, "no-faq");
  writeFileSync(readme, readFileSync(join(ROOT, "README.md"), "utf8").replace("## FAQ", "## Asked Often"));
  assert.throws(
    () => execFileSync("python3", [SCRIPT, "--readme", readme, "--out", out], { cwd: ROOT, stdio: "pipe" }),
    (error) => /FAQ/.test(error.stderr.toString()),
  );
});

test("every published page carries the site header with a link home", () => {
  const pages = readdirSync(site).filter((name) => name.endsWith(".html"));
  assert.ok(pages.length > 1, `the site published ${pages.length} page`);
  for (const name of pages) {
    const page = published(name);
    assert.equal(page.match(/<header class="site-nav">/g)?.length, 1, `${name} lacks the one site header`);
    assert.ok(page.includes('<a class="site-brand" href="./">'), `${name} has no link home`);
  }
});

// GoatCounter counts visits to every page, the landing page included.
const COUNTER = '<script data-goatcounter="https://fidget.goatcounter.com/count" async src="//gc.zgo.at/count.js"></script>';

test("every published page carries the visit counter once, just before </head>", () => {
  const pages = readdirSync(site).filter((name) => name.endsWith(".html"));
  assert.ok(pages.includes(PAGE), "the landing page is published");
  for (const name of pages) {
    const page = published(name);
    // COUNTER is the literal GoatCounter tag being looked for, not markup built here.
    // nosemgrep: javascript.lang.security.audit.unknown-value-with-script-tag.unknown-value-with-script-tag
    assert.equal(page.split(COUNTER).length - 1, 1, `${name} lacks the one visit counter`);
    // nosemgrep: javascript.lang.security.audit.unknown-value-with-script-tag.unknown-value-with-script-tag
    assert.ok(page.includes(`${COUNTER}\n</head>`), `${name} has the counter outside its <head>`);
  }
});

const PUBLISHED_PAGES = [
  "index.html", "characters.html", "expression.html", "design.html",
  "cues.html", "bubble.html", "chat.html", "chat-mockups.html", "window-titles-hint.html",
];

test("all 9 published pages share the inline head init script, site-look assets, nav toggles, and valid single structure", () => {
  const pages = readdirSync(site).filter((name) => name.endsWith(".html")).sort();
  assert.deepEqual(pages, [...PUBLISHED_PAGES].sort(), "the assembled site publishes the 9 expected HTML pages");
  assert.ok(existsSync(join(site, "site-look.css")), "site-look.css is published");
  assert.ok(existsSync(join(site, "site-look.js")), "site-look.js is published");
  for (const name of PUBLISHED_PAGES) {
    const page = published(name);
    const structure = page.replace(/<!--[\s\S]*?-->/g, "").replace(/<(script|style)\b[^>]*>[\s\S]*?<\/\1>/gi, "");
    assert.equal(structure.match(/<html\b/gi)?.length, 1, `${name}: expected one <html>`);
    assert.equal(structure.match(/<head\b/gi)?.length, 1, `${name}: expected one <head>`);
    assert.equal(structure.match(/<body\b/gi)?.length, 1, `${name}: expected one <body>`);
    const head = page.slice(page.indexOf("<head"), page.indexOf("</head>"));
    const initAt = head.indexOf("data-fidget-look-init");
    assert.ok(initAt > 0, `${name}: missing inline head look init script`);
    const firstStyle = [head.indexOf("<style"), head.indexOf('rel="stylesheet"')].filter((i) => i >= 0);
    assert.ok(firstStyle.length > 0 && initAt < Math.min(...firstStyle),
      `${name}: inline head init script must appear before CSS to avoid FOUC`);
    assert.ok(head.includes('href="site-look.css"'), `${name}: missing site-look.css link`);
    assert.ok(page.includes('src="site-look.js"'), `${name}: missing site-look.js script`);
    assert.equal(page.match(/data-set-era="retro"/g)?.length, 1, `${name}: expected one Retro toggle (no duplicates)`);
    assert.equal(page.match(/data-set-theme="dark"/g)?.length, 1, `${name}: expected one Dark toggle (no duplicates)`);
    if (name !== PAGE) {
      assert.ok(page.includes('class="site-shell"'), `${name}: missing shared desktop shell wrapper`);
    }
  }
});
