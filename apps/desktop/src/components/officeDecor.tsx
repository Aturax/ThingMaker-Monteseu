/**
 * Seasonal dressing for the office. A layer of its own, drawn over the room's
 * furniture; which season it is comes from the date (see officeTheme):
 * Halloween from 1 October to 2 November, Christmas from 1 December to
 * 15 January, and a plain office the rest of the year.
 *
 * Halloween, as the real studio has it: skull garlands and pumpkin-and-ghost
 * lights across the room, cobwebs in the corners, a witch doll on a column,
 * pumpkins in the aisles and a witch's hat on the sofa.
 *
 * Christmas, as the studio has it: scalloped tinsel with red bows and strings
 * of blinking fairy lights across the room, lights wound round the pink and
 * yellow columns, white snowflakes hanging on threads, a lit tree by the TV
 * with presents under it, stockings, poinsettias, a gnome, the tió with its
 * barretina and plate, and fake snow: drifts on the sills, along the wall and
 * at the columns' feet, and snow falling over the whole room.
 */
import { memo, type CSSProperties, type ReactElement } from "react";
import { PALETTE, ROOM, drawSprite, type Sprite } from "./officeArt";

export type OfficeTheme = "halloween" | "christmas" | "none";

/** The season on a given day, in local time: Halloween 1 Oct – 2 Nov, Christmas 1 Dec – 15 Jan, both inclusive. */
export function officeTheme(now: Date = new Date()): OfficeTheme {
  const month = now.getMonth() + 1;
  const day = now.getDate();
  if (month === 10 || (month === 11 && day <= 2)) return "halloween";
  if (month === 12 || (month === 1 && day <= 15)) return "christmas";
  return "none";
}

const skull = (body: string, eye: string): Sprite => ({
  rows: [".WWW.", "WWWWW", "WKWKW", "WWWWW", ".WKW.", ".W.W."],
  colors: { W: body, K: eye },
});
const SKULL_WHITE = skull("#f3f0e6", "#23232b");
const SKULL_BLACK = skull("#25252d", "#f3f0e6");

const PUMPKIN: Sprite = {
  rows: ["...gg...", ".OOOgOO.", "OOOOOOOO", "OKOOOKOO", "OOOOOOOO", "OKKKKKKO", ".OOOOOO."],
  colors: { O: PALETTE.orange, g: "#3f8f4f", K: "#3a1e08" },
};

const GHOST: Sprite = {
  rows: [".WWWW.", "WWWWWW", "WKWWKW", "WWWWWW", "WWKKWW", "WWWWWW", "WW.WW."],
  colors: { W: "#f6f6fb", K: "#2b2f3a" },
};

const BAT: Sprite = { rows: ["K.....K", "KKKKKKK", ".K.K.K."], colors: { K: "#1b1b24" } };

const WITCH_HAT: Sprite = {
  rows: ["....K....", "...KK....", "...KKK...", "..KKKK...", "..KPPK...", ".KKKKKK..", "KKKKKKKKK"],
  colors: { K: "#1f1f29", P: "#8a4dd0" },
};

const GHOST_PILLOW: Sprite = {
  rows: ["WWWWWW", "WKWWKW", "WPWWPW", "WWKKWW", "WWWWWW", "W.WW.W"],
  colors: { W: "#f6f6fb", K: "#2b2f3a", P: "#f4a6c8" },
};

const WITCH_DOLL: Sprite = {
  rows: [
    "...K....",
    "..KK....",
    ".KKKK...",
    "KKKKKKKK",
    ".OOOOOO.",
    "OOFFFFOO",
    "OOFKFKOO",
    ".OOFFOO.",
    "GKKKKKKG",
    ".KKKKKK.",
    "..KKKK..",
    ".KKKKKK.",
    "KKKKKKKK",
    "P.W..P.W",
  ],
  colors: { K: "#1f1f29", O: "#f07a2a", F: "#e8cfa8", G: "#5fbf5f", P: "#8a4dd0", W: "#f6f6fb" },
};

const SPIDER: Sprite = {
  rows: ["..K..", ".KKK.", "K.K.K"],
  colors: { K: "#1b1b24" },
};

