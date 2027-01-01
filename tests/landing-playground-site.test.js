// The published landing page, assembled the way the Pages job builds `_site/`,
// played in headless Chrome. A throw, a perch, reduced motion, and the picker
// are paint, so a script stand-in cannot see them.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { before, test } from "node:test";
import { chromeSkip, chromePath, launchWithPipe, createPageTarget, captureConsoleLog, cleanupChrome } from "./chrome-cdp.js";
import { tempDir } from "./temp-path.js";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
const PROBE_MS = 30000;

// The page character is hidden, so the desk keeps its Character the whole run.
// tests/landing-walker-site.test.js plays the handover.
const helpers = `
  localStorage.setItem("fidget.hidden", "1");
  const errors = [];
  window.addEventListener("error", (e) => errors.push(e.message));
  const frame = () => new Promise(requestAnimationFrame);
  // The page stamps each drag sample with performance.now() as its handler runs,
  // and a release reads only the last velocityWindowMs (60 ms) of them. Moves
  // the test spaces by frames, or a batched touch flick the browser delivers
  // late, can stretch past that on a busy runner, and the throw lands as a drop.
  // While a throw is under way, that clock moves only with the drag: 10 ms per
  // pointermove or pointerup, until the pointerup has been handled.
  const realNow = performance.now.bind(performance);
  let dragNow = null;
  performance.now = () => dragNow ?? realNow();
  const paceThrow = () => { dragNow = realNow(); };
  const advanceDrag = () => { if (dragNow !== null) dragNow += 10; };
  addEventListener("pointermove", advanceDrag, true);
  addEventListener("pointerup", advanceDrag, true);
  addEventListener("pointerup", () => { dragNow = null; });
  const cueIn = (layer, name) => new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("no " + name + " cue")), 3000);
    new MutationObserver((_, observer) => {
      const cue = layer.querySelector(name);
      if (!cue) return;
      observer.disconnect();
      clearTimeout(timer);
      resolve(cue);
    }).observe(layer, { childList: true, subtree: true });
  });
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const until = async (what, check, ms) => {
    const end = performance.now() + ms;
    while (!check()) {
      if (performance.now() > end) throw new Error("timed out waiting for " + what);
      await frame();
    }
  };
  // Resolves with the first attribute write under target, or 0 after ms.
  const written = (target, ms) => new Promise((resolve) => {
    const timer = setTimeout(() => resolve(0), ms);
    new MutationObserver((records, observer) => {
      observer.disconnect();
      clearTimeout(timer);
      resolve(records.length);
    }).observe(target, { attributes: true, subtree: true });
  });
  const castLoops = () => Object.values(JSON.parse(document.getElementById("play-data").textContent).cast)
    .find((one) => one.name === document.querySelector("#play-sprite img").alt).loops;
  const playing = (name) => castLoops()[name].frames.includes(document.querySelector("#play-sprite img").getAttribute("src"));
  // A busy browser can batch visibility reports, oldest first. Put a stale report
  // before each one, as when the test scrolls to the desk before the browser
  // delivers its initial out-of-view report.
  let batchedReports = 0;
  const NativeIntersectionObserver = window.IntersectionObserver;
  window.IntersectionObserver = class extends NativeIntersectionObserver {
    constructor(deliver, options) {
      super(!new Error().stack.includes("/playground.js") ? deliver : (entries, observer) => {
        batchedReports++;
        deliver([
          { target: entries[0].target, isIntersecting: !entries[0].isIntersecting },
          ...entries,
        ], observer);
      }, options);
    }
  };
  const log = console.log;
  console.log = function (message, ...rest) {
    const prefix = "__PROBE_RESULT__";
    if (typeof message === "string" && message.startsWith(prefix)) {
      message = prefix + JSON.stringify({ ...JSON.parse(message.slice(prefix.length)), batchedReports });
    }
    return log.call(this, message, ...rest);
  };
  const pointer = (target, type, x, y) => target.dispatchEvent(new PointerEvent(type, {
    bubbles: true, button: 0, pointerId: 1, pointerType: "mouse", isPrimary: true, clientX: x, clientY: y,
  }));
`;

const probe = `
<script>${helpers}
  window.addEventListener("load", async () => {
    console.log("__PROBE_READY__");
    try {
      await frame(); await frame();
      const desk = document.getElementById("play-desk");
      const sprite = document.getElementById("play-sprite");
      const layer = document.getElementById("play-cues");
      if (desk.hidden) {
        console.log("__PROBE_RESULT__" + JSON.stringify({ errors, tiles: !document.getElementById("play-tiles").hidden,
          picker: document.getElementById("play-picker").getClientRects().length > 0 }));
        return;
      }
      desk.scrollIntoView({ block: "center" });
      await frame(); await frame();
      const inner = () => { const box = desk.getBoundingClientRect(); return { x: box.left + desk.clientLeft, y: box.top + desk.clientTop }; };
      const feetY = () => sprite.getBoundingClientRect().bottom - inner().y;
      let x, y;
      const fire = (type) => pointer(sprite, type, x, y);
      const press = () => { const box = sprite.getBoundingClientRect(); x = box.left + box.width / 2; y = box.top + box.height / 2; fire("pointerdown"); };

      press();
      paceThrow();
      for (const [dx, dy] of [[-10, 0], [-40, 0], [-40, 0], [-40, 0]]) { x += dx; y += dy; fire("pointermove"); }
      const hard = cueIn(layer, ".cue-puff.hard");
      fire("pointerup");
      await hard;
      const thrown = { feetY: feetY(), floor: desk.clientHeight };

      await until("the end of land", () => !playing("land"), 1000);
      const win = document.querySelector('[data-win="light"]').getBoundingClientRect();
      const windowTop = win.top - inner().y;
      press();
      const box = sprite.getBoundingClientRect();
      const goal = { x: win.left + win.width / 2, y: win.top - 40 - box.height / 2 };
      const start = { x, y };
      for (let i = 1; i <= 10; i++) { await frame(); x = start.x + (goal.x - start.x) * i / 10; y = start.y + (goal.y - start.y) * i / 10; fire("pointermove"); }
      // A pointer still past velocityWindowMs lets go with no speed: a drop, not a throw.
      await wait(200);
      const soft = cueIn(layer, ".cue-puff:not(.hard)");
      fire("pointerup");
      await soft;
      const dropped = { feetY: feetY(), windowTop };

      const repaints = async (ms) => {
        let count = 0;
        const observer = new MutationObserver((records) => { count += records.length; });
        observer.observe(sprite, { attributes: true, subtree: true });
        await new Promise((resolve) => setTimeout(resolve, ms));
        observer.disconnect();
        return count;
      };
      window.scrollTo(0, 0);
      await frame(); await frame();
      const before = feetY();
      // Waits for something that must not happen: a repaint out of view.
      const offscreen = await repaints(1000);
      desk.scrollIntoView({ block: "center" });
      const back = await written(sprite, 1000);
      const paused = { offscreen, back, moved: Math.abs(feetY() - before) };
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors, tiles: false, thrown, dropped, paused }));
    } catch (err) {
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors: [...errors, String(err)] }));
    }
  });
</script>`;

