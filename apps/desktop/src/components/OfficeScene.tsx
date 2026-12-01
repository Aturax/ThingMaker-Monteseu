/**
 * The office: the crew at work, drawn as a pixel-art studio.
 *
 * The lead sits at the head desk; every helper on the team has a desk of its
 * own, and the room is as big as the team: three desks to a row, a row more
 * for every three helpers. A robot with work in flight has its screen lit and
 * a speech bubble saying what it is on; one that is waiting or has finished
 * stays at its desk with the screen dark (the finished ones dimmed), and each
 * desk carries a personal item for its role. Everything comes from the same
 * runtime reports as the activity strip's row — nothing is invented to look
 * busy.
 *
 * The room is a 160 pixel wide grid, 290 tall for three rows of desks (see officeArt). The back (walls,
 * floor, chairs, monitors) is drawn first. Then each desk's top and drawers, and each robot, are drawn
 * by depth: by the line where the desk meets the floor and where the robot's feet are. A seated robot is
 * half behind its desk, one walking past behind a desk is hidden by it, and one walking past in front
 * covers it. Names, bubbles and plates sit in a layer above everything, so no desk can cover what the
 * room is there to say. Scaled with CSS, so every pixel stays crisp.
 */
import { memo, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import type { PlanContent } from "@thingmaker/contracts";
import { t } from "../i18n";
import { TinyBot } from "./TinyBot";
import type { CrewMember } from "./crew";
import { ACTS, SEASON_ACTS, SEAT_DEPTH, useIdleActs, type Act, type Move } from "./officeActs";
import { SeasonDecor, SeasonOverlay, WornSantaHat, officeTheme } from "./officeDecor";
import { Backdrop, CHAIR, CHAIR_COLORS, DESK_FRONT, DESK_H, DESK_ITEMS, DESK_W, MONITOR, ROOM, drawSprite } from "./officeArt";
import { OfficeBoard } from "./OfficeBoard";
import "./office.css";

export { ROOM };

/* ---------- Placement ---------- */

const LEAD_DESK = { x: 80, y: 78 };
const DESKS_PER_ROW = 3;
const FIRST_ROW = 124;
const ROW_GAP = 44;
/** The room was drawn for three rows of desks; the lounge and the walls move with the real number. */
const DRAWN_ROWS = 3;
const DRAWN_HEIGHT = 290;

type Desk = { x: number; y: number };
type Place = { x: number; y: number; desk: Desk };

/** The room for a team: a desk for each helper, three to a row, centred; the lounge below them. */
export function layoutFor(helpers: number) {
  const rows = Math.ceil(helpers / DESKS_PER_ROW);
  const columns = Math.max(1, Math.min(DESKS_PER_ROW, helpers));
  const dy = (rows - DRAWN_ROWS) * ROW_GAP;
  const xs = columns === 3 ? [28, 80, 132] : columns === 2 ? [52, 108] : [80];
  return { rows, columns, dy, h: DRAWN_HEIGHT + dy, xs };
}

/** Where each member of the crew sits: the lead at the head desk, every helper at a desk of its own. */
export function placeCrew(crew: CrewMember[]): Place[] {
  const layout = layoutFor(crew.filter((member) => member.kind !== "lead").length);
  let helper = 0;
  return crew.map((member) => {
    const lead = member.role === "lead" || member.kind === "lead";
    const slot = helper;
    if (!lead) helper += 1;
    const desk: Desk = lead ? LEAD_DESK : { x: layout.xs[slot % layout.columns] as number, y: FIRST_ROW + Math.floor(slot / layout.columns) * ROW_GAP };
    return { x: desk.x, y: desk.y - SEAT_DEPTH, desk };
  });
}

/* ---------- The room ---------- */

const pct = (value: number, of: number) => `${(value / of) * 100}%`;

/** Stacking order for a floor line: the lower in the room, the nearer. A robot on a desk's own line is in
 *  front of it (it has stepped out past it). Kept under the notes layer (see office.css). */
export const deskOrder = (line: number) => 1 + Math.round(line) * 2;
export const botOrder = (depth: number) => 2 + Math.round(depth) * 2;

/** A helper is this fraction of the room's width tall; the lead a little more. */
const BOT_SCALE = 0.13;
const LEAD_SCALE = 0.16;
const FALLBACK_WIDTH = 300;

function useWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(FALLBACK_WIDTH);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    setWidth(el.clientWidth || FALLBACK_WIDTH);
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => setWidth(el.clientWidth || FALLBACK_WIDTH));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return { ref, width };
}

function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

