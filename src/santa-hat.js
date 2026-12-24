// Holiday Special Edition: a pixel-art Santa hat drawn over the Characters
// whose heads were measured, frame by frame, for it.

const HAT_W = 20;
const HAT_H = 17;
// The brim's underside centre, in hat cells: the point that rests on the head
// and that the hat tilts around. main.css's transform-origin names the same one.
const PIVOT_X = 10;
const PIVOT_Y = 14.5;

// @anchors
// Measured per frame on the art: [x, y, rot] is where the brim's underside
// centre rests on the head, in frame pixels, and the head tilt in degrees.
export const ANCHORS = {
  "Buddy Bot": {
    art: [90, 90],
    scale: 2.1,
    frames: {
      "fall-0": [40, 8, -8], "fall-1": [56, 8, 18], "fall-2": [67, 8, 32], "fall-3": [71, 15, 42],
      "fall-4": [58, 11, 22], "fall-5": [49, 11, 8], "hold-0": [42, 16, -8], "hold-1": [39, 15, -14],
      "hold-2": [49, 15, 10], "hold-3": [44, 16, -4], "idle-0": [45, 12, 0], "idle-1": [45, 12, 1],
      "idle-2": [46, 13, 1], "idle-3": [46, 14, 1], "idle-4": [47, 16, 2], "idle-5": [47, 17, 2],
      "idle-6": [46, 18, 1], "idle-7": [45, 19, 1], "idle-8": [45, 19, 0], "idle-9": [44, 19, -1],
      "idle-10": [43, 18, -1], "idle-11": [43, 17, -2], "idle-12": [43, 16, -2],
      "idle-13": [43, 14, -2], "idle-14": [43, 13, -1], "idle-15": [45, 12, 0],
      "idle-blink-0": [47, 16, 2], "idle-blink-1": [47, 16, 3], "idle-blink-2": [46, 16, 0],
      "idle-blink-3": [46, 16, 0], "idle-blink-4": [47, 16, 3], "idle-blink-5": [47, 16, 2],
      "idle-breathe-0": [45, 12, 0], "idle-breathe-1": [46, 13, 1], "idle-breathe-2": [47, 16, 2],
      "idle-breathe-3": [46, 18, 1], "idle-breathe-4": [45, 19, 0], "idle-breathe-5": [43, 18, -1],
      "idle-breathe-6": [43, 16, -2], "idle-breathe-7": [43, 13, -1], "idle-listen-0": [45, 12, 0],
      "idle-listen-1": [46, 12, 3], "idle-listen-2": [48, 13, 6], "idle-listen-3": [49, 14, 8],
      "idle-listen-4": [48, 13, 6], "idle-listen-5": [46, 12, 3], "idle-listen-6": [45, 12, 0],
      "land-0": [45, 16, 0], "land-1": [45, 21, 0], "land-2": [45, 18, 0], "land-3": [45, 16, 0],
      "react-0": [43, 23, -2], "react-1": [43, 28, -3], "react-2": [48, 4, 3],
      "react-3": [45, 18, 0], "react-4": [44, 14, 0], "sit-0": [45, 19, 0], "sit-1": [45, 20, -1],
      "sit-2": [44, 21, -1], "sit-3": [46, 21, 2], "sleep-0": [46, 16, 4], "sleep-1": [48, 16, 6],
      "sleep-2": [46, 16, 3], "sleep-3": [48, 16, 7], "talk-0": [45, 16, 0], "talk-1": [45, 15, 0],
      "talk-2": [45, 16, 0], "talk-3": [45, 15, -1], "talk-4": [45, 16, 0], "talk-5": [45, 15, 0],
      "walk-0": [44, 15, -3], "walk-1": [44, 16, -3], "walk-2": [44, 16, -3], "walk-3": [44, 17, -3],
      "walk-4": [44, 17, -3], "walk-5": [44, 17, -3], "walk-6": [44, 16, -3], "walk-7": [44, 16, -3],
    },
  },
  Tux: {
    art: [111, 110],
    scale: 1.7,
    frames: {
      "checking-work-0": [70, 42, 22], "checking-work-1": [67, 26, 8],
      "checking-work-2": [67, 22, 8], "checking-work-3": [57, 20, 0],
      "checking-work-4": [62, 29, 12], "checking-work-5": [48, 26, -5], "idle-0": [56, 21, 0],
      "idle-1": [58, 22, 0], "idle-2": [56, 22, 0], "idle-3": [56, 21, 0], "idle-4": [59, 22, 0],
      "idle-5": [57, 22, 0], "jump-0": [61, 37, 6], "jump-1": [62, 45, 12], "jump-2": [55, 41, 0],
      "jump-3": [60, 38, 4], "jump-4": [46, 41, -6], "look-around-0": [55, 24, 0],
      "look-around-1": [54, 21, 4], "look-around-2": [55, 23, 0], "look-around-3": [49, 22, 0],
      "look-around-4": [52, 23, 0], "look-around-5": [56, 23, -3], "recover-card-0": [52, 29, 0],
      "recover-card-1": [70, 37, 18], "recover-card-2": [65, 39, 12], "recover-card-3": [65, 37, 12],
      "recover-card-4": [52, 29, 0], "recover-card-5": [55, 23, 0], "recover-card-6": [56, 21, 0],
      "recover-card-7": [57, 24, 0], "talk-0": [55, 24, 4], "talk-1": [56, 25, 6],
      "talk-2": [51, 24, 0], "talk-3": [52, 23, 0], "waddle-in-place-0": [60, 22, 0],
      "waddle-in-place-1": [52, 26, 0], "waddle-in-place-2": [51, 23, 0],
      "waddle-in-place-3": [58, 21, 0], "waddle-in-place-4": [55, 25, 0],
      "waddle-in-place-5": [54, 22, 0], "walk-0": [73, 28, 6], "walk-1": [74, 28, 8],
      "walk-2": [71, 29, 6], "walk-3": [71, 28, 8], "walk-4": [71, 27, 6], "walk-5": [71, 27, 6],
      "walk-6": [71, 27, 6], "walk-7": [72, 28, 6], "walk-left-0": [48, 28, -6],
      "walk-left-1": [48, 28, -6], "walk-left-2": [45, 27, -6], "walk-left-3": [49, 26, -6],
      "walk-left-4": [47, 26, -6], "walk-left-5": [48, 28, -6], "walk-left-6": [47, 28, -6],
      "walk-left-7": [46, 28, -6],
    },
  },
  Cat: {
    art: [113, 110],
    scale: 2,
    frames: {
      "fall-0": [56, 15, 0], "fall-1": [55, 24, 0], "hold-0": [69, 47, 10], "hold-1": [56, 15, 0],
      "idle-0": [57, 15, 0], "idle-1": [57, 15, 0], "idle-2": [56, 15, 0], "idle-3": [56, 15, 0],
      "idle-4": [57, 15, 0], "idle-5": [57, 15, 0], "land-0": [54, 19, 0], "land-1": [55, 30, 0],
      "react-0": [53, 19, 0], "react-1": [54, 21, 0], "react-2": [42, 48, 0], "react-3": [56, 25, 0],
      "react-4": [55, 24, 0], "react-5": [55, 24, 0], "react-6": [55, 24, 0], "react-7": [55, 21, 0],
      "sit-0": [53, 13, 0], "sit-1": [53, 14, 0], "sit-2": [53, 13, 0], "sit-3": [37, 21, -22],
      "sit-4": [51, 27, -8], "sit-5": [52, 51, 0], "sleep-0": [42, 48, 0], "talk-0": [55, 16, 0],
      "talk-1": [54, 16, 0], "talk-2": [50, 15, -8], "talk-3": [55, 17, 0], "waiting-0": [53, 22, 0],
      "waiting-1": [52, 23, 0], "waiting-2": [48, 22, -15], "waiting-3": [55, 22, 0],
      "waiting-4": [52, 23, 0], "waiting-5": [51, 23, 0], "walk-0": [61, 18, 0],
      "walk-1": [61, 18, 0], "walk-2": [62, 18, 0], "walk-3": [62, 18, 0], "walk-4": [62, 18, 0],
      "walk-5": [62, 18, 0], "walk-6": [62, 18, 0], "walk-7": [64, 18, 0],
    },
  },
  "Rubber Duck": {
    art: [97, 107],
    scale: 1.9,
    frames: {
      "doze-0": [44, 12, 0], "doze-1": [41, 12, -4], "doze-2": [41, 13, -8], "doze-3": [39, 14, -10],
      "doze-4": [40, 11, -10], "doze-5": [42, 13, -8], "doze-6": [41, 12, -4], "doze-7": [44, 12, 0],
      "idle-0": [45, 11, 0], "idle-1": [44, 11, 0], "idle-2": [46, 10, 0], "idle-3": [44, 11, 0],
      "idle-4": [44, 11, 0], "idle-5": [44, 11, 0], "idle-6": [44, 11, 0], "jump-0": [44, 11, 0],
      "jump-1": [44, 12, 0], "jump-2": [44, 11, 0], "jump-3": [44, 12, 0], "jump-4": [44, 11, 0],
      "look-left-0": [49, 11, 0], "look-left-1": [45, 14, -10], "look-left-2": [41, 11, -8],
      "look-left-3": [38, 13, 0], "look-left-4": [45, 10, 0], "look-left-5": [44, 10, 0],
      "look-left-6": [42, 12, 8], "look-left-7": [42, 13, 8], "look-right-0": [49, 11, 0],
      "look-right-1": [50, 11, 6], "look-right-2": [50, 9, 0], "look-right-3": [49, 10, 0],
      "look-right-4": [47, 11, 0], "look-right-5": [47, 12, 6], "look-right-6": [49, 11, 10],
      "look-right-7": [45, 17, 0], "pondering-0": [41, 9, 0], "pondering-1": [40, 9, 0],
      "pondering-2": [41, 9, 0], "pondering-3": [42, 10, 0], "pondering-4": [41, 9, 0],
      "pondering-5": [40, 11, 0], "talk-0": [38, 11, 0], "talk-1": [40, 10, 0], "talk-2": [41, 9, 0],
      "talk-3": [42, 9, 0], "thinking-0": [44, 14, 0], "thinking-1": [45, 12, 0],
      "thinking-2": [45, 11, 0], "thinking-3": [46, 11, 0], "thinking-4": [46, 11, 0],
      "thinking-5": [45, 12, 0], "walk-0": [54, 13, 0], "walk-1": [54, 13, 0], "walk-2": [52, 15, 0],
      "walk-3": [51, 15, 0], "walk-4": [54, 13, 0], "walk-5": [54, 13, 0], "walk-6": [54, 13, 0],
      "walk-7": [53, 14, 0], "walk-left-0": [35, 13, 0], "walk-left-1": [37, 12, 0],
      "walk-left-2": [36, 12, 0], "walk-left-3": [36, 12, 0], "walk-left-4": [36, 12, 0],
      "walk-left-5": [37, 11, 0], "walk-left-6": [37, 12, 0], "walk-left-7": [37, 12, 0],
      "wave-0": [49, 12, 0], "wave-1": [47, 13, 0], "wave-2": [50, 11, 0], "wave-3": [48, 12, 10],
      "wave-4": [50, 10, 8], "wave-5": [50, 11, 0],
    },
  },
};