const gestures = `
<script>${helpers}
  window.addEventListener("load", async () => {
    console.log("__PROBE_READY__");
    try {
      const desk = document.getElementById("play-desk");
      const sprite = document.getElementById("play-sprite");
      const layer = document.getElementById("play-cues");
      const chat = document.getElementById("play-chat");
      const pill = document.getElementById("play-qm");
      const field = pill.querySelector("input");
      const tuning = JSON.parse(document.getElementById("play-data").textContent).tuning;
      desk.scrollIntoView({ block: "center" });
      await frame(); await frame();
      const center = () => { const box = sprite.getBoundingClientRect(); return [box.left + box.width / 2, box.top + box.height / 2]; };

      const closedAtFirst = chat.hidden;
      const summon = cueIn(layer, ".cue-ring.in");
      for (let i = 0; i < 2; i++) { pointer(sprite, "pointerdown", ...center()); pointer(sprite, "pointerup", ...center()); }
      await summon;
      const rings = { summon: layer.querySelectorAll(".cue-ring.in").length, poke: layer.querySelectorAll(".cue-ring:not(.in)").length };
      const opened = !chat.hidden;
      const composer = chat.querySelector(".composer textarea");
      const sendButton = chat.querySelector(".composer button");
      const look = { panel: getComputedStyle(chat).backgroundColor, composer: !composer.disabled && composer.placeholder,
        send: !sendButton.disabled && getComputedStyle(sendButton).borderRadius };
      composer.focus();
      document.execCommand("insertText", false, "hi there");
      const typedInChat = composer.value;
      composer.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
      const afterEnter = composer.value;
      document.execCommand("insertText", false, "again");
      sendButton.click();
      const talk = { typed: typedInChat, afterEnter, afterSend: composer.value, stillOpen: !chat.hidden,
        replies: chat.querySelectorAll(".log .row").length };
      const bar = chat.querySelector(".bar").getBoundingClientRect();
      const from = chat.getBoundingClientRect();
      const grip = [bar.left + 40, bar.top + bar.height / 2];
      pointer(chat.querySelector(".bar"), "pointerdown", ...grip);
      pointer(chat.querySelector(".bar"), "pointermove", grip[0] - 60, grip[1] + 30);
      pointer(chat.querySelector(".bar"), "pointerup", grip[0] - 60, grip[1] + 30);
      const to = chat.getBoundingClientRect();
      chat.querySelector(".close").click();
      const chatResult = { closedAtFirst, opened, rings, moved: [to.left - from.left, to.top - from.top], closed: chat.hidden, look, talk };

      sprite.dispatchEvent(new PointerEvent("pointerenter", { pointerType: "mouse", pointerId: 1 }));
      // Waits for something that must not happen: the pill before hoverDelayMs.
      await wait(tuning.hoverDelayMs - 300);
      const early = pill.classList.contains("visible");
      await until("the pill", () => pill.classList.contains("visible"), 1000);
      const shown = document.activeElement === field;
      document.execCommand("insertText", false, "hello there");
      const typed = field.value;
      const box = desk.getBoundingClientRect();
      pointer(desk, "pointerdown", box.right - 10, box.bottom - 10);
      const dismissed = !pill.classList.contains("visible");
      sprite.dispatchEvent(new PointerEvent("pointerenter", { pointerType: "mouse", pointerId: 1 }));
      await until("the pill again", () => pill.classList.contains("visible"), tuning.hoverDelayMs + 1000);
      const again = pill.classList.contains("visible");
      field.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
      const sent = !pill.classList.contains("visible") && field.value === "";
      sprite.dispatchEvent(new PointerEvent("pointerenter", { pointerType: "mouse", pointerId: 1 }));
      await until("the pill a third time", () => pill.classList.contains("visible"), tuning.hoverDelayMs + 1000);
      document.execCommand("insertText", false, "never mind");
      field.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
      const escaped = !pill.classList.contains("visible") && field.value === "";
      const pillResult = { early, shown, typed, dismissed, again, sent, escaped };
      const lightBar = document.querySelector('[data-win="light"] .bar');
      const handle = lightBar.getBoundingClientRect();
      pointer(lightBar, "pointerdown", handle.left + 30, handle.top + 10);
      pointer(lightBar, "pointermove", handle.left + 30, desk.getBoundingClientRect().top - 200);
      pointer(lightBar, "pointerup", handle.left + 30, desk.getBoundingClientRect().top - 200);
      const raisedTop = lightBar.parentElement.getBoundingClientRect().top - desk.getBoundingClientRect().top - desk.clientTop;
      const moved = lightBar.getBoundingClientRect();
      pointer(lightBar, "pointerdown", moved.left + 30, moved.top + 10);
      pointer(lightBar, "pointermove", moved.left + 30 + 2000, moved.top + 10);
      pointer(lightBar, "pointerup", moved.left + 30 + 2000, moved.top + 10);
      const deskBox = desk.getBoundingClientRect();
      const pushedRight = Math.round(deskBox.left + desk.clientLeft + desk.clientWidth - lightBar.parentElement.getBoundingClientRect().right);
      const gestureBox = document.querySelector(".play-gestures").getBoundingClientRect(), panelBox = document.getElementById("play-panel").getBoundingClientRect();
      const beside = gestureBox.right < panelBox.left && gestureBox.top === panelBox.top;
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors, chat: chatResult, pill: pillResult, raisedTop, pushedRight, beside,
        name: sprite.querySelector("img").alt }));
    } catch (err) {
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors: [...errors, String(err)] }));
    }
  });
</script>`;