/** What a robot has in mind while it does something: a heart, a nap, a cup, a tune. */
function ActIcon({ act }: { act: Act }) {
  switch (act) {
    case "pet":
      return (
        <svg aria-hidden="true" height="12" shapeRendering="crispEdges" viewBox="0 0 7 6" width="14">
          <path d="M1 0h2v1h1V0h2v1h1v2H6v1H5v1H4v1H3V5H2V4H1V3H0V1h1z" fill="#ff5c8a" />
        </svg>
      );
    case "siesta":
      return <span className="office-act-text">z Z</span>;
    case "hat":
      return <span className="office-act-text">Ho ho!</span>;
    case "snowball":
      return null;
    case "tio":
      // Hitting the tió for presents: one pops out.
      return (
        <svg aria-hidden="true" height="14" shapeRendering="crispEdges" viewBox="0 0 7 7" width="14">
          <path d="M2 0h1v1H2zM4 0h1v1H4zM3 1h1v6H3zM0 4h7v1H0z" fill="#ffcf33" />
          <path d="M0 2h3v2H0zM4 2h3v2H4zM0 5h3v2H0zM4 5h3v2H4z" fill="#e0313b" />
        </svg>
      );
    case "tree":
      // A bauble for the tree.
      return (
        <svg aria-hidden="true" height="14" shapeRendering="crispEdges" viewBox="0 0 5 6" width="12">
          <path d="M2 0h1v1H2z" fill="#ffcf33" />
          <path d="M1 1h3v1H1zM0 2h5v2H0zM1 4h3v1H1z" fill="#e0313b" />
          <path d="M1 2h1v1H1z" fill="#ff9aa0" />
        </svg>
      );
    case "dance":
      return <span className="office-act-text">♪ ♫</span>;
    default:
      return (
        <svg aria-hidden="true" height="14" shapeRendering="crispEdges" viewBox="0 0 8 8" width="14">
          <path d="M3 0h1v2H3zM5 1h1v1H5z" fill="#c9ced9" />
          <path d="M1 3h5v4H1z" fill="#f3f0e6" />
          <path d="M6 4h1v2H6z" fill="#f3f0e6" />
          <path d="M1 3h5v1H1z" fill="#7a4a24" />
        </svg>
      );
  }
}

/** Where a robot is now: off its desk if it has a move, else in its seat. */
const whereIs = (place: Place, move: Move | undefined) => (move ? { x: move.x, y: move.y } : { x: place.x, y: place.y });

/**
 * The snowball fight: every robot standing at a snowball spot throws at a colleague, another robot in the
 * fight when there is one, else the nearest one in the room. Points are at chest height, in room units.
 */
export function snowballs(crew: CrewMember[], places: Place[], moves: Record<string, Move>) {
  const at = crew.map((member, index) => ({ member, ...whereIs(places[index] as Place, moves[member.key]) }));
  const chest = (member: CrewMember, y: number) => y - (member.kind === "lead" ? LEAD_SCALE : BOT_SCALE) * ROOM.w * 0.55;
  const fighting = at.filter(({ member }) => moves[member.key]?.act === "snowball" && !moves[member.key]?.walking);
  return fighting.flatMap((thrower) => {
    const others = at.filter((other) => other.member.key !== thrower.member.key);
    if (!others.length) return [];
    const rivals = others.filter((other) => fighting.includes(other));
    const pool = rivals.length ? rivals : others;
    const target = pool.reduce((best, other) => (Math.hypot(other.x - thrower.x, other.y - thrower.y) < Math.hypot(best.x - thrower.x, best.y - thrower.y) ? other : best));
    return [{ key: thrower.member.key, target: target.member.key, from: { x: thrower.x, y: chest(thrower.member, thrower.y) }, to: { x: target.x, y: chest(target.member, target.y) } }];
  });
}

/** `wall` and `logo` are a person's own images for the big screen and the framed picture, when they chose any.
 *  `plan` is the lead's plan of steps, written on a whiteboard in the lounge while it is out (see OfficeBoard). */