/** A cobweb for a top corner: spokes and two arcs, drawn into the corner. */
function web(size: number): Sprite {
  const rows = Array.from({ length: size }, () => Array<string>(size).fill("."));
  for (let y = 0; y < size; y += 1) {
    for (let x = 0; x < size; x += 1) {
      const radius = Math.round(Math.hypot(x, y));
      if (x === 0 || y === 0 || x === y || (radius === 5 && Math.abs(x - y) < 6) || radius === 10) (rows[y] as string[])[x] = "w";
    }
  }
  return { rows: rows.map((row) => row.join("")), colors: { w: "#e9e7f0" } };
}
const WEB = web(13);

/** A garland: items hung along a sagging string between two points. */
function garland(from: number, to: number, top: number, sag: number, step: number, items: (index: number) => Sprite, key: string, { string: stringColor = "#3a3a44", itemClass }: { string?: string; itemClass?: (index: number) => string } = {}) {
  const mid = (from + to) / 2;
  const half = (to - from) / 2;
  const at = (x: number) => top + Math.round(sag * (1 - ((x - mid) / half) ** 2));
  const string = [];
  for (let x = from; x <= to; x += 1) string.push(<rect fill={stringColor} height="1" key={`${key}s${x}`} width="1" x={x} y={at(x)} />);
  const hung = [];
  let index = 0;
  for (let x = from + 3; x <= to - 4; x += step) {
    const sprite = items(index);
    const drawn = drawSprite(sprite, x, at(x) + 1, `${key}${index}`);
    hung.push(itemClass ? <g className={itemClass(index)} key={`${key}${index}`}>{drawn}</g> : drawn);
    index += 1;
  }
  return (
    <g key={key}>
      {string}
      {hung}
    </g>
  );
}

/** `rows` and `columns` are the desks' layout, `dy` how far the lounge has moved: the decor keeps to the aisles and the lounge. */
export const HalloweenDecor = memo(function HalloweenDecor({ rows, columns, dy }: { rows: number; columns: number; dy: number }) {
  const first = columns === 3 ? 51 : columns === 2 ? 80 : 128;
  const second = columns === 3 ? 102 : columns === 2 ? 80 : 128;
  return (
    <g className="office-halloween">
      {garland(10, 150, 40, 6, 9, (i) => (i % 2 ? SKULL_BLACK : SKULL_WHITE), "skulls")}
      {garland(6, 154, 30, 7, 15, (i) => (i % 3 === 1 ? GHOST : PUMPKIN), "lights")}
      {drawSprite(WEB, 8, 10, "web1")}
      <g transform={`translate(${ROOM.w} 0) scale(-1 1)`}>{drawSprite(WEB, 8, 10, "web2")}</g>
      {drawSprite(SPIDER, 20, 40, "spider")}
      <rect fill="#3a3a44" height="9" width="1" x="22" y="32" />
      <g className="office-bats">
        {drawSprite(BAT, 38, 16, "bat1")}
        {drawSprite(BAT, 112, 14, "bat2")}
        {drawSprite(BAT, 124, 24, "bat3")}
      </g>
      {drawSprite(WITCH_DOLL, 0, 78, "witch")}
      {/* Pumpkins in the aisles between the desks. */}
      <g className="office-glow">
        {rows >= 1 && drawSprite(PUMPKIN, first, 118, "p1")}
        {rows >= 2 && drawSprite(PUMPKIN, second, 162, "p2")}
        {rows >= 3 && drawSprite(PUMPKIN, first, 206, "p3")}
        {drawSprite(PUMPKIN, 140, 100, "p4")}
        <g transform={`translate(0 ${dy})`}>{drawSprite(PUMPKIN, 70, 264, "p5")}</g>
      </g>
      {rows >= 1 && drawSprite(GHOST, second + 1, 120, "g1")}
      {rows >= 2 && drawSprite(GHOST, first, 160, "g2")}
      <g transform={`translate(0 ${dy})`}>
        {drawSprite(WITCH_HAT, 36, 224, "hat")}
        {drawSprite(GHOST_PILLOW, 14, 232, "pillow1")}
        {drawSprite(GHOST_PILLOW, 30, 233, "pillow2")}
      </g>
    </g>
  );
});

/* ---------- Christmas ---------- */

