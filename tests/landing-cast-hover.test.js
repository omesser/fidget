// The hero's character picker (Packaged Fidgets, #2386) on the assembled
// landing page: the centre character plays a gesture while hovered and a click
// on it opens its gallery section, a click on a neighbour brings it to the
// centre, every option is named, and sprites scale by whole numbers only.
// The gallery offers a pointer only on the tiles a click visibly replays.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { before, test } from "node:test";
import { chromeSkip, chromePath, launchWithPipe, createPageTarget, captureConsoleLog, cleanupChrome } from "./chrome-cdp.js";
import { tempDir } from "./temp-path.js";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
const PROBE_MS = 5000;

// Hovers the centre with a mouse and reads its sprite at once, then leaves and
// reads the first frame it shows that is not its gesture's. Waiting on that
// frame change, not a clock, keeps the read off the resting loop's own timer.
// A neighbour hovered keeps resting. Clicks are read at the window, after the
// picker has handled them, and never navigate the probe away.
const landingProbe = `
<script>
  window.addEventListener("load", async () => {
    console.log("__PROBE_READY__");
    const file = (img) => img.getAttribute("src").split("/").pop();
    const restsAgain = (img) => new Promise((done) => {
      const gesture = JSON.parse(img.dataset.gestureFrames);
      const seen = new MutationObserver(() => {
        if (gesture.includes(img.getAttribute("src"))) return;
        seen.disconnect();
        done(file(img));
      });
      seen.observe(img, { attributes: true, attributeFilter: ["src"] });
    });
    const clicks = [];
    addEventListener("click", (e) => {
      const link = e.target.closest("a");
      clicks.push({ href: link && link.getAttribute("href"), follows: !e.defaultPrevented });
      e.preventDefault();
    });
    const listbox = document.querySelector("#characters [role=listbox]");
    const options = [...listbox.querySelectorAll("[role=option]")];
    const centre = () => listbox.querySelector("[aria-selected=true]");
    const first = { active: listbox.getAttribute("aria-activedescendant"), centre: centre().id,
      names: options.map((o) => o.textContent.trim()),
      links: options.map((o) => ({ id: o.id, href: o.querySelector("a").getAttribute("href") })) };
    const hover = async (option) => {
      const card = option.querySelector("a.card");
      const img = card.querySelector("img");
      const rest = [...JSON.parse(img.dataset.frames), ...JSON.parse(img.dataset.walkFrames)];
      const resting = rest.includes(img.getAttribute("src"));
      card.dispatchEvent(new PointerEvent("pointerenter", { pointerType: "mouse" }));
      const hovered = file(img);
      const gestured = JSON.parse(img.dataset.gestureFrames).includes(img.getAttribute("src"));
      const after = gestured ? restsAgain(img) : Promise.resolve(file(img));
      card.dispatchEvent(new PointerEvent("pointerleave", { pointerType: "mouse" }));
      return { resting, hovered, after: await after };
    };
    const hovers = {};
    for (const option of options) {
      option.querySelector("a.card").click();
      const centred = centre() === option;
      hovers[option.textContent.trim()] = { centred, ...(await hover(option)) };
    }
    const neighbour = options[1];
    options[0].querySelector("a.card").click();
    const neighbourHover = await hover(neighbour);
    clicks.length = 0;
    neighbour.querySelector("a.card").click();
    const afterNeighbour = { centre: centre().id, click: clicks.at(-1) };
    neighbour.querySelector("a.card").click();
    const afterCentre = { centre: centre().id, click: clicks.at(-1) };
    console.log("__PROBE_RESULT__" + JSON.stringify({ first, hovers, neighbourHover, afterNeighbour, afterCentre }));
  });
</script>`;

const galleryProbe = `
<script>
  window.addEventListener("load", () => {
    console.log("__PROBE_READY__");
    const cursors = (selector) => [...new Set([...document.querySelectorAll(selector)]
      .map((stage) => getComputedStyle(stage).cursor))];
    const back = document.querySelector(".controls > a");
    console.log("__PROBE_RESULT__" + JSON.stringify({
      ids: [...document.querySelectorAll("section.character")].map((s) => s.id),
      target: document.querySelector("section.character:target")?.id ?? null,
      once: cursors(".tile:not(.missing) .stage.once"),
      looping: cursors(".tile:not(.missing) .stage:not(.once)"),
      back: back && { href: back.getAttribute("href"), first: back === back.parentElement.firstElementChild },
    }));
  });
</script>`;