// A finger taps Nim in the picker, with the desk in view: the desk wears Nim
// before the next frame, the pick is stored, and the desk then animates Nim.
const picker = `
<script>${helpers}
  window.addEventListener("load", async () => {
    console.log("__PROBE_READY__");
    try {
      const data = JSON.parse(document.getElementById("play-data").textContent);
      const desk = document.getElementById("play-desk");
      const sprite = document.getElementById("play-sprite");
      const img = sprite.querySelector("img");
      const buttons = [...document.querySelectorAll("#play-picker button")];
      const pressed = () => buttons.filter((b) => b.getAttribute("aria-pressed") === "true").map((b) => b.dataset.id);
      desk.scrollIntoView({ block: "center" });
      await until("Buddy Bot standing", () => playing("idle"), 2000);
      const before = { names: buttons.map((b) => b.getAttribute("aria-label")), pressed: pressed() };
      const nim = buttons.find((b) => b.dataset.id === "nim").getBoundingClientRect();
      const tapped = new Promise((resolve) => buttons.find((b) => b.dataset.id === "nim")
        .addEventListener("click", () => resolve({ alt: img.alt, width: sprite.style.width,
          idle: data.cast.nim.loops.idle.frames.includes(img.getAttribute("src")) }), { once: true }));
      tapAt(JSON.stringify([nim.left + nim.width / 2, nim.top + nim.height / 2]));
      const swapped = await tapped;
      await frame(); await frame();
      const after = { pressed: pressed(), stored: sessionStorage.getItem("fidget.character"),
        nimFrame: Object.values(data.cast.nim.loops).some((loop) => loop.frames.includes(img.getAttribute("src"))) };
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors, before, swapped, after,
        cast: Object.values(data.cast).map((one) => one.name), nimWidth: data.cast.nim.size[0] + "px" }));
    } catch (err) {
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors: [...errors, String(err)] }));
    }
  });
</script>`;

// Each picker button's sprite, measured where it paints: the opaque pixels of
// its idle frame, read from a canvas, mapped through the img's rendered box
// (object-fit included) and clipped by its overflow-hidden ancestors.
const faces = `
<script>${helpers}
  window.addEventListener("load", async () => {
    console.log("__PROBE_READY__");
    try {
      const opaque = (img) => {
        const canvas = document.createElement("canvas");
        [canvas.width, canvas.height] = [img.naturalWidth, img.naturalHeight];
        const context = canvas.getContext("2d");
        context.drawImage(img, 0, 0);
        const { data } = context.getImageData(0, 0, canvas.width, canvas.height);
        let [left, top, right, bottom] = [canvas.width, canvas.height, 0, 0];
        for (let y = 0; y < canvas.height; y++) for (let x = 0; x < canvas.width; x++) {
          if (!data[(y * canvas.width + x) * 4 + 3]) continue;
          [left, top, right, bottom] = [Math.min(left, x), Math.min(top, y), Math.max(right, x + 1), Math.max(bottom, y + 1)];
        }
        return { left, top, right, bottom };
      };
      const painted = (img) => {
        const box = img.getBoundingClientRect();
        if (getComputedStyle(img).objectFit !== "contain") return box;
        const scale = Math.min(box.width / img.naturalWidth, box.height / img.naturalHeight);
        const [width, height] = [img.naturalWidth * scale, img.naturalHeight * scale];
        return { left: box.left + (box.width - width) / 2, top: box.top + (box.height - height) / 2, width, height };
      };
      const sizes = {};
      for (const button of document.querySelectorAll("#play-picker button")) {
        const img = button.querySelector("img");
        await img.decode();
        const art = opaque(img);
        const box = painted(img);
        const [sx, sy] = [box.width / img.naturalWidth, box.height / img.naturalHeight];
        let seen = { left: box.left + art.left * sx, top: box.top + art.top * sy, right: box.left + art.right * sx, bottom: box.top + art.bottom * sy };
        for (let clip = img.parentElement; clip; clip = clip.parentElement) {
          if (getComputedStyle(clip).overflow === "visible") continue;
          const c = clip.getBoundingClientRect();
          seen = { left: Math.max(seen.left, c.left), top: Math.max(seen.top, c.top), right: Math.min(seen.right, c.right), bottom: Math.min(seen.bottom, c.bottom) };
        }
        const style = getComputedStyle(button);
        sizes[button.dataset.id] = { side: Math.round(Math.max(seen.right - seen.left, seen.bottom - seen.top) * 10) / 10,
          inside: seen.left >= button.getBoundingClientRect().left && seen.right <= button.getBoundingClientRect().right,
          room: button.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight),
          pixel: getComputedStyle(img).imageRendering };
      }
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors, sizes }));
    } catch (err) {
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors: [...errors, String(err)] }));
    }
  });
</script>`;