// Animations that play frames not named after them (shared or same_as art).
const STRIPS = {
  Tux: {
    idle: ["idle-0", "idle-0", "idle-0", "idle-0"],
    "restless-sitting": ["idle-0", "idle-1", "idle-2", "idle-3", "idle-4", "idle-5"],
    fall: ["jump-2", "jump-3"],
    land: ["jump-3", "jump-4"],
    hold: ["jump-1", "jump-2"],
    react: ["idle-3", "idle-4", "idle-5"],
    sit: ["look-around-0"],
    sleep: ["look-around-2"],
  },
  Cat: {
    grooming: ["idle-0", "idle-1", "idle-2", "idle-3", "idle-4", "idle-5"],
    land: ["land-0", "land-1", "idle-0"],
  },
  "Rubber Duck": {
    "look-right": ["look-right-0", "look-right-1", "look-right-2", "look-right-3", "look-right-4", "look-right-5", "look-right-6", "look-right-7", "look-right-6", "look-right-5", "look-right-4", "look-right-3", "look-right-2", "look-right-1"],
    "look-left": ["look-left-0", "look-left-1", "look-left-2", "look-left-3", "look-left-4", "look-left-5", "look-left-6", "look-left-7", "look-left-6", "look-left-5", "look-left-4", "look-left-3", "look-left-2", "look-left-1"],
    fall: ["jump-2", "jump-3"],
    land: ["jump-3", "jump-4", "idle-0"],
    hold: ["jump-1", "jump-2"],
    react: ["wave-0", "wave-1", "wave-2", "wave-3", "wave-4", "wave-5"],
    sit: ["pondering-0", "pondering-1", "pondering-2", "pondering-3", "pondering-4", "pondering-5"],
    sleep: ["doze-3", "doze-4"],
  },
};
// @end-anchors