// Steps the picker through every character with its Next button and reads, at
// each step, every visible sprite's drawn size against its declared size, and
// the stage's height.
const scaleProbe = `
<script>
  window.addEventListener("load", async () => {
    console.log("__PROBE_READY__");
    const picker = document.getElementById("characters");
    const stage = picker.querySelector("[role=listbox]");
    const options = [...stage.querySelectorAll("[role=option]")];
    const steps = [];
    for (let i = 0; i < options.length; i++) {
      // End the slide and fade instead of timing them: a slow runner outlasts any wait.
      for (const transition of stage.getAnimations({ subtree: true })) transition.finish();
      const sprites = options.map((o) => {
        const img = o.querySelector("img");
        const box = img.getBoundingClientRect();
        const scale = Number(o.dataset.scale || 1);
        const artW = Number(o.dataset.w) / scale;
        const artH = Number(o.dataset.h) / scale;
        const fh = Number(o.dataset.face.split(",")[3]);
        return { id: o.id, pos: o.dataset.pos, centre: o.getAttribute("aria-selected") === "true",
          opacity: Number(getComputedStyle(o).opacity),
          shown: getComputedStyle(o).opacity !== "0" && box.right > 0 && box.left < innerWidth,
          pixel: o.dataset.pixel === "1",
          artKw: box.width / artW, artKh: box.height / artH,
          faceH: fh * (box.height / Number(o.dataset.h)) };
      }).filter((s) => s.shown);
      steps.push({ stage: stage.getBoundingClientRect().height, sprites });
      picker.querySelector("button.next").click();
    }
    const centreCard = stage.querySelector('[aria-selected="true"] a.card');
    const highlight = {
      before: getComputedStyle(centreCard, "::before").opacity,
      after: getComputedStyle(centreCard, "::after").opacity,
    };
    document.documentElement.dataset.theme = "dark";
    const darkFilters = {
      stage: getComputedStyle(stage.querySelector("img")).filter,
      perch: getComputedStyle(document.querySelector(".k3-perch img")).filter,
    };
    console.log("__PROBE_RESULT__" + JSON.stringify({
      steps, highlight, darkFilters,
      scroll: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    }));
  });
</script>`;

// Every frame Rubber Duck's option shows from the first, until a whole resting
// sequence and the first frame of the next have played.
const restProbe = `
<script>
  const shown = [];
  let played;
  const all = new Promise((done) => { played = done; });
  new MutationObserver(() => {
    const img = document.querySelector("#pick-rubber-duck img");
    const src = img && img.getAttribute("src").split("/").pop();
    if (src && src !== shown.at(-1)) shown.push(src);
    if (shown.length === 38) played();
  }).observe(document.documentElement, { subtree: true, childList: true, attributes: true, attributeFilter: ["src"] });
  window.addEventListener("load", async () => {
    console.log("__PROBE_READY__");
    await all;
    console.log("__PROBE_RESULT__" + JSON.stringify(shown));
  });
</script>`;

// The picker as it first sets up, and the centre's gesture once the listbox
// takes keyboard focus and again after an arrow moves the centre.
const startProbe = `
<script>
  window.addEventListener("load", async () => {
    console.log("__PROBE_READY__");
    const listbox = document.querySelector("#characters [role=listbox]");
    const centre = () => listbox.querySelector("[aria-selected=true]");
    const gesturing = () => {
      const img = centre().querySelector("img");
      return JSON.parse(img.dataset.gestureFrames).includes(img.getAttribute("src"));
    };
    const start = { active: listbox.getAttribute("aria-activedescendant"), centre: centre()?.id ?? null };
    listbox.focus();
    const focused = { centre: centre().id, gesturing: gesturing() };
    listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    const moved = { centre: centre().id, gesturing: gesturing() };
    window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true }));
    const afterPageshow = centre().id;
    console.log("__PROBE_RESULT__" + JSON.stringify({ start, focused, moved, afterPageshow }));
  });
</script>`;

let site;
before((t) => {
  site = join(tempDir(t, "landing-cast-hover-"), "_site");
  const built = spawnSync("bash", ["scripts/assemble-site.sh", site, "/dev/null"], { cwd: ROOT, encoding: "utf8" });
  assert.equal(built.status, 0, `assemble-site.sh failed: ${built.stderr}`);
  for (const [page, probe, name] of [["index.html", landingProbe, "probe-index.html"],
    ["characters.html", galleryProbe, "probe-characters.html"], ["index.html", scaleProbe, "probe-scale.html"],
    ["index.html", restProbe, "probe-rest.html"], ["index.html", startProbe, "probe-start.html"]]) {
    writeFileSync(join(site, name), readFileSync(join(site, page), "utf8").replace("<head>", `<head>${probe}`));
  }
});