// On a phone, by real touches: a finger held still on the Character opens the
// pill and lifting it pokes nothing, a flick throws, and the wallpaper follows
// the OS scheme until the switch repaints it.
const touches = `
<script>${helpers}
  const once = (target, type) => new Promise((resolve) => target.addEventListener(type, resolve, { once: true }));
  const shown = (pill) => new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("no pill")), 5000);
    new MutationObserver((_, observer) => {
      if (!pill.classList.contains("visible")) return;
      observer.disconnect();
      clearTimeout(timer);
      resolve(performance.now());
    }).observe(pill, { attributes: true, attributeFilter: ["class"] });
  });
  window.addEventListener("load", async () => {
    console.log("__PROBE_READY__");
    try {
      const desk = document.getElementById("play-desk");
      const sprite = document.getElementById("play-sprite");
      const layer = document.getElementById("play-cues");
      const pill = document.getElementById("play-qm");
      const tuning = JSON.parse(document.getElementById("play-data").textContent).tuning;
      const walls = [...document.querySelectorAll("#play-walls button")];
      const pressed = () => walls.filter((b) => b.getAttribute("aria-pressed") === "true").map((b) => b.dataset.wall);
      const look = () => ({ wall: desk.dataset.wall, pressed: pressed(), paint: getComputedStyle(desk).backgroundImage });
      const painting = written(sprite, 1000);
      desk.scrollIntoView({ block: "center" });
      await painting;
      const center = () => { const box = sprite.getBoundingClientRect(); return [box.left + box.width / 2, box.top + box.height / 2]; };
      const finger = (type, at) => touch(JSON.stringify({ type, points: at ? [{ x: at[0], y: at[1] }] : [] }));

      // Ask the browser for the scheme it isn't showing, by the binding.
      const dark = matchMedia("(prefers-color-scheme: dark)");
      const flip = async () => {
        const changed = once(dark, "change");
        scheme(dark.matches ? "light" : "dark");
        await changed;
        await frame();
        return look();
      };
      // The switch goes first: a tap that stops the flick's fling is no click.
      const first = look();
      const followed = await flip();
      await flip();
      const seen = {};
      for (const wall of ["busy", "dark", "light"]) {
        const button = walls.find((b) => b.dataset.wall === wall);
        const tapped = once(button, "click");
        const spot = button.getBoundingClientRect();
        tapAt(JSON.stringify([spot.left + spot.width / 2, spot.top + spot.height / 2]));
        await tapped;
        seen[wall] = look();
      }
      const at = center();
      const down = once(sprite, "pointerdown");
      const pillUp = shown(pill);
      finger("touchStart", at);
      const pressedAt = (await down).timeStamp;
      const after = Math.round((await pillUp) - pressedAt);
      const up = once(sprite, "pointerup");
      finger("touchEnd");
      await up;
      await frame();
      const longPress = { after, poked: layer.querySelectorAll(".cue-ring").length, open: pill.classList.contains("visible") };
      const box = desk.getBoundingClientRect();
      // The sprite walks the floor, so a fixed corner is sometimes the character,
      // and a press there leaves the pill up.
      let spot = null;
      for (let y = box.top + 24; spot === null && y < box.bottom - 8; y += 18) {
        for (let x = box.left + 16; x < box.right - 16 && spot === null; x += 18) {
          const hit = document.elementFromPoint(x, y);
          if (hit && !sprite.contains(hit) && !pill.contains(hit) && !hit.closest("#play-walls")) spot = [x, y];
        }
      }
      if (!spot) throw new Error("nowhere to tap away from the pill");
      if (!pill.classList.contains("visible")) throw new Error("pill closed before the observer attached");
      const closed = new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("pill stayed open")), 5000);
        new MutationObserver((_, observer) => {
          if (pill.classList.contains("visible")) return;
          observer.disconnect();
          clearTimeout(timer);
          resolve();
        }).observe(pill, { attributes: true, attributeFilter: ["class"] });
      });
      finger("touchStart", spot);
      finger("touchEnd");
      await closed;

      // Flick toward the wider side: one the desk's edge cuts short is too slow to throw.
      let [x, y] = center();
      const toward = x < box.left + box.width / 2 ? 1 : -1;
      const grabbed = once(sprite, "pointerdown");
      finger("touchStart", [x, y]);
      await grabbed;
      paceThrow();
      // The moves and the lift go as one batch: spaced out by page round trips on
      // a busy runner, they span more than velocityWindowMs and read as a drop.
      const flick = [10, 40, 40, 40].map((dx) => ({ type: "touchMove", points: [{ x: (x += toward * dx), y }] }));
      const hard = cueIn(layer, ".cue-puff.hard");
      touch(JSON.stringify([...flick, { type: "touchEnd", points: [] }]));
      await hard;
      const thrown = !pill.classList.contains("visible");
      const kept = await flip();

      const fits = walls[0].parentElement.getBoundingClientRect().left > document.getElementById("play-hint").getBoundingClientRect().right;
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors, hoverDelayMs: tuning.hoverDelayMs, longPress, thrown, first, followed, seen, kept, fits }));
    } catch (err) {
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors: [...errors, String(err)] }));
    }
  });
</script>`;

let site;

before((t) => {
  site = join(tempDir(t, "landing-playground-"), "_site");
  const built = spawnSync("bash", ["scripts/assemble-site.sh", site, "/dev/null"], { cwd: ROOT, encoding: "utf8" });
  assert.equal(built.status, 0, `assemble-site.sh failed: ${built.stderr}`);
});