const RED = "#e0313b";
const GREEN = "#2f8f4f";
const GOLD = "#ffcf33";
const SNOW = "#fbfbff";
const BULB_COLORS = ["#ff4d5e", "#ffd23a", "#4dd96a", "#4da3ff", "#ff8de0", "#ffffff"];

const present = (box: string, ribbon: string): Sprite => ({
  rows: ["..Y.Y..", "...Y...", "BBBYBBB", "BBBYBBB", "YYYYYYY", "BBBYBBB", "BBBYBBB"],
  colors: { B: box, Y: ribbon },
});
const PRESENTS = [present(RED, GOLD), present(GREEN, RED), present("#3f6fd8", SNOW), present("#c04fe0", GOLD), present(PALETTE.orange, SNOW)];
const BIG_PRESENT: Sprite = {
  rows: ["...Y.Y...", "....Y....", "BBBBYBBBB", "BBBBYBBBB", "YYYYYYYYY", "BBBBYBBBB", "BBBBYBBBB", "BBBBYBBBB"],
  colors: { B: PALETTE.orange, Y: RED },
};

const SNOWMAN: Sprite = {
  rows: ["..KK..", ".KKKK.", "WWWWWW", "WKWWKW", "WWWOWW", "RRRRRR", "WWWWRW", "WWWKWW", "WWWWWW", ".WWWW."],
  colors: { W: SNOW, K: "#2b2f3a", O: PALETTE.orange, R: RED },
};

/** The table-top gnome with the long red hat. */
const GNOME: Sprite = {
  rows: ["...R.", "..RR.", "..RRR", ".RRRR", ".RRRR", "RRRRR", "FFNFF", "WWWWW", "WWWWW", ".WWW.", "RR.RR"],
  colors: { R: RED, F: "#f0c9a0", N: "#ff8a8a", W: SNOW },
};

const POINSETTIA: Sprite = {
  rows: ["R.R.R", ".RYR.", "RRRRR", ".GRG.", ".TTT.", ".TTT."],
  colors: { R: RED, Y: GOLD, G: GREEN, T: "#b98a5a" },
};

/** The tió: a log with a face, a red barretina, a plaid blanket on its back and stick legs. */
const TIO: Sprite = {
  rows: [
    "............RR..",
    "...........RRRR.",
    ".PPPPPPPP.KKKKK.",
    "PPgPPgPPPbfFFFFf",
    "ggggggggg.FKFKFf",
    "PPgPPgPPPbFFNFFf",
    "PPgPPgPPPbFKKKFf",
    "bbbbbbbbbbfFFFf.",
    ".bbBbbbBbb.fff..",
    "..L.....L..L....",
    "..L.....L...L...",
    ".L.......L...L..",
  ],
  colors: { R: RED, K: "#1b1b24", P: "#c8282e", g: "#1f6f3a", b: "#6b4a2b", B: "#4f3520", F: "#efcf9a", f: "#c99a5e", N: "#ff5a3a", L: "#d8b27a" },
};
const PLATE: Sprite = { rows: [".WWWWWWW.", "WWwwwwwWW", ".WWWWWWW."], colors: { W: "#ffffff", w: "#e9e9ee" } };

const stocking = (sock: string): Sprite => ({ rows: ["WWW..", "SSS..", "SSS..", "SSSSS", ".SSSS"], colors: { W: SNOW, S: sock } });

const SANTA_HAT: Sprite = {
  rows: ["......WW", ".....RWW", "....RRR.", "...RRRR.", "..RRRRR.", ".RRRRRR.", "WWWWWWWW"],
  colors: { R: RED, W: SNOW },
};

const cushion = (base: string): Sprite => ({
  rows: ["BBBBBB", "BWBBWB", "BBWWBB", "BBWWBB", "BWBBWB", "BBBBBB"],
  colors: { B: base, W: SNOW },
});

const BOW: Sprite = { rows: ["RR.RR", "RRRRR", ".R.R."], colors: { R: RED } };

const ORNAMENT: Sprite = {
  rows: ["...W...", ".W.W.W.", "..WWW..", "WWWWWWW", "..WWW..", ".W.W.W.", "...W..."],
  colors: { W: SNOW },
};

