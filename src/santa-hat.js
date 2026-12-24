// Holiday Special Edition: a pixel-art Santa hat drawn over the Characters
// whose heads were measured for it. Offsets are in the Character's own frame
// pixels: `cx` is the brim's centre, `by` the brim's bottom edge.

const HAT_W = 20;
const HAT_H = 15;

// [frame width, frame height, cx, by, hat scale]
const ANCHORS = {
  "Buddy Bot": [90, 90, 44, 20, 2],
  Tux: [111, 110, 56, 36, 2],
  Cat: [113, 110, 57, 24, 2],
  "Rubber Duck": [97, 107, 45, 18, 2],
};

const PALETTE = {
  K: "#5c101c",
  R: "#ce2634",
  D: "#a01a28",
  W: "#f6f6fa",
  S: "#ced2de",
  P: "#ffffff",
};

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
  "....KRRRRRRRRDDK....",
  "...KRRRRRRRRRDDDK...",
  "..KWWWWWWWWWWWWSSK..",
  "..KWWSWWWWWWWSSSSK..",
  "..KKKKKKKKKKKKKKKK..",
];

/** Where the hat goes on a sprite drawn at `width`x`height`, or null for no hat. */
export function hatPlacement(character, width, height, enabled) {
  const anchor = ANCHORS[character];
  if (enabled === false || !anchor) return null;
  const [artW, artH, cx, by, scale] = anchor;
  const sx = width / artW;
  const sy = height / artH;
  const w = HAT_W * scale;
  const h = HAT_H * scale;
  return { x: (cx - w / 2) * sx, y: (by - h) * sy, width: w * sx, height: h * sy };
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