// Each cast Character in turn, picked in the picker, is dragged from wherever
// it stands to just above a window's top edge and let go slowly.
const perches = `
<script>${helpers}
  window.addEventListener("load", async () => {
    console.log("__PROBE_READY__");
    try {
      const ids = Object.keys(JSON.parse(document.getElementById("play-data").textContent).cast);
      const desk = document.getElementById("play-desk");
      const sprite = document.getElementById("play-sprite");
      const layer = document.getElementById("play-cues");
      const painting = written(sprite, 1000);
      desk.scrollIntoView({ block: "center" });
      await painting;
      const all = {};
      for (const id of ids) {
        document.querySelector('#play-picker button[data-id="' + id + '"]').click();
        const perched = {};
        for (const name of ["light", "dark"]) {
          // The last landing's puff would end this drop's wait early.
          await until("the last puff gone", () => !layer.querySelector(".cue-puff"), 3000);
          await until("it standing", () => playing("idle") || playing("sit"), 2000);
          const win = document.querySelector('[data-win="' + name + '"]').getBoundingClientRect();
          const box = sprite.getBoundingClientRect();
          let x = box.left + box.width / 2;
          let y = box.top + box.height / 2;
          pointer(sprite, "pointerdown", x, y);
          const from = { x, y };
          const goal = { x: win.left + win.width * 0.75, y: win.top - 20 - box.height / 2 };
          for (let i = 1; i <= 10; i++) {
            await frame();
            x = from.x + (goal.x - from.x) * i / 10;
            y = from.y + (goal.y - from.y) * i / 10;
            pointer(sprite, "pointermove", x, y);
          }
          // A pointer still past velocityWindowMs lets go with no speed: a drop, not a throw.
          await wait(200);
          const soft = cueIn(layer, ".cue-puff:not(.hard)");
          pointer(sprite, "pointerup", x, y);
          await soft;
          await frame();
          perched[name] = Math.round(sprite.getBoundingClientRect().bottom - win.top);
        }
        all[id] = perched;
      }
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors, perched: all, desk: desk.clientHeight }));
    } catch (err) {
      console.log("__PROBE_RESULT__" + JSON.stringify({ errors: [...errors, String(err)] }));
    }
  });
</script>`;

// The Possession strip as it lands in a window: the bindings card's own corners
// show, with no second frame; its width at each layout; the crop that hides the
// PNG's window frame; the link to the full card; and which file the clip plays.
// Both images load lazily, so the strip is scrolled into view and they load first.
const strip = `
<script>
  window.addEventListener("load", async () => {
    const keys = document.querySelector(".possess-keys");
    const card = keys.querySelector("img");
    const clip = document.querySelector(".possess-clip");
    document.querySelector(".possess-watch").scrollIntoView({ block: "center" });
    const end = performance.now() + 10000;
    while (!(card.complete && card.naturalWidth && clip.complete && clip.currentSrc) && performance.now() < end)
      await new Promise(requestAnimationFrame);
    const look = (el) => { const s = getComputedStyle(el);
      return { border: s.borderTopWidth, fill: s.backgroundColor }; };
    const box = keys.getBoundingClientRect();
    const img = card.getBoundingClientRect();
    console.log("__PROBE_RESULT__" + JSON.stringify({
      card: { ...look(keys), clips: getComputedStyle(keys).overflow, width: Math.round(box.width) },
      crop: { width: box.width, height: box.height, left: img.left - box.left, top: img.top - box.top,
        imgWidth: img.width, imgHeight: img.height },
      link: keys.closest("a") && new URL(keys.closest("a").href).pathname.split("/").pop(),
      clip: { ...look(clip), plays: clip.currentSrc.split("/").pop() },
      row: clip.getBoundingClientRect().left > box.right && clip.getBoundingClientRect().top < box.bottom,
    }));
  });
</script>`;

async function play(flags = [], script = probe, size = "1280,900") {
  const page = join(site, "probe.html");
  writeFileSync(page, readFileSync(join(site, "index.html"), "utf8").replace("<head>", `<head>${script}`));
  const cdp = launchWithPipe(chromePath, [
    "--headless=new", "--disable-gpu", "--no-sandbox", "--disable-dev-shm-usage", "--mute-audio",
    "--allow-file-access-from-files", `--window-size=${size}`,
    ...flags,
  ]);
  try {
    const { sessionId, navigate, blockURLs } = await createPageTarget(cdp);
    // The page plays from file://. The README's video, fetched from GitHub, can
    // take seconds under load and hold up a reload, so nothing goes to the network.
    await blockURLs(["http://*", "https://*"]);
    // A probe's tapAt sends a real touch, which a synthetic event is not.
    await cdp.send("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 1 }, sessionId);
    // A headless window is no narrower than 500px, so a phone is emulated.
    const [width, height] = size.split(",").map(Number);
    if (width < 500) await cdp.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: true }, sessionId);
    await cdp.send("Runtime.addBinding", { name: "tapAt" }, sessionId);
    // And touch sends one touch event, or a batch back to back, for a press that
    // lasts or moves.
    await cdp.send("Runtime.addBinding", { name: "touch" }, sessionId);
    // And scheme sets the prefers-color-scheme the page sees.
    await cdp.send("Runtime.addBinding", { name: "scheme" }, sessionId);
    cdp.on(sessionId, "Runtime.bindingCalled", async ({ name, payload }) => {
      if (name === "scheme") {
        await cdp.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: payload }] }, sessionId);
        return;
      }
      if (name === "touch") {
        // A batch is sent before any reply comes back, so a busy runner can't space it out.
        await Promise.all([JSON.parse(payload)].flat().map(({ type, points }) =>
          cdp.send("Input.dispatchTouchEvent", { type, touchPoints: points }, sessionId).catch(() => {})));
        return;
      }
      if (name !== "tapAt") return;
      const [x, y] = JSON.parse(payload);
      await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y }] }, sessionId);
      // A probe can finish on the touchStart, and Chrome close before its touchEnd.
      await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] }, sessionId).catch(() => {});
    });
    const result = await captureConsoleLog(cdp, sessionId, "__PROBE_RESULT__", PROBE_MS, () => navigate(pathToFileURL(page).href));
    if ("batchedReports" in result) {
      const { batchedReports, ...rest } = result;
      // Reduced motion leaves the playground unmounted.
      if (!flags.includes("--force-prefers-reduced-motion")) {
        assert.ok(batchedReports > 0, "the playground received batched visibility reports");
      }
      return rest;
    }
    return result;
  } finally {
    await cleanupChrome(cdp);
  }
}

test("every frame the desk plays is in the assembled site", () => {
  const page = readFileSync(join(site, "index.html"), "utf8");
  const desk = JSON.parse(page.match(/<script type="application\/json" id="play-data">([\s\S]*?)<\/script>/)[1]);
  const frames = Object.values(desk.cast).flatMap((member) => Object.values(member.loops)).flatMap((loop) => loop.frames);
  assert.ok(frames.length > 7, `the desk plays ${frames.length} frames`);
  for (const frame of frames) assert.ok(existsSync(join(site, frame)), `${frame} is published`);
});

