// The holiday snow and the perched Buddy Bot's Santa hat (December). Snow is
// on by default, the upper bar's Snow pill turns it off and remembers that
// across a reload, reduced motion hides it, and only the perched hero wears the hat.
// The perched hero also wears a scarf under a tilted hat, a tree stands on the
// Demo window, and a tree with "Merry Christmas" waits below the footer.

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

// First load: report the default, click Snow off, reload. Second load: report
// what survived, click Snow on, reload. Third load: report that.
const probe = [
  "<script>",
  '  if (location.search.includes("stored-on")) localStorage.setItem("fidget.snow", "on");',
  '  window.addEventListener("load", async () => {',
  '    console.log("__PROBE_READY__");',
  "    const root = document.documentElement;",
  '    const snow = document.querySelector(".k3-snow");',
  '    const button = document.querySelector("[data-set-snow]");',
  '    const snap = () => ({ snow: root.dataset.snow, shown: getComputedStyle(snow).display !== "none",',
  '      pressed: button.getAttribute("aria-pressed"), pillShown: button.parentElement.getClientRects().length > 0,',
  '      stored: localStorage.getItem("fidget.snow"),',
  "      pointerEvents: getComputedStyle(snow).pointerEvents, z: getComputedStyle(snow).zIndex,",
  '      hats: document.querySelectorAll(".k3-santa").length,',
  '      hatOnHero: document.querySelector(".k3-perch > #hero-sprite + .k3-santa") !== null,',
  '      hatsInPicker: document.querySelectorAll("#characters .k3-santa").length,',
  '      scroll: root.scrollWidth - root.clientWidth, minHatGap, ...extras() });',
  "    function extras() {",
  "          const box = (el) => el.getBoundingClientRect();",
  "          const shown = (el) => el !== null && el.getClientRects().length > 0 && getComputedStyle(el).visibility !== \"hidden\";",
  "          const hits = (a, b) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;",
  "          const scarf = document.querySelector(\".k3-scarf\");",
  "          const tree = document.querySelector(\".k3-demo .k3-demo-tree\");",
  "          const merry = document.querySelector(\".k3-merry\");",
  "          const controls = [...document.querySelectorAll(\".k3-demo .k3-tb .k3-dots, .k3-demo .k3-tb .k3-caps, .k3-demo .stage\")]",
  "            .filter((el) => el.getClientRects().length > 0);",
  "          const footer = document.querySelector(\"footer\");",
  "          return {",
  "            scarves: document.querySelectorAll(\".k3-scarf\").length,",
  "            scarfOnHero: document.querySelector(\".k3-perch > #hero-sprite ~ .k3-scarf\") !== null,",
  "            scarvesInPicker: document.querySelectorAll(\"#characters .k3-scarf\").length,",
  "            scarfShown: shown(scarf),",
  "            hatTilt: getComputedStyle(document.querySelector(\".k3-santa\")).rotate,",
  "            trees: document.querySelectorAll(\".k3-demo-tree\").length,",
  "            treeShown: shown(tree),",
  "            treeHitsControls: tree !== null && controls.some((el) => hits(box(tree), box(el))),",
  "            treeClearOfMain: tree === null || innerWidth > 760 || box(tree).top >= box(document.querySelector(\".k3-main\")).bottom,",
  "            treeInside: tree !== null && box(tree).left >= 0 && box(tree).right <= root.clientWidth,",
  "            merryShown: shown(merry) && shown(merry.querySelector(\".k3-merry-tree\")) && shown(merry.querySelector(\".k3-merry-text\")),",
  "            merryLabel: merry?.querySelector(\".k3-merry-text\")?.getAttribute(\"aria-label\") ?? null,",
  "            merryBelowFooter: merry !== null && Boolean(footer.compareDocumentPosition(merry) & Node.DOCUMENT_POSITION_FOLLOWING),",
  "            merryInside: merry !== null && [...merry.querySelectorAll(\"svg\")].every((el) => box(el).left >= 0 && box(el).right <= root.clientWidth),",
  "          };",
  "        }",
  // The sit loop bobs the hat, so follow its src for two seconds and keep the
  // smallest gap between the hat's top and the sticky bar's bottom.
  '    const hatGap = () => document.querySelector(".k3-santa").getBoundingClientRect().top',
  '      - document.querySelector(".site-nav").getBoundingClientRect().bottom;',
  '    let minHatGap = hatGap();',
  '    const hero = document.getElementById("hero-sprite");',
  '    new MutationObserver(() => { minHatGap = Math.min(minHatGap, hatGap()); }).observe(hero, { attributeFilter: ["src"] });',
  '    if (location.search.includes("hat-gap")) await new Promise((done) => setTimeout(done, 2000));',
  '    const step = Number(sessionStorage.getItem("holiday-step") || 0);',
  '    const seen = JSON.parse(sessionStorage.getItem("holiday-seen") || "[]");',
  "    seen.push(snap());",
  "    if (step < 2) {",
  "      button.click();",
  '      sessionStorage.setItem("holiday-step", String(step + 1));',
  '      sessionStorage.setItem("holiday-seen", JSON.stringify(seen));',
  "      location.reload();",
  "    } else {",
  '      console.log("__PROBE_RESULT__" + JSON.stringify(seen));',
  "    }",
  "  });",
  "</scr" + "ipt>",
].join("\n");

