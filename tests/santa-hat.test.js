import assert from "node:assert/strict";
import { test } from "node:test";

import { hatPlacement } from "../src/santa-hat.js";

test("the special-edition build wears the hat until the Santa Hat row turns it off", () => {
  assert.ok(hatPlacement("Buddy Bot", 90, 90, undefined));
  assert.ok(hatPlacement("Buddy Bot", 90, 90, true));
  assert.equal(hatPlacement("Buddy Bot", 90, 90, false), null);
});

test("only characters with a measured head anchor get a hat", () => {
  for (const name of ["Buddy Bot", "Tux", "Cat", "Rubber Duck"]) {
    assert.ok(hatPlacement(name, 100, 100, true), name);
  }
  for (const name of ["Black Mage", "Jotaro Kujo", "BMO", "Trump"]) {
    assert.equal(hatPlacement(name, 100, 100, true), null, name);
  }
});

test("the brim sits centred on the head anchor and scales with the drawn sprite", () => {
  // Buddy Bot's 90px frame: brim centre x=44, brim bottom y=20, hat drawn at 2x (40x30).
  assert.deepEqual(hatPlacement("Buddy Bot", 90, 90, true), { x: 24, y: -10, width: 40, height: 30 });
  assert.deepEqual(hatPlacement("Buddy Bot", 180, 180, true), { x: 48, y: -20, width: 80, height: 60 });
});
