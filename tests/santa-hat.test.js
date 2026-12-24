import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { test } from "node:test";

import { ANCHORS, hatPlacement, hatStyle } from "../src/santa-hat.js";

const tux = (animation, frame, enabled) => hatPlacement("Tux", animation, frame, 111, 110, enabled);

test("the special-edition build wears the hat until the Santa Hat row turns it off", () => {
  assert.ok(tux("idle", 0, undefined));
  assert.ok(tux("idle", 0, true));
  assert.equal(tux("idle", 0, false), null);
});

test("only characters with measured head anchors get a hat", () => {
  for (const name of ["Black Mage", "Jotaro Kujo", "BMO", "Trump"]) {
    assert.equal(hatPlacement(name, "idle", 0, 100, 100, true), null, name);
  }
});

test("every frame file of a hatted character has its own anchor", () => {
  for (const [name, { frames }] of Object.entries(ANCHORS)) {
    const dir = name.toLowerCase().replaceAll(" ", "-");
    const stems = readdirSync(new URL(`../characters/${dir}/frames`, import.meta.url), { recursive: true })
      .filter((file) => file.endsWith(".png"))
      .map((file) => file.slice(0, -4));
    assert.ok(stems.length > 0, name);
    assert.deepEqual(stems.filter((stem) => !frames[stem]), [], name);
  }
});

test("each frame is placed and tilted on its own, scaled with the drawn sprite", () => {
  const at = (frame, size) => hatPlacement("Buddy Bot", "fall", frame, size, size, true);
  const [x, y, rot] = ANCHORS["Buddy Bot"].frames["fall-2"];
  assert.equal(rot, 32);
  assert.deepEqual(at(2, 90), { x: x - 21, y: y - 14.5 * 2.1, width: 42, height: 17 * 2.1, rot: 32 });
  assert.equal(at(2, 180).x, 2 * (x - 21));
  assert.notDeepEqual(at(2, 90), at(0, 90));
});

test("animations sharing another's art use that art's anchors", () => {
  assert.deepEqual(tux("sleep", 0), tux("look-around", 2));
});

test("an unlisted frame falls back to the character's idle-0 anchor", () => {
  assert.deepEqual(tux("no-such-animation", 7), tux("idle", 0));
});

test("facing left mirrors the hat box and leaves the tilt for the mirror to flip", () => {
  const place = { x: 4, y: -2, width: 40, height: 34, rot: 32 };
  const right = hatStyle(place, 100, 50, 1);
  const left = hatStyle(place, 100, 50, -1);
  assert.equal(right.box.transform, "translate(104px, 48px)");
  assert.equal(right.box.scale, "1 1");
  assert.equal(left.box.scale, "-1 1");
  assert.equal(left.tilt, "rotate(32deg)");
});