/** The tree by the TV, as in the studio: dark green, red baubles, a gold star and a skirt of snow. Lights are added separately so they can twinkle. */
const TREE_W = 19;
const TREE: Sprite = (() => {
  const rows: string[] = [];
  const widths = [1, 3, 3, 5, 7, 5, 7, 9, 11, 7, 9, 11, 13, 15, 11, 13, 15, 17, 19];
  rows.push("........YYY........".slice(0, TREE_W));
  widths.forEach((w, i) => {
    const pad = (TREE_W - w) / 2;
    let row = ".".repeat(pad) + "G".repeat(w) + ".".repeat(pad);
    // Shade the right side and hang a red bauble now and then.
    row = row.split("").map((c, x) => (c === "G" && x > TREE_W / 2 + 1 && (x + i) % 3 === 0 ? "g" : c)).join("");
    if (i > 2 && i % 3 === 1) row = row.split("").map((c, x) => (c !== "." && (x * 7 + i * 3) % 11 === 0 ? "R" : c)).join("");
    rows.push(row);
  });
  rows.push("........TTT........", "...WWWWWWWWWWWWW...", ".WWWWWWWWWWWWWWWWW.");
  return { rows, colors: { Y: GOLD, G: "#1f7a3e", g: "#16602f", R: RED, T: "#7a4a24", W: SNOW } };
})();
/** Where the tree's lights sit, relative to the tree. */
const TREE_LIGHTS: [number, number][] = [
  [9, 4], [8, 7], [10, 9], [7, 10], [11, 11], [6, 13], [12, 14], [9, 15], [5, 16], [13, 17], [8, 18], [11, 19], [3, 19], [15, 19],
];

/** A scalloped swag: `fn(x, y)` is called for every point along it, hanging from `points`. */
function swag(from: number, to: number, top: number, span: number, sag: number, fn: (x: number, y: number) => void) {
  for (let x = from; x <= to; x += 1) {
    const t = ((x - from) % span) / span;
    fn(x, top + Math.round(sag * Math.sin(Math.PI * t)));
  }
}

/** Fluffy tinsel, three pixels deep, flecked with lighter green and red, with a red bow at every hanging point. */
function tinsel(from: number, to: number, top: number, span: number, sag: number, key: string) {
  const bits: ReactElement[] = [];
  const shades = ["#2f8f4f", "#1f6f3a", "#4fbf6a", "#2f8f4f", "#3aa65a"];
  swag(from, to, top, span, sag, (x, y) => {
    for (let d = -1; d <= 1; d += 1) {
      const n = (x * 13 + d * 7) % 17;
      const fill = n === 0 ? RED : n === 5 ? "#d9f7c0" : (shades[(x + d * 2) % shades.length] as string);
      bits.push(<rect className={n === 5 ? "office-sparkle" : undefined} fill={fill} height="1" key={`${key}${x},${d}`} width="1" x={x} y={y + d} />);
    }
  });
  const bows = [];
  for (let x = from; x <= to; x += span) bows.push(drawSprite(BOW, x - 2, top - 2, `${key}bow${x}`));
  return (
    <g key={key}>
      {bits}
      {bows}
    </g>
  );
}

/** One fairy-light bulb, in one of three blinking phases. */
function bulbAt(x: number, y: number, index: number, key: string, colors = BULB_COLORS) {
  return <rect className={`office-bulb office-bulb-${index % 3}`} fill={colors[index % colors.length]} height="2" key={key} width="2" x={x} y={y} />;
}

/** A string of fairy lights in scallops. */
function fairyLights(from: number, to: number, top: number, span: number, sag: number, key: string) {
  const wire: ReactElement[] = [];
  const bulbs: ReactElement[] = [];
  let index = 0;
  swag(from, to, top, span, sag, (x, y) => {
    wire.push(<rect fill="#4a4a55" height="1" key={`${key}w${x}`} width="1" x={x} y={y} />);
    if ((x - from) % 5 === 2) {
      bulbs.push(bulbAt(x, y + 1, index, `${key}b${x}`));
      index += 1;
    }
  });
  return (
    <g key={key}>
      {wire}
      {bulbs}
    </g>
  );
}