test("the desk replaces the still tiles: a throw lands with the hard puff, a slow drop perches, offscreen pauses, reduced motion keeps the tiles", { skip: chromeSkip }, async () => {
  const result = await play();
  assert.deepEqual([result.errors, result.tiles], [[], false], "the desk mounted and the page threw nothing");
  assert.ok(Math.abs(result.thrown.feetY - result.thrown.floor) < 1, `landed on the floor: ${JSON.stringify(result.thrown)}`);
  assert.ok(Math.abs(result.dropped.feetY - result.dropped.windowTop) < 1, `perched on the window: ${JSON.stringify(result.dropped)}`);
  assert.equal(result.paused.offscreen, 0, `scrolled out of view, the desk painted nothing: ${JSON.stringify(result.paused)}`);
  assert.ok(result.paused.back > 0, `scrolled back, the desk animates again: ${JSON.stringify(result.paused)}`);
  assert.deepEqual(await play(["--force-prefers-reduced-motion"]), { errors: [], tiles: true, picker: false });
});

test("a double-click opens the chat mock, which moves by its bar and closes; a hover opens the pill, which takes typing; a window drags to the desk top", { skip: chromeSkip }, async () => {
  const result = await play([], gestures);
  assert.deepEqual(result.errors, [], "the page threw nothing");
  assert.equal(result.name, "Buddy Bot", "with no pick, the desk plays Buddy Bot");
  const hex = readFileSync(join(ROOT, "src/bubble-tokens.css"), "utf8").match(/--bubble-panel: #(\w{6});/)[1];
  const panel = `rgb(${hex.match(/../g).map((pair) => parseInt(pair, 16)).join(", ")})`;
  assert.deepEqual(result.chat, { closedAtFirst: true, opened: true, rings: { summon: 2, poke: 0 }, moved: [-60, 30], closed: true,
    look: { panel, composer: `Ask ${result.name}…`, send: "10px" },
    talk: { typed: "hi there", afterEnter: "", afterSend: "", stillOpen: true, replies: 0 } },
    "the Summon replaced the poke ring and opened a chat in the app's Chat panel, whose active composer takes typing and sends to nowhere, and it moves and closes");
  assert.deepEqual(result.pill, { early: false, shown: true, typed: "hello there", dismissed: true, again: true, sent: true, escaped: true },
    "the pill waits out the hover delay, focuses, types, and an outside click, Enter, or Escape dismisses it");
  assert.equal(result.raisedTop, 0, "a window drags all the way up to the desk's top edge");
  assert.ok(result.beside, "at 1280px the gestures sit to the left of the panel, top-aligned with it");
  assert.equal(result.pushedRight, 0, "beside the gestures, a window drags right up to the narrower desk's right edge");
});

test("a tap on a Character in the picker swaps the desk's sprite at once, and the pick is stored", { skip: chromeSkip }, async () => {
  const result = await play([], picker);
  assert.deepEqual(result.errors, [], "the page threw nothing");
  assert.deepEqual(result.before, { names: result.cast, pressed: ["buddy-bot"] },
    "the picker lists every cast Character, Buddy Bot pressed");
  assert.deepEqual(result.swapped, { alt: "Nim", width: result.nimWidth, idle: true }, "the tap swapped the desk to Nim before any frame");
  assert.deepEqual(result.after, { pressed: ["nim"], stored: "nim", nimFrame: true }, "Nim stays pressed, stored and animating");
});

test("every Character's sprite fills its picker button the same, whatever padding its frame has", { skip: chromeSkip }, async () => {
  const result = await play([], faces);
  assert.deepEqual(result.errors, [], "the page threw nothing");
  const cast = JSON.parse(readFileSync(join(site, "index.html"), "utf8")
    .match(/<script type="application\/json" id="play-data">([\s\S]*?)<\/script>/)[1]).cast;
  assert.deepEqual(Object.keys(result.sizes), Object.keys(cast), "a button per cast Character");
  for (const [id, seen] of Object.entries(result.sizes)) {
    assert.ok(seen.inside, `${id}'s sprite stays inside its button`);
    assert.ok(Math.abs(seen.side - seen.room) <= 1, `${id}'s sprite spans ${seen.side}px of the button's ${seen.room}px: ${JSON.stringify(result.sizes)}`);
    assert.equal(seen.pixel, cast[id].pixel ? "pixelated" : "auto", `${id} keeps its render mode`);
  }
});

test("on a phone, a long-press opens the pill and pokes nothing, a flick throws, and the wallpaper follows the OS scheme until the switch repaints it", { skip: chromeSkip }, async () => {
  const result = await play([], touches, "390,844");
  assert.deepEqual(result.errors, [], "the page threw nothing, and a tap away closed the pill");
  const { after, ...longPress } = result.longPress;
  assert.ok(after >= result.hoverDelayMs && after < result.hoverDelayMs + 500,
    `the pill opened after the app's hover delay, ${result.hoverDelayMs}ms, held still: ${after}ms`);
  assert.deepEqual(longPress, { poked: 0, open: true }, "lifting the finger leaves the pill open and pokes nothing");
  assert.ok(result.thrown, "a moving finger grabbed and threw, with no pill");
  const stripes = "repeating-linear-gradient(45deg, rgb(200, 107, 74) 0px, rgb(200, 107, 74) 18px";
  assert.deepEqual([result.first.wall, result.first.pressed], ["light", ["light"]], "in a light page the desk starts light");
  assert.ok(result.first.paint.includes("rgb(207, 227, 236)"), result.first.paint);
  assert.deepEqual([result.followed.wall, result.followed.pressed], ["dark", ["dark"]], "before a pick, the desk follows the OS turning dark");
  assert.ok(result.followed.paint.includes("rgb(31, 52, 64)"), result.followed.paint);
  assert.deepEqual([result.kept.wall, result.kept.pressed], ["light", ["light"]], "after a pick, the OS turning dark leaves the picked wallpaper");
  assert.deepEqual(Object.fromEntries(Object.entries(result.seen).map(([wall, seen]) => [wall, seen.pressed])),
    { busy: ["busy"], dark: ["dark"], light: ["light"] }, "the tapped wallpaper is the pressed one");
  assert.ok(result.seen.busy.paint.startsWith(stripes), result.seen.busy.paint);
  assert.ok(result.seen.dark.paint.includes("rgb(31, 52, 64)"), result.seen.dark.paint);
  assert.equal(result.seen.light.paint, result.first.paint);
  assert.ok(result.fits, "at 390px the switch sits right of the hint");
  const dark = await play(["--force-dark-mode"], touches, "390,844");
  assert.deepEqual(dark.errors, [], "the dark page threw nothing");
  assert.deepEqual([dark.first.wall, dark.first.pressed], ["dark", ["dark"]], "in a dark page the desk starts dark");
  assert.deepEqual(dark.followed.pressed, ["light"], "before a pick, the desk follows the OS turning light");
});

for (const size of ["1512,945", "1280,800"]) {
  test(`at ${size}, every cast Character drags onto both windows' top edges and perches`, { skip: chromeSkip }, async () => {
    const result = await play([], perches, size);
    assert.deepEqual(result.errors, [], "the page threw nothing");
    const flat = { light: 0, dark: 0 };
    const ids = readdirSync(join(ROOT, "characters")).filter((id) => existsSync(join(ROOT, "characters", id, "character.manifest")));
    assert.deepEqual(result.perched, Object.fromEntries(ids.map((id) => [id, flat])),
      `each Character's feet rest on each window's top edge, in a ${result.desk}px desk`);
  });
}

test("the Possession strip's bindings card has no frame of its own, and grows to its native 303px beside the clip under 1040px", { skip: chromeSkip }, async () => {
  const desktop = await play([], strip, "1280,900");
  const mid = await play([], strip, "900,900");
  for (const { card, clip } of [desktop, mid]) {
    assert.deepEqual([card.border, card.fill, card.clips], ["0px", "rgba(0, 0, 0, 0)", "hidden"],
      "the card is only cropped: no border or fill to halo its own corners");
    assert.equal(clip.border, "1px", "the clip keeps its frame");
  }
  assert.equal(desktop.card.width, 230, "the desktop row keeps the card at 230px");
  assert.ok(mid.row && mid.card.width === 303, `at 900 the card sits beside the clip at 303px: ${JSON.stringify(mid)}`);
});

// possession-bindings.png is 316×331: the 303×318 card sits 6px in from the top
// left of the app window's grey frame. The crop shows only the card, at any width.
test("the Possession strip shows only the card from the bindings PNG, links to the full PNG, and plays the poster under reduced motion", { skip: chromeSkip }, async () => {
  for (const [size, flags] of [["1280,900", []], ["900,900", []], ["414,900", []], ["1280,900", ["--force-prefers-reduced-motion"]]]) {
    const { crop, link, clip } = await play(flags, strip, size);
    const scale = crop.width / 303;
    const near = (got, want, what) => assert.ok(Math.abs(got - want) < 1, `${size}: ${what} is ${got}, not ${want}: ${JSON.stringify(crop)}`);
    near(crop.height, 318 * scale, "the card's height, at the card's own 303:318");
    near(crop.left, -6 * scale, "the PNG's left frame, pushed out of the crop");
    near(crop.top, -6 * scale, "the PNG's top frame, pushed out of the crop");
    near(crop.imgWidth, 316 * scale, "the whole PNG's width");
    near(crop.imgHeight, 331 * scale, "the whole PNG's height");
    assert.equal(link, "possession-bindings.png", `${size}: clicking the card opens the full PNG, as in the README`);
    assert.equal(clip.plays, flags.length ? "buddy-bot-possess-poster.png" : "buddy-bot-possess.gif",
      `${size}${flags.length ? " with reduced motion" : ""}: the clip plays the right file`);
  }
});

test("the bindings PNG is still 316×331, the size the strip's crop and the img's width and height assume", () => {
  const png = readFileSync(join(ROOT, "docs/readme/possession-bindings.png"));
  assert.equal(png.toString("latin1", 12, 16), "IHDR", "a PNG starts with its IHDR chunk");
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [316, 331],
    "a recapture at another size needs the crop in website/landing.html redone");
  const page = readFileSync(join(site, "index.html"), "utf8");
  assert.match(page, /<img src="possession-bindings\.png" width="316" height="331"/);
});

