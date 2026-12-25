// The holiday site (December): snow on by default with a Let it Snow pill that remembers the choice, reduced motion hides it,
// and only the perched Buddy Bot wears the Santa hat. A tree stands on the Demo window, a tree with
// "Merry Christmas" waits below the footer, and a jingle bell plays the animated Christmas banner once.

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
  '      pressed: button.getAttribute("aria-pressed"), label: button.textContent.trim(), ariaLabel: button.getAttribute("aria-label"),',
  '      pillShown: button.parentElement.getClientRects().length > 0,',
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
  "          const tree = document.querySelector(\".k3-demo .k3-demo-tree\");",
  "          const merry = document.querySelector(\".k3-merry\");",
  "          const controls = [...document.querySelectorAll(\".k3-demo .k3-tb .k3-dots, .k3-demo .k3-tb .k3-caps, .k3-demo .stage\")]",
  "            .filter((el) => el.getClientRects().length > 0);",
  "          const footer = document.querySelector(\"footer\");",
  "          const banner = document.querySelector(\".hero-banner\");",
  "          const bell = document.querySelector(\".k3-bell\");",
  "          const video = document.querySelector(\".k3-banner-video\");",
  "          return {",
  "            banner: document.querySelector('.hero-banner').currentSrc.split('/').pop(),",
  "            bannerLoaded: document.querySelector('.hero-banner').complete && document.querySelector('.hero-banner').naturalWidth > 0,",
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
  "            pillInside: box(button).left >= 0 && box(button).right <= root.clientWidth,",
  "            bellShown: shown(bell),",
  "            bellInNav: bell !== null && document.querySelector(\".site-nav\").contains(bell),",
  "            bellNextToIcon: (() => {",
  "              const icon = document.querySelector(\".site-brand img\");",
  "              if (!bell || !icon) return false;",
  "              const b = box(bell), ic = box(icon);",
  "              return b.left >= ic.right - 1 && b.left - ic.right < 140",
  "                && Math.abs((b.top + b.bottom) / 2 - (ic.top + ic.bottom) / 2) < 12;",
  "            })(),",
  "            bellInside: bell !== null && box(bell).left >= 0 && box(bell).right <= root.clientWidth",
  "              && box(bell).top >= 0 && box(bell).bottom <= box(document.querySelector(\".site-nav\")).bottom + 1,",
  "            brandIcon: document.querySelector(\".site-brand img\").getAttribute(\"src\").split(\"/\").pop(),",
  "            navBg: getComputedStyle(document.querySelector(\".site-nav\")).backgroundImage,",
  "            bellGlow: bell ? getComputedStyle(bell, \"::before\").animationName : null,",
  "            bellLabel: bell?.getAttribute(\"aria-label\") ?? null,",
  "            videos: document.querySelectorAll(\"video\").length,",
  "            videoSrc: video?.getAttribute(\"src\") ?? null,",
  "            video: videoInfo,",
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
  "    let videoInfo = null;",
  '    const step = Number(sessionStorage.getItem("holiday-step") || 0);',
  '    const seen = JSON.parse(sessionStorage.getItem("holiday-seen") || "[]");',
  "    seen.push(snap());",
  "    const video = document.querySelector(\".k3-banner-video\");",
  "    if (location.search.includes(\"bell\") && !sessionStorage.getItem(\"holiday-step\")) {",
  "      const bell = document.querySelector(\".k3-bell\");",
  "      const frames = () => new Promise((done) => setTimeout(done, 100));",
  "      bell.click();",
  "      const video = document.querySelector(\".k3-banner-video\");",
  "      const wrap = video.parentElement;",
  "      const preload = video.preload;",
  "      const src = video.getAttribute(\"src\");",
  "      // Headless Chrome may refuse sound, so start playback directly if needed.",
  "      if (video.paused) await video.play().catch(() => {});",
  "      for (let i = 0; i < 40 && !wrap.classList.contains(\"playing\"); i++) await frames();",
  "      const fadedIn = wrap.classList.contains(\"playing\") && getComputedStyle(video).transitionDuration === \"0.28s\";",
  "      bell.click();",
  "      for (let i = 0; i < 20 && Number(getComputedStyle(video).opacity) > 0; i++) await frames();",
  "      const stoppedEarly = video.paused && !wrap.classList.contains(\"playing\");",
  "      bell.click();",
  "      if (video.paused) await video.play().catch(() => {});",
  "      for (let i = 0; i < 40 && !wrap.classList.contains(\"playing\"); i++) await frames();",
  "      video.dispatchEvent(new Event('ended'));",
  "      for (let i = 0; i < 20 && wrap.classList.contains('playing'); i++) await frames();",
  "      const bellShownAfterEnded = bell.getClientRects().length > 0 && getComputedStyle(bell).visibility !== 'hidden';",
  "      bell.click();",
  "      if (video.paused) await video.play().catch(() => {});",
  "      for (let i = 0; i < 40 && !wrap.classList.contains('playing'); i++) await frames();",
  "      const replayed = wrap.classList.contains('playing');",
  "      document.querySelector(\"[data-set-snow]\").click();",
  "      const stoppedBySnowOff = video.paused && !wrap.classList.contains(\"playing\");",
  "      document.querySelector(\"[data-set-snow]\").click();",
  "      videoInfo = { preload, src, fadedIn, stoppedEarly, stoppedBySnowOff, bellShownAfterEnded, replayed };",
  "      sessionStorage.setItem(\"holiday-video\", JSON.stringify(videoInfo));",
  "    }",
  "    if (step < 2) {",
  "      button.click();",
  '      sessionStorage.setItem("holiday-step", String(step + 1));',
  '      sessionStorage.setItem("holiday-seen", JSON.stringify(seen));',
  "      location.reload();",
  "    } else {",
  '      seen[0].video = JSON.parse(sessionStorage.getItem("holiday-video") || "null");',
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
    "--allow-file-access-from-files", "--autoplay-policy=no-user-gesture-required", "--window-size=1280,800",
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