let site;
before((t) => {
  site = join(tempDir(t, "landing-holiday-"), "_site");
  const built = spawnSync("bash", ["scripts/assemble-site.sh", site, "/dev/null"], { cwd: ROOT, encoding: "utf8" });
  assert.equal(built.status, 0, "assemble-site.sh failed: " + built.stderr);
  writeFileSync(join(site, "probe.html"), readFileSync(join(site, "index.html"), "utf8").replace("<head>", "<head>" + probe));
});

async function visit(motion, width = 1280, query = "") {
  const cdp = launchWithPipe(chromePath, [
    "--headless=new", "--disable-gpu", "--no-sandbox", "--disable-dev-shm-usage", "--mute-audio",
    "--allow-file-access-from-files", "--window-size=1280,800",
  ]);
  try {
    const { sessionId, navigate, blockURLs } = await createPageTarget(cdp);
    await blockURLs(["http://*", "https://*"]);
    await cdp.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: motion }] }, sessionId);
    if (width !== 1280) {
      await cdp.send("Emulation.setDeviceMetricsOverride",
        { width, height: width < 500 ? 844 : 800, deviceScaleFactor: 1, mobile: width < 500 }, sessionId);
    }
    return await captureConsoleLog(cdp, sessionId, "__PROBE_RESULT__", PROBE_MS,
      () => navigate(pathToFileURL(join(site, "probe.html")).href + query));
  } finally {
    await cleanupChrome(cdp);
  }
}

test("snow starts on, the Snow pill turns it off and on, and each choice survives a reload", { skip: chromeSkip }, async () => {
  const [fresh, off, on] = await visit("no-preference");
  assert.deepEqual([fresh.snow, fresh.shown, fresh.pressed, fresh.stored], ["on", true, "true", null]);
  assert.deepEqual([off.snow, off.shown, off.pressed, off.stored], ["off", false, "false", "off"]);
  assert.deepEqual([on.snow, on.shown, on.pressed, on.stored], ["on", true, "true", "on"]);
  assert.equal(fresh.pointerEvents, "none");
  assert.equal(fresh.z, "-1", "snow paints behind the windows");
});

test("reduced motion hides the snow and its pill, whatever was stored", { skip: chromeSkip }, async () => {
  const [fresh] = await visit("reduce", 1280, "?stored-on");
  assert.deepEqual([fresh.snow, fresh.shown, fresh.pillShown], ["off", false, false]);
});

test("the Santa hat sits on the perched hero only, not on the character picker", { skip: chromeSkip }, async () => {
  const [fresh] = await visit("no-preference");
  assert.deepEqual([fresh.hats, fresh.hatOnHero, fresh.hatsInPicker], [1, true, 0]);
});

for (const width of [800, 360, 320]) {
  test(`at ${width}px the Snow pill fits the upper bar without sideways scroll`, { skip: chromeSkip }, async () => {
    const [fresh] = await visit("no-preference", width);
    assert.equal(fresh.pillShown, true);
    assert.equal(fresh.scroll, 0, `the page scrolls sideways at ${width}px`);
  });
}

for (const era of ["modern", "retro"]) {
  test(`in ${era}, the sticky bar never covers the Santa hat through its bob`, { skip: chromeSkip }, async () => {
    const [fresh] = await visit("no-preference", 1280, `?era=${era}&hat-gap`);
    assert.ok(fresh.minHatGap >= 0, `the hat starts ${-fresh.minHatGap}px under the bar`);
  });
}

test("the perched hero wears a scarf under a tilted hat, and the picker has no scarf", { skip: chromeSkip }, async () => {
  const [fresh] = await visit("no-preference");
  assert.deepEqual([fresh.scarves, fresh.scarfOnHero, fresh.scarfShown, fresh.scarvesInPicker], [1, true, true, 0]);
  assert.equal(fresh.hatTilt, "-10deg");
});

for (const width of [1280, 800, 390, 320]) {
  test("at " + width + "px the Demo tree and the bottom tree with Merry Christmas fit without sideways scroll", { skip: chromeSkip }, async () => {
    const [fresh] = await visit("no-preference", width);
    assert.deepEqual([fresh.trees, fresh.treeShown, fresh.treeHitsControls, fresh.treeClearOfMain, fresh.treeInside], [1, true, false, true, true]);
    assert.deepEqual([fresh.merryShown, fresh.merryLabel, fresh.merryBelowFooter, fresh.merryInside],
      [true, "Merry Christmas", true, true]);
    assert.equal(fresh.scroll, 0, "the page scrolls sideways at " + width + "px");
  });
}
