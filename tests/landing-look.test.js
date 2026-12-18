// The landing page's two look toggles (#2386): Retro/Modern and Light/Dark.
// Modern is every visitor's default, the theme follows the OS until chosen,
// a choice survives a reload, and a review link's ?era= is never stored.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { before, test } from "node:test";
import { chromeSkip, chromePath, launchWithPipe, createPageTarget, captureConsoleLog, cleanupChrome } from "./chrome-cdp.js";
import { tempDir } from "./temp-path.js";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
const PROBE_MS = 20000;

// Reads the look on each load. The first load walks all four combinations
// through the toggles, ends on Retro light and reloads; the second reports what
// survived and moves on to a review link; the third reports that link's look.
const probe = `
<script>
  window.addEventListener("load", () => {
    console.log("__PROBE_READY__");
    const root = document.documentElement;
    const look = () => ({ era: root.dataset.era, theme: root.dataset.theme,
      pressed: [...document.querySelectorAll("[data-set-era],[data-set-theme]")]
        .filter((b) => b.getAttribute("aria-pressed") === "true").map((b) => b.dataset.setEra || b.dataset.setTheme),
      stored: [localStorage.getItem("fidget.era"), localStorage.getItem("fidget.theme")] });
    const sections = () => [...document.querySelectorAll("section, #characters")]
      .filter((s) => s.getClientRects().length === 0).map((s) => s.id);
    const click = (attr, value) => document.querySelector("[data-set-" + attr + "='" + value + "']").click();
    const step = sessionStorage.getItem("look-step") || "first";
    if (step === "first") {
      const fresh = look();
      const combos = {};
      for (const era of ["modern", "retro"]) for (const theme of ["light", "dark"]) {
        click("era", era);
        click("theme", theme);
        combos[era + "-" + theme] = { ...look(), win: getComputedStyle(root).getPropertyValue("--win").trim(),
          hidden: sections() };
      }
      click("theme", "light");
      sessionStorage.setItem("look-step", "reload");
      sessionStorage.setItem("look-first", JSON.stringify({ fresh, combos }));
      location.reload();
    } else if (step === "reload") {
      sessionStorage.setItem("look-step", "review");
      sessionStorage.setItem("look-reload", JSON.stringify(look()));
      location.search = "?era=modern";
    } else {
      console.log("__PROBE_RESULT__" + JSON.stringify({ ...JSON.parse(sessionStorage.getItem("look-first")),
        reloaded: JSON.parse(sessionStorage.getItem("look-reload")), review: look() }));
    }
  });
</script>`;

let site;
before((t) => {
  site = join(tempDir(t, "landing-look-"), "_site");
  const built = spawnSync("bash", ["scripts/assemble-site.sh", site, "/dev/null"], { cwd: ROOT, encoding: "utf8" });
  assert.equal(built.status, 0, `assemble-site.sh failed: ${built.stderr}`);
  writeFileSync(join(site, "probe.html"), readFileSync(join(site, "index.html"), "utf8").replace("<head>", `<head>${probe}`));
});

async function visit(scheme) {
  const cdp = launchWithPipe(chromePath, [
    "--headless=new", "--disable-gpu", "--no-sandbox", "--disable-dev-shm-usage", "--mute-audio",
    "--allow-file-access-from-files", "--window-size=1280,800",
  ]);
  try {
    const { sessionId, navigate, blockURLs } = await createPageTarget(cdp);
    await blockURLs(["http://*", "https://*"]);
    await cdp.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: scheme }] }, sessionId);
    return await captureConsoleLog(cdp, sessionId, "__PROBE_RESULT__", PROBE_MS,
      () => navigate(pathToFileURL(join(site, "probe.html")).href));
  } finally {
    await cleanupChrome(cdp);
  }
}