async function probe(url, width = 1280, height = 800) {
  const cdp = launchWithPipe(chromePath, [
    "--headless=new", "--disable-gpu", "--no-sandbox", "--disable-dev-shm-usage", "--mute-audio",
    "--allow-file-access-from-files", `--window-size=${width},${height}`,
  ]);
  try {
    const { sessionId, navigate, blockURLs } = await createPageTarget(cdp);
    await blockURLs(["http://*", "https://*"]);
    // A headless window is no narrower than 500px, so a phone is emulated.
    if (width < 500) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: true }, sessionId);
    }
    return await captureConsoleLog(cdp, sessionId, "__PROBE_RESULT__", PROBE_MS * 4, () => navigate(url));
  } finally {
    await cleanupChrome(cdp);
  }
}

test("the picker starts on Buddy Bot and names every option, one per gallery section", { skip: chromeSkip }, async () => {
  const { first } = await probe(pathToFileURL(join(site, "probe-index.html")).href);
  const gallery = await probe(pathToFileURL(join(site, "probe-characters.html")).href);
  assert.equal(first.active, "pick-buddy-bot");
  assert.equal(first.centre, "pick-buddy-bot");
  assert.equal(first.names.length, gallery.ids.length, "an option per gallery section");
  assert.ok(first.names.every((name) => name.length > 0), `every option has a name: ${JSON.stringify(first.names)}`);
  assert.equal(first.links.length, 11);
  for (const { id, href } of first.links) {
    const section = id.replace(/^pick-/, "");
    assert.equal(href, `characters.html#${section}`, `${id} links ${href}`);
    assert.ok(gallery.ids.includes(section), `${id} links #${section}, which the gallery lacks`);
  }
});

for (const sel of ["abc", "1.5"]) {
  test(`a review link with ?sel=${sel} starts the picker on Buddy Bot`, { skip: chromeSkip }, async () => {
    const { start } = await probe(pathToFileURL(join(site, "probe-start.html")).href + `?sel=${sel}`);
    assert.deepEqual(start, { active: "pick-buddy-bot", centre: "pick-buddy-bot" });
  });
}

test("keyboard focus on the picker plays the centre's gesture, and an arrow moves it to the new centre", { skip: chromeSkip }, async () => {
  const { start, focused, moved, afterPageshow } = await probe(pathToFileURL(join(site, "probe-start.html")).href + "?sel=2");
  assert.equal(start.centre, "pick-bmo");
  assert.deepEqual(focused, { centre: "pick-bmo", gesturing: true });
  assert.notEqual(moved.centre, focused.centre);
  assert.equal(moved.gesturing, true, `${moved.centre} rests after the arrow`);
  assert.equal(afterPageshow, moved.centre, "an explicit ?sel= keeps its selection on pageshow");
});

test("pageshow bfcache restore resets the picker to Buddy Bot when no ?sel= is present", { skip: chromeSkip }, async () => {
  const { moved, afterPageshow } = await probe(pathToFileURL(join(site, "probe-start.html")).href);
  assert.notEqual(moved.centre, "pick-buddy-bot");
  assert.equal(afterPageshow, "pick-buddy-bot");
});

test("the centre character plays its gesture while hovered and rests again after; a neighbour keeps resting", { skip: chromeSkip }, async () => {
  const { hovers, neighbourHover } = await probe(pathToFileURL(join(site, "probe-index.html")).href);
  for (const [name, hover] of Object.entries(hovers)) {
    assert.equal(hover.centred, true, `a click on ${name} brought it to the centre`);
    assert.equal(hover.after, "idle-0.png", `${name} did not rest on the first frame of its idle loop`);
  }
  assert.deepEqual(hovers["Rubber Duck"], { centred: true, resting: true, hovered: "wave-0.png", after: "idle-0.png" });
  assert.deepEqual(hovers.BMO, { centred: true, resting: true, hovered: "react-0.png", after: "idle-0.png" });
  assert.equal(hovers["Black Mage"].hovered, "react-0.png", "a greet that plays react, then talk, starts on react");
  assert.equal(neighbourHover.resting, true);
  assert.notEqual(neighbourHover.hovered, "wave-0.png", "a neighbour played its gesture");
  assert.notEqual(neighbourHover.hovered, "react-0.png", "a neighbour played its gesture");
});