test("the Possession strip says what it is, and both its images load lazily", () => {
  const page = readFileSync(join(site, "index.html"), "utf8");
  const strip = page.match(/<aside class="possess-watch"[^>]*>([\s\S]*?)<\/aside>/)[1];
  const text = (html) => html.replace(/<[^>]+>/g, "").trim();
  assert.deepEqual([...strip.matchAll(/<(h3|p)\b[^>]*>([\s\S]*?)<\/\1>/g)].map((m) => text(m[2])), [
    "Watch",
    "Possession: drive the fidget manually inside your desktop",
    "Pick Possess from its menu, then walk, climb, and jump across your windows. Esc lets go.",
    "It takes your keyboard and the real windows, so it isn’t in this desk.",
  ]);
  const imgs = [...strip.matchAll(/<img\b[^>]*>/g)].map((m) => m[0]);
  assert.equal(imgs.length, 2, "the bindings card and the clip");
  for (const img of imgs) assert.match(img, /\sloading="lazy"/, `lazy, since the strip is below the fold: ${img}`);
  assert.match(strip, /<source srcset="buddy-bot-possess-poster\.png" media="\(prefers-reduced-motion: reduce\)">/);
});

test("the playground reads as Oded asked: its title and gestures, two windows that say drag me, Download below the desk, then the sections in order", () => {
  const page = readFileSync(join(site, "index.html"), "utf8");
  const play = page.match(/<section id="play">([\s\S]*?)<\/section>/)[1];
  assert.match(play, /<div class="play-panel" id="play-panel">\s*<p class="play-title">Try it here<\/p>\s*<div class="play-picker" id="play-picker"[^>]*><\/div>\s*<div class="play-desk" id="play-desk"/,
    "the desk sits in a panel whose title bar is the invite, with no period, then the picker, both outside the desk the physics bounds");
  const order = ['id="play-desk"', '<h3 class="play-sub">Fidget gestures</h3>\n    <ul class="play-how">',
    '<aside class="possess-watch"', 'class="possess-keys"', 'class="possess-clip"',
    '<h3 id="possess-watch-title">Possession: drive the fidget manually inside your desktop</h3>', 'class="play-get"']
    .map((mark) => play.indexOf(mark));
  assert.ok(order.every((at, i) => at > (order[i - 1] ?? play.indexOf('class="play-title"'))),
    `the titled panel, desk, Fidget gestures over the bullets, the Possession strip (bindings card, clip, title), then the Download line: ${order}`);
  assert.ok(existsSync(join(site, "possession-bindings.png")), "the README's bindings card is copied into the site");
  assert.ok(!play.includes("cues.html"), "the playground no longer links Fidget Cues");
  const gestures = [...play.matchAll(/<li>(.*?)<\/li>/g)].map((m) => m[1].replace(/<\/?b>/g, ""));
  assert.deepEqual(gestures, ["Left-click to poke", "Click and hold to drag it around and drop it",
    "Hover on Fidget, or long-press it on touch, to get the quick-message pill and type something, even while Chat is open", "Double-click to summon chat"]);
  const windows = [...play.matchAll(/data-win="(\w+)"/g)].map((m) => m[1]);
  assert.deepEqual(windows, ["dark", "light", "chat"]);
  assert.equal(play.match(/<span class="drag-me">drag me<\/span>/g).length, 3, "every window's bar says drag me");
  const chatBar = play.match(/data-win="chat"[^>]*>\s*<div class="bar">(.*?)<\/div>/)[1];
  assert.match(chatBar, /^<button class="close"[^>]*>&times;<\/button><i><\/i><i><\/i><span class="drag-me">drag me<\/span>$/,
    "the chat closes from its leftmost circle, with no × at the right");
  const cta = '<p class="play-get"><a href="#get">Download Fidget</a> to try it for real.</p>';
  assert.equal(play.split("Download Fidget").length - 1, 1, "one Download line in the playground, and no button");
  assert.ok(play.indexOf(cta) > play.indexOf('id="play-cues"'), "the linked Download line sits below the desk, not in the chat");
  const titles = [...page.matchAll(/<h2>(.*?)<\/h2>/g)].map((m) => m[1]);
  const at = titles.indexOf("Live Playground");
  // Packaged Fidgets moved up into the hero's picker (#2386).
  assert.deepEqual(titles.slice(at, at + 4),
    ["Live Playground", "What it does", "Talks to the agent you already use", "Give it your own twist"]);
});