const PALETTE = {
  K: "#5c101c",
  R: "#ce2634",
  D: "#a01a28",
  W: "#f6f6fa",
  S: "#ced2de",
  P: "#ffffff",
};

// The brim is arched, so its ends hang down the sides of the crown.
const ROWS = [
  ".............KKK....",
  "............KPPPK...",
  "............KPWPK...",
  "...........KKPPPK...",
  "..........KRRKKKK...",
  ".........KRRRDK.....",
  "........KRRRRDK.....",
  ".......KRRRRRDK.....",
  "......KRRRRRRDDK....",
  ".....KRRRRRRRDDK....",
  "....KRRRRRRRRDDDK...",
  "...KKKKKKKKKKKKKK...",
  "..KWWWWWWWWWWWWSSK..",
  ".KWWWWWWWWWWWWWSSSK.",
  ".KWWSKKKKKKKKKKWSSK.",
  ".KSSK..........KSSK.",
  "..KK............KK..",
];

/**
 * Where the hat goes on frame `frameIndex` of `animation`, for a sprite drawn
 * at `width`x`height`: the hat's box before tilting, and `rot` degrees about
 * its pivot. Null for no hat. The mirror is the caller's and flips box and tilt
 * together, so `rot` is always the authored art's.
 */
export function hatPlacement(character, animation, frameIndex, width, height, enabled) {
  const head = ANCHORS[character];
  if (enabled === false || !head) return null;
  const stem = STRIPS[character]?.[animation]?.[frameIndex] ?? `${animation}-${frameIndex}`;
  const [x, y, rot] = head.frames[stem] ?? head.frames["idle-0"];
  const sx = width / head.art[0];
  const sy = height / head.art[1];
  return {
    x: (x - PIVOT_X * head.scale) * sx,
    y: (y - PIVOT_Y * head.scale) * sy,
    width: HAT_W * head.scale * sx,
    height: HAT_H * head.scale * sy,
    rot,
  };
}