test("snow starts on, the Let it Snow pill turns it off and on, and each choice survives a reload", { skip: chromeSkip }, async () => {
  const [fresh, off, on] = await visit("no-preference");
  assert.deepEqual([fresh.snow, fresh.shown, fresh.pressed, fresh.stored], ["on", true, "true", null]);
  assert.deepEqual([fresh.label, fresh.ariaLabel], ["❄ Let it Snow", "Let it Snow"]);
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

// The top bar wraps its toggles onto their own row up to 1040px.
for (const era of ["modern", "retro"]) {
  for (const width of [1041, 1040, 961, 960, 901, 800, 360, 320]) {
    test(`in ${era} at ${width}px the Let it Snow pill fits the upper bar without sideways scroll`, { skip: chromeSkip }, async () => {
      const [fresh] = await visit("no-preference", width, `?era=${era}`);
      assert.equal(fresh.pillShown, true);
      assert.equal(fresh.pillInside, true, `the Let it Snow pill is clipped at ${width}px`);
      assert.equal(fresh.scroll, 0, `the page scrolls sideways at ${width}px`);
    });
  }
}

for (const era of ["modern", "retro"]) {
  test(`in ${era}, the sticky bar never covers the Santa hat through its bob`, { skip: chromeSkip }, async () => {
    const [fresh] = await visit("no-preference", 1280, `?era=${era}&hat-gap`);
    assert.ok(fresh.minHatGap >= 0, `the hat starts ${-fresh.minHatGap}px under the bar`);
  });
}

test("the perched hero wears a tilted Santa hat", { skip: chromeSkip }, async () => {
  const [fresh] = await visit("no-preference");
  assert.equal(fresh.hats, 1);
  assert.equal(fresh.hatTilt, "10deg");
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

for (const width of [1280, 390]) {
  test("at " + width + "px the Christmas hero banner loads while the snow is on and the standard one returns when it is off", { skip: chromeSkip }, async () => {
    const [fresh, off, on] = await visit("no-preference", width);
    const size = width > 760 ? "desktop" : "mobile";
    assert.deepEqual([fresh.bannerLoaded, off.bannerLoaded, on.bannerLoaded], [true, true, true]);
    assert.match(fresh.banner, new RegExp("^hero-banner-xmas-" + size + "\\.(webp|jpg)$"));
    assert.match(off.banner, new RegExp("^hero-banner-" + size + "\\.(webp|jpg)$"));
    assert.equal(on.banner, fresh.banner);
  });
}

for (const width of [1280, 390]) {
  test("at " + width + "px the jingle bell loads no video until clicked, then plays the " + (width > 760 ? "desktop" : "mobile") + " banner once", { skip: chromeSkip }, async () => {
    const [fresh] = await visit("no-preference", width, "?bell");
    const size = width > 760 ? "desktop" : "mobile";
    assert.deepEqual([fresh.bellShown, fresh.bellInside, fresh.bellInNav, fresh.bellNextToIcon, fresh.videos, fresh.videoSrc], [true, true, true, true, 0, null]);
    assert.match(fresh.bellLabel, /jingle bells/);
    assert.equal(fresh.video.preload, "none");
    assert.equal(fresh.video.src, "hero-banner-xmas-" + size + ".mp4");
    assert.deepEqual([fresh.video.fadedIn, fresh.video.stoppedEarly, fresh.video.bellShownAfterEnded, fresh.video.replayed, fresh.video.stoppedBySnowOff], [true, true, true, true, true]);
  });
}

test("reduced motion hides the jingle bell", { skip: chromeSkip }, async () => {
  const [fresh] = await visit("reduce", 1280, "?stored-on");
  assert.equal(fresh.bellShown, false);
});

test("turning the snow off hides the jingle bell", { skip: chromeSkip }, async () => {
  const [, off] = await visit("no-preference");
  assert.equal(off.bellShown, false);
});

for (const [era, theme] of [["modern", "light"], ["modern", "dark"], ["retro", "light"], ["retro", "dark"]]) {
  test("the " + era + " " + theme + " top bar is festive while snow is on and plain when it is off", { skip: chromeSkip }, async () => {
    const [fresh, off, on] = await visit("no-preference", 1280, "?era=" + era + "&theme=" + theme);
    const art = era + "-" + theme;
    assert.match(fresh.navBg, new RegExp("nav-xmas/" + art + "\\.(webp|jpg)"));
    assert.equal(off.navBg, "none");
    assert.match(on.navBg, new RegExp("nav-xmas/" + art + "\\.(webp|jpg)"));
    assert.deepEqual([fresh.brandIcon, off.brandIcon, on.brandIcon], ["fidget-icon-xmas.png", "idle-0.png", "fidget-icon-xmas.png"]);
    assert.equal(fresh.bellGlow, "k3-bell-glow");
  });
}