export const OfficeScene = memo(function OfficeScene({ crew, wall = null, logo = null, plan = null }: { crew: CrewMember[]; wall?: string | null; logo?: string | null; plan?: Extract<PlanContent, { planType: "items" }> | null }) {
  const places = placeCrew(crew);
  const layout = layoutFor(crew.filter((member) => member.kind !== "lead").length);
  const { ref, width } = useWidth();
  const theme = officeTheme();
  const acts = useMemo(() => [...ACTS, ...SEASON_ACTS[theme]], [theme]);
  const moves = useIdleActs(crew, places.map((place) => ({ x: place.x, y: place.y })), layout.dy, layout.xs, { enabled: !prefersReducedMotion(), acts });
  const doing = (act: Act) => crew.filter((member) => moves[member.key]?.act === act && !moves[member.key]?.walking);
  const throws = snowballs(crew, places, moves);
  const working = crew.filter((member) => member.state === "working").length;
  // Desks that have a robot to call theirs, lit while it works.
  const desks = places.map((place, index) => ({ ...place.desk, key: crew[index]?.key ?? String(index), on: crew[index]?.state === "working", role: (crew[index]?.role ?? "none") as keyof typeof DESK_ITEMS }));
  const layer = { shapeRendering: "crispEdges" as const, viewBox: `0 0 ${ROOM.w} ${layout.h}`, preserveAspectRatio: "none" as const, "aria-hidden": true };

  return (
    <div aria-label={t("The crew's office: {working} of {total} at work", { working, total: crew.length })} className={`office-scene office-theme-${theme}${doing("hat").length ? " office-hat-taken" : ""}`} ref={ref} role="img" style={{ aspectRatio: `${ROOM.w} / ${layout.h}` }}>
      <svg {...layer} className="office-layer office-back">
        <Backdrop board={!!plan} dy={layout.dy} h={layout.h} logo={logo} wall={wall} />
        <SeasonDecor columns={layout.columns} dy={layout.dy} h={layout.h} rows={layout.rows} theme={theme} />
        {desks.map((desk) => (
          <g className={desk.on ? "office-desk-on" : undefined} key={desk.key}>
            {drawSprite({ ...CHAIR, colors: CHAIR_COLORS[desk.role] }, desk.x - 7, desk.y - DESK_H - 9, `c${desk.key}`)}
            {drawSprite(DESK_ITEMS[desk.role], desk.x - 21, desk.y - DESK_H - 8, `i${desk.key}`)}
            {drawSprite(MONITOR, desk.x + 10, desk.y - DESK_H - 8, `m${desk.key}`, { S: "office-screen" })}
          </g>
        ))}
      </svg>
      {plan && <OfficeBoard dy={layout.dy} h={layout.h} plan={plan} />}
      {crew.map((member, index) => {
        const place = places[index] as Place;
        const lead = member.kind === "lead";
        const move = moves[member.key];
        const at = move ?? place;
        const style: CSSProperties = { left: pct(at.x, ROOM.w), top: pct(at.y, layout.h), zIndex: botOrder(move ? move.depth : place.y), ...(move?.walking ? { transition: `left ${move.leg}s linear, top ${move.leg}s linear` } : {}) };
        return (
          <div className={`office-bot office-bot-${member.state} ${move ? "office-standing" : "office-seated"}`} key={member.key} style={style}>
            <div className={`office-body ${move?.walking ? "office-walking" : ""} ${move?.act ? `office-doing-${move.act}` : ""}`}>
              <TinyBot provider={member.provider} role={member.role} size={Math.round(width * (lead ? LEAD_SCALE : BOT_SCALE))} state={member.state} />
              {move?.act === "hat" && !move.walking && (
                <span className="office-worn-hat-wrap">
                  <WornSantaHat />
                </span>
              )}
            </div>
          </div>
        );
      })}
      {/* Each desk's top and drawers at its own depth, so it is in front of the robots behind it only. */}
      {desks.map((desk) => (
        <svg {...layer} className="office-layer office-desk-front" key={`front-${desk.key}`} style={{ zIndex: deskOrder(desk.y) }}>
          {drawSprite(DESK_FRONT, desk.x - DESK_W / 2, desk.y - DESK_H, `d${desk.key}`)}
        </svg>
      ))}
      <SeasonOverlay h={layout.h} theme={theme} />
      {/* Above everything: what each robot is, and what it is doing. */}
      <div className="office-notes">
        {/* Snowballs, each thrown from a robot in the fight at a colleague, with a splat where it lands. */}
        {throws.map((shot) => {
          const vars = { "--x0": pct(shot.from.x, ROOM.w), "--y0": pct(shot.from.y, layout.h), "--x1": pct(shot.to.x, ROOM.w), "--y1": pct(shot.to.y, layout.h) } as CSSProperties;
          return (
            <span className="office-snowball-shot" key={`ball${shot.key}`}>
              <span className="office-snowball" style={vars}>
                <span className="office-snowball-ball" />
              </span>
              <span className="office-splat" style={{ left: pct(shot.to.x, ROOM.w), top: pct(shot.to.y, layout.h) }} />
            </span>
          );
        })}
        {crew.map((member, index) => {
          const place = places[index] as Place;
          const lead = member.kind === "lead";
          const height = (lead ? LEAD_SCALE : BOT_SCALE) * ROOM.w;
          const bubble = member.state === "working" && !lead ? member.title || member.status : "";
          const move = moves[member.key];
          return (
            <div className={`office-note office-note-${member.state}`} key={member.key} title={[member.name, member.model, member.task || member.title].filter(Boolean).join(" · ")}>
              {bubble && (
                <span className="office-bubble" style={{ left: `clamp(24%, ${pct(place.x, ROOM.w)}, 76%)`, top: pct(place.y - height - 3, layout.h) }}>
                  <span className="office-bubble-text">{bubble}</span>
                </span>
              )}
              {move?.act && !move.walking && (
                <span className="office-act" style={{ left: pct(move.x, ROOM.w), top: pct(move.y - height - 1, layout.h) }}>
                  <ActIcon act={move.act} />
                </span>
              )}
              {/* A plate on the front of its desk. */}
              <span className={`office-plate office-plate-desk ${lead ? "office-plate-lead" : ""}`} style={{ left: pct(place.desk.x, ROOM.w), top: pct(place.desk.y - 7, layout.h) }}>
                <span className="office-plate-name">{member.name}</span>
                <span className="office-plate-status">{member.status}</span>
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
});