/** Lights wound round a column from the ceiling to the floor, as on the studio's pink and yellow columns. */
function columnLights(x0: number, bottom: number, colors: string[], key: string) {
  const wire: ReactElement[] = [];
  const bulbs: ReactElement[] = [];
  let index = 0;
  for (let y = 12; y < bottom - 2; y += 1) {
    const phase = (y - 12) % 14;
    const x = x0 + (phase < 7 ? phase : 13 - phase);
    wire.push(<rect fill="#f4efe2" height="1" key={`${key}w${y}`} opacity="0.35" width="1" x={x} y={y} />);
    if ((y - 12) % 5 === 0) {
      bulbs.push(bulbAt(Math.min(x, x0 + 6), y, index, `${key}b${y}`, colors));
      index += 1;
    }
  }
  return (
    <g key={key}>
      {wire}
      {bulbs}
    </g>
  );
}

/** A drift of fake snow: a bumpy white band `depth` pixels deep at most. */
function drift(from: number, to: number, base: number, depth: number, key: string) {
  const cols = [];
  for (let x = from; x < to; x += 1) {
    const height = 1 + Math.round(((Math.sin(x * 0.9) + Math.sin(x * 0.37 + 1)) / 2 + 0.5) * (depth - 1));
    cols.push(<rect fill={SNOW} height={height} key={`${key}${x}`} width="1" x={x} y={base - height} />);
    if (x % 3 === 0) cols.push(<rect fill="#dfe8f5" height="1" key={`${key}s${x}`} width="1" x={x} y={base - 1} />);
  }
  return <g key={key}>{cols}</g>;
}

/** Snowflake ornaments hanging from the ceiling on threads, swaying. */
const ORNAMENTS: [number, number][] = [[44, 14], [112, 16], [24, 54], [100, 56], [64, 58]];

export const ChristmasDecor = memo(function ChristmasDecor({ rows, columns, dy, h }: { rows: number; columns: number; dy: number; h: number }) {
  const first = columns === 3 ? 51 : columns === 2 ? 80 : 128;
  const second = columns === 3 ? 102 : columns === 2 ? 80 : 128;
  const columnBottom = h - 68;
  return (
    <g className="office-christmas">
      {/* Snow on the window sills and the TV, and a drift along the foot of the wall. */}
      {drift(15, 35, 32, 2, "sill1")}
      {drift(125, 145, 32, 2, "sill2")}
      {drift(54, 106, 13, 2, "tv")}
      {/* Stockings hung under the framed picture, a poinsettia on each sill. */}
      {drawSprite(stocking(RED), 36, 32, "st1")}
      {drawSprite(stocking(GREEN), 41, 33, "st2")}
      {drawSprite(stocking(RED), 46, 32, "st3")}
      {drawSprite(POINSETTIA, 30, 26, "poin1")}
      {drawSprite(POINSETTIA, 126, 26, "poin2")}
      {/* Lights wound round both columns, with snow heaped at their feet. */}
      {columnLights(0, columnBottom, ["#4d7bff", "#ffffff", "#7aa8ff"], "colL")}
      {columnLights(152, columnBottom, BULB_COLORS, "colR")}
      {drift(0, 12, columnBottom + 2, 4, "baseL")}
      {drift(148, 160, columnBottom + 2, 4, "baseR")}
      {/* Swags of tinsel and fairy lights across the room. */}
      {fairyLights(8, 152, 23, 24, 6, "lights1")}
      {tinsel(8, 152, 40, 24, 5, "tinsel")}
      {fairyLights(8, 152, 47, 36, 5, "lights2")}
      {/* White snowflakes on threads. */}
      {ORNAMENTS.map(([x, y], i) => {
        // The high ones hang from the ceiling, the low ones from the tinsel.
        const from = y > 40 ? 43 : 10;
        return (
          <g className={`office-sway office-sway-${i % 2}`} key={`orn${i}`} style={{ transformOrigin: `${x + 3}px ${from}px` }}>
            <rect fill="#d9d9e2" height={y - from} width="1" x={x + 3} y={from} />
            {drawSprite(ORNAMENT, x, y, `ornament${i}`)}
          </g>
        );
      })}
      {/* The tree by the TV, lit, with presents underneath. */}
      <g className="office-tree">{drawSprite(TREE, 124, 43, "tree")}</g>
      {TREE_LIGHTS.map(([x, y], i) => bulbAt(124 + x - 1, 43 + y, i, `tl${i}`))}
      <g className="office-star">
        <rect fill="#fff6b0" height="1" width="1" x={124 + 9} y={43} />
      </g>
      {drawSprite(PRESENTS[0] as Sprite, 118, 60, "tp1")}
      {drawSprite(BIG_PRESENT, 139, 58, "tp2")}
      {drawSprite(PRESENTS[2] as Sprite, 130, 63, "tp3")}
      {/* The tió, with its plate, waiting for Christmas. */}
      {drawSprite(TIO, 12, 78, "tio")}
      {drawSprite(PLATE, 26, 89, "plate")}
      {/* Presents, snowmen and a gnome in the aisles between the desks. */}
      {rows >= 1 && drawSprite(PRESENTS[1] as Sprite, first, 118, "p1")}
      {rows >= 2 && drawSprite(PRESENTS[3] as Sprite, second, 162, "p2")}
      {rows >= 3 && drawSprite(PRESENTS[4] as Sprite, first, 206, "p3")}
      {rows >= 1 && drawSprite(GNOME, second + 1, 117, "gnome")}
      {rows >= 2 && drawSprite(SNOWMAN, first, 158, "s2")}
      {rows >= 3 && drawSprite(SNOWMAN, second, 202, "s3")}
      <g transform={`translate(0 ${dy})`}>
        {/* Gone from the sofa while a robot has it on (see .office-hat-taken). */}
        <g className="office-sofa-hat">{drawSprite(SANTA_HAT, 36, 224, "hat")}</g>
        {drawSprite(cushion(RED), 14, 232, "cushion1")}
        {drawSprite(cushion(GREEN), 30, 233, "cushion2")}
        {drawSprite(POINSETTIA, 112, 216, "poin3")}
        {drawSprite(PRESENTS[0] as Sprite, 70, 278, "p5")}
        {drawSprite(PRESENTS[2] as Sprite, 78, 279, "p6")}
        {/* Snow heaped in the lounge's corners. */}
        {drift(7, 22, 288, 4, "rugL")}
        {drift(138, 153, 288, 4, "rugR")}
      </g>
    </g>
  );
});