test("a click on a neighbour centres it; a click on the centre opens its gallery section", { skip: chromeSkip }, async () => {
  const { afterNeighbour, afterCentre } = await probe(pathToFileURL(join(site, "probe-index.html")).href);
  const gallery = await probe(pathToFileURL(join(site, "probe-characters.html")).href);
  const id = afterNeighbour.centre.replace(/^pick-/, "");
  assert.equal(afterNeighbour.click.follows, false, "a neighbour's click navigated");
  assert.deepEqual(afterCentre, { centre: afterNeighbour.centre, click: { href: `characters.html#${id}`, follows: true } });
  assert.ok(gallery.ids.includes(id), `the centre links #${id}, which the gallery lacks`);
});

test("the gallery lands a deep link on its section, returns to the cast, and points only at once tiles", { skip: chromeSkip }, async () => {
  const gallery = await probe(pathToFileURL(join(site, "probe-characters.html")).href + "#rubber-duck");
  assert.equal(gallery.target, "rubber-duck");
  assert.deepEqual(gallery.back, { href: "./#characters", first: true });
  assert.deepEqual(gallery.once, ["pointer"]);
  assert.deepEqual(gallery.looping, ["auto"]);
});

// ADR-0006: pixel-art sprites scale by whole numbers of their art pixels;
// smooth sprites target ~64px side faces and ~76px centre face. Desktop fits
// 5 characters across the shelf (outer two at 85% opacity), with Option C
// centre highlight and no dark-theme white outline.
for (const [label, width, height] of [["a 1440px desktop", 1440, 900], ["a 390px phone", 390, 844], ["a 360px phone", 360, 800]]) {
  test(`on ${label}, the shelf keeps one height, whole-number pixel scales, and no dark outline`, { skip: chromeSkip }, async () => {
    const { steps, highlight, darkFilters, scroll } = await probe(pathToFileURL(join(site, "probe-scale.html")).href, width, height);
    assert.equal(scroll, 0, "the picker scrolls the page sideways");
    assert.equal(new Set(steps.map((s) => Math.round(s.stage))).size, 1, `the stage height changed: ${steps.map((s) => s.stage)}`);
    assert.deepEqual(highlight, { before: "1", after: "1" }, "Option C floor glow and accent bar are visible");
    assert.deepEqual(darkFilters, { stage: "none", perch: "none" }, "dark mode adds no white drop-shadow");
    for (const { sprites } of steps) {
      const centre = sprites.filter((s) => s.centre);
      assert.equal(centre.length, 1, "one centre");
      for (const s of sprites) {
        if (s.pixel) {
          assert.ok(Math.abs(s.artKw - Math.round(s.artKw)) < 0.02 && Math.abs(s.artKh - s.artKw) < 0.02,
            `pixel sprite ${s.id} is drawn ${s.artKw}×${s.artKh} art px`);
        } else {
          const target = s.centre ? 76 : 64;
          assert.ok(Math.abs(s.faceH - target) <= 2, `${s.id} face is ${s.faceH}px (target ${target}px)`);
        }
        if (s.pos === "2" || s.pos === "-2") {
          assert.ok(Math.abs(s.opacity - 0.85) < 0.01, `outer sprite ${s.id} opacity is ${s.opacity}`);
        }
      }
      if (width < 500) assert.ok(sprites.length >= 1 && sprites.length <= 3, `phone shows ${sprites.length} sprites`);
      else assert.equal(sprites.length, 5, "a 1440px desktop shows 5 characters across the shelf");
    }
  });
}

test("a resting option plays idle, idle, walk, walk, idle, then starts over", { skip: chromeSkip }, async () => {
  const shown = await probe(pathToFileURL(join(site, "probe-rest.html")).href);
  const idle = ["idle-0.png", "idle-1.png", "idle-2.png", "idle-3.png", "idle-4.png", "idle-5.png", "idle-6.png"];
  const walk = ["walk-0.png", "walk-1.png", "walk-2.png", "walk-3.png", "walk-4.png", "walk-5.png", "walk-6.png", "walk-7.png"];
  assert.deepEqual(shown.slice(0, 38), [...idle, ...idle, ...walk, ...walk, ...idle, "idle-0.png"]);
});