for (const scheme of ["light", "dark"]) {
  test(`a first visit on a ${scheme} OS is Modern ${scheme}, with nothing stored`, { skip: chromeSkip }, async () => {
    const { fresh } = await visit(scheme);
    assert.deepEqual(fresh, { era: "modern", theme: scheme, pressed: ["modern", scheme], stored: [null, null] });
  });
}

test("each of the four looks presses its two toggles, stores them, and hides no section", { skip: chromeSkip }, async () => {
  const { combos } = await visit("light");
  for (const [name, look] of Object.entries(combos)) {
    const [era, theme] = name.split("-");
    assert.deepEqual({ ...look, win: undefined }, { era, theme, pressed: [era, theme], stored: [era, theme], win: undefined,
      hidden: [] }, name);
  }
  assert.equal(new Set(Object.values(combos).map((look) => look.win)).size, 4, "each look paints its own windows");
});

test("a chosen look survives a reload, and a review link's ?era= shows without being stored", { skip: chromeSkip }, async () => {
  const { reloaded, review } = await visit("dark");
  assert.deepEqual(reloaded, { era: "retro", theme: "light", pressed: ["retro", "light"], stored: ["retro", "light"] });
  assert.deepEqual(review, { era: "modern", theme: "light", pressed: ["modern", "light"], stored: ["retro", "light"] });
});

const crossPageProbe = `
<script>
  window.addEventListener("load", () => {
    console.log("__PROBE_READY__");
    const root = document.documentElement;
    const snap = () => ({
      era: root.dataset.era,
      theme: root.dataset.theme,
      win: getComputedStyle(root).getPropertyValue("--win").trim(),
      pressed: [...document.querySelectorAll("[data-set-era],[data-set-theme]")]
        .filter((b) => b.getAttribute("aria-pressed") === "true")
        .map((b) => b.dataset.setEra || b.dataset.setTheme),
    });
    const step = sessionStorage.getItem("cross-step") || "landing";
    if (step === "landing") {
      document.querySelector("[data-set-era='retro']").click();
      document.querySelector("[data-set-theme='dark']").click();
      sessionStorage.setItem("cross-step", "gallery");
      location.href = "probe-characters.html";
    } else {
      const onGallery = snap();
      localStorage.setItem("fidget.era", "modern");
      localStorage.setItem("fidget.theme", "light");
      window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true }));
      const afterPageshow = snap();
      console.log("__PROBE_RESULT__" + JSON.stringify({ onGallery, afterPageshow }));
    }
  });
</script>`;

test("look persists across pages to characters.html and syncs on pageshow bfcache restore", { skip: chromeSkip }, async () => {
  writeFileSync(join(site, "probe-cross-index.html"), readFileSync(join(site, "index.html"), "utf8").replace("<head>", `<head>${crossPageProbe}`));
  writeFileSync(join(site, "probe-characters.html"), readFileSync(join(site, "characters.html"), "utf8").replace("<head>", `<head>${crossPageProbe}`));
  const cdp = launchWithPipe(chromePath, [
    "--headless=new", "--disable-gpu", "--no-sandbox", "--disable-dev-shm-usage", "--mute-audio",
    "--allow-file-access-from-files", "--window-size=1280,800",
  ]);
  try {
    const { sessionId, navigate, blockURLs } = await createPageTarget(cdp);
    await blockURLs(["http://*", "https://*"]);
    const got = await captureConsoleLog(cdp, sessionId, "__PROBE_RESULT__", PROBE_MS,
      () => navigate(pathToFileURL(join(site, "probe-cross-index.html")).href));
    assert.equal(got.onGallery.era, "retro");
    assert.equal(got.onGallery.theme, "dark");
    assert.deepEqual(got.onGallery.pressed, ["retro", "dark"]);
    assert.equal(got.onGallery.win, "#000");
    assert.equal(got.afterPageshow.era, "modern");
    assert.equal(got.afterPageshow.theme, "light");
    assert.deepEqual(got.afterPageshow.pressed, ["modern", "light"]);
  } finally {
    await cleanupChrome(cdp);
  }
});