/** Snow falling over the whole room, robots and desks included: a layer of its own above them. */
const FALLING = Array.from({ length: 60 }, (_, i) => ({
  x: (i * 53 + 7) % 158,
  size: i % 4 === 0 ? 2 : 1,
  duration: 9 + ((i * 7) % 8),
  delay: -((i * 37) % 160) / 10,
  sway: i % 2,
}));

export const SnowOverlay = memo(function SnowOverlay({ h }: { h: number }) {
  return (
    <svg aria-hidden="true" className="office-layer office-snowfall" preserveAspectRatio="none" shapeRendering="crispEdges" style={{ "--fall": `${h + 8}px` } as CSSProperties} viewBox={`0 0 ${ROOM.w} ${h}`}>
      {FALLING.map((flake, i) => (
        <g className="office-flake" key={i} style={{ animationDuration: `${flake.duration}s`, animationDelay: `${flake.delay}s` }}>
          <rect className={`office-flake-sway office-sway-${flake.sway}`} fill={SNOW} height={flake.size} opacity={flake.size === 2 ? 0.95 : 0.8} width={flake.size} x={flake.x} y={-4} />
        </g>
      ))}
    </svg>
  );
});

/** The decor for the current season, or nothing. */
export function SeasonDecor({ theme, ...props }: { theme: OfficeTheme; rows: number; columns: number; dy: number; h: number }) {
  if (theme === "halloween") return <HalloweenDecor {...props} />;
  if (theme === "christmas") return <ChristmasDecor {...props} />;
  return null;
}

/** What the season puts above the robots (Christmas: falling snow). */
export function SeasonOverlay({ theme, h }: { theme: OfficeTheme; h: number }) {
  return theme === "christmas" ? <SnowOverlay h={h} /> : null;
}

/** The Santa hat a robot wears while it has it on: the sofa's hat, at the size of the robot's head. */
export function WornSantaHat() {
  return (
    <svg aria-hidden="true" className="office-worn-hat" shapeRendering="crispEdges" viewBox="0 0 8 7">
      {drawSprite(SANTA_HAT, 0, 0, "worn")}
    </svg>
  );
}