// Oded asked for the Live Playground above "What it does" on desktop and mobile.
const orderProbe = `
<script>
  const look = new URLSearchParams(location.search);
  if (look.has("era")) localStorage.setItem("fidget.era", look.get("era"));
  if (look.has("theme")) localStorage.setItem("fidget.theme", look.get("theme"));
  window.addEventListener("load", () => {
    console.log("__PROBE_READY__");
    const root = document.documentElement;
    const top = (id) => document.getElementById(id).getBoundingClientRect().top + scrollY;
    const bottom = (id) => document.getElementById(id).getBoundingClientRect().bottom + scrollY;
    console.log("__PROBE_RESULT__" + JSON.stringify({ era: root.dataset.era, theme: root.dataset.theme,
      width: innerWidth, heroBottom: bottom("characters"), playTop: top("play"), playBottom: bottom("play"),
      featuresTop: top("features"), harnessesTop: top("harnesses") }));
  });
</script>`;

async function orderAt(width, era, theme) {
  const cdp = launchWithPipe(chromePath, [
    "--headless=new", "--disable-gpu", "--no-sandbox", "--disable-dev-shm-usage", "--mute-audio",
    "--allow-file-access-from-files", "--window-size=1280,900",
  ]);
  try {
    const { sessionId, navigate, blockURLs } = await createPageTarget(cdp);
    await blockURLs(["http://*", "https://*"]);
    await cdp.send("Emulation.setDeviceMetricsOverride",
      { width, height: width < 500 ? 844 : 900, deviceScaleFactor: 1, mobile: width < 500 }, sessionId);
    const url = pathToFileURL(join(site, "probe-order.html"));
    url.search = `era=${era}&theme=${theme}`;
    return await captureConsoleLog(cdp, sessionId, "__PROBE_RESULT__", PROBE_MS, () => navigate(url.href));
  } finally {
    await cleanupChrome(cdp);
  }
}

for (const width of [1280, 390, 320]) {
  test(`at ${width}px the Live Playground renders above "What it does" in every look`, { skip: chromeSkip }, async () => {
    writeFileSync(join(site, "probe-order.html"),
      readFileSync(join(site, "index.html"), "utf8").replace("<head>", `<head>${orderProbe}`));
    for (const era of ["modern", "retro"]) for (const theme of ["light", "dark"]) {
      const got = await orderAt(width, era, theme);
      const where = `${era} ${theme} at ${width}px`;
      assert.deepEqual([got.era, got.theme, got.width], [era, theme, width], `${where}: the look or viewport did not apply`);
      assert.ok(got.heroBottom <= got.playTop, `${where}: the playground is not below the hero`);
      assert.ok(got.playBottom <= got.featuresTop, `${where}: the playground is not above "What it does"`);
      assert.ok(got.featuresTop < got.harnessesTop, `${where}: "What it does" is not above the harnesses`);
    }
  });
}