/**
 * The CSS for a `hatPlacement` on a sprite drawn at (spriteX, spriteY). The tilt
 * belongs to the SVG inside the mirrored box, so facing left flips the lean with
 * the head and `rot` is never negated.
 */
export function hatStyle(place, spriteX, spriteY, mirror) {
  return {
    box: {
      transform: `translate(${spriteX + place.x}px, ${spriteY + place.y}px)`,
      scale: `${mirror} 1`,
      width: `${place.width}px`,
      height: `${place.height}px`,
    },
    tilt: `rotate(${place.rot}deg)`,
  };
}

/** The hat as an SVG element of one rect per pixel run, crisp at any scale. */
export function hatSvg() {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", `0 0 ${HAT_W} ${HAT_H}`);
  svg.setAttribute("shape-rendering", "crispEdges");
  ROWS.forEach((row, y) => {
    for (let x = 0; x < row.length; ) {
      let end = x;
      while (end < row.length && row[end] === row[x]) end += 1;
      if (PALETTE[row[x]]) {
        const rect = document.createElementNS(ns, "rect");
        rect.setAttribute("x", x);
        rect.setAttribute("y", y);
        rect.setAttribute("width", end - x);
        rect.setAttribute("height", 1);
        rect.setAttribute("fill", PALETTE[row[x]]);
        svg.appendChild(rect);
      }
      x = end;
    }
  });
  return svg;
}
