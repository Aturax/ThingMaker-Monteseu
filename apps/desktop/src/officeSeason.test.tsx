/** The office dresses for the season by the date, and the season brings its own things to do. */
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ACTS, IDLE_MS, SEASON_ACTS, actSpots, useIdleActs, type Move } from "./components/officeActs";
import { officeTheme } from "./components/officeDecor";
import { placeCrew, snowballs } from "./components/OfficeScene";
import type { CrewMember } from "./components/crew";

const member = (key: string, state: CrewMember["state"] = "idle"): CrewMember => ({ key, provider: "claude", role: "coder", name: key, state, status: "", title: "", kind: "helper", model: null, task: "" });
const day = (month: number, date: number) => new Date(2026, month - 1, date, 12);

describe("officeTheme", () => {
  it("is Halloween from 1 October to 2 November", () => {
    expect(officeTheme(day(9, 30))).toBe("none");
    expect(officeTheme(day(10, 1))).toBe("halloween");
    expect(officeTheme(day(10, 31))).toBe("halloween");
    expect(officeTheme(day(11, 2))).toBe("halloween");
    expect(officeTheme(day(11, 3))).toBe("none");
  });

  it("is Christmas from 1 December to 15 January", () => {
    expect(officeTheme(day(11, 30))).toBe("none");
    expect(officeTheme(day(12, 1))).toBe("christmas");
    expect(officeTheme(day(12, 31))).toBe("christmas");
    expect(officeTheme(day(1, 15))).toBe("christmas");
    expect(officeTheme(day(1, 16))).toBe("none");
  });
});

describe("Christmas acts", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("each have a spot to stand at", () => {
    for (const act of SEASON_ACTS.christmas) expect(actSpots(act, 0).length).toBeGreaterThan(0);
  });

  it("are only done when the scene offers them", () => {
    const acts = [...ACTS, ...SEASON_ACTS.christmas];
    // rng just under 1 picks the last act in the list: hanging a bauble on the tree.
    let n = 0;
    const rng = () => (n++ === 0 ? 0 : 0.99);
    const { result } = renderHook(() => useIdleActs([member("a")], [{ x: 28, y: 116 }], 0, [28], { rng, acts }));
    let seen: Move | undefined;
    for (let t = 0; t < 40_000 && !seen?.act; t += 250) {
      act(() => void vi.advanceTimersByTime(t === 0 ? IDLE_MS : 250));
      seen = result.current.a;
    }
    expect(seen?.act).toBe("tree");
  });
});

describe("snowballs", () => {
  const crew = [member("a"), member("b"), member("c")];
  const places = placeCrew(crew);
  const standing = (act: Move["act"], x: number, y: number): Move => ({ x, y, act, walking: false, leg: 0, depth: y });

  it("fly between two robots in the fight", () => {
    const shots = snowballs(crew, places, { a: standing("snowball", 44, 104), b: standing("snowball", 118, 104) });
    expect(shots.map((shot) => [shot.key, shot.target])).toEqual([["a", "b"], ["b", "a"]]);
  });

  it("hit the nearest colleague when only one is fighting", () => {
    const shots = snowballs(crew, places, { c: standing("snowball", places[0]!.x, 104) });
    expect(shots).toHaveLength(1);
    expect(shots[0]!.target).toBe("a");
  });

  it("are not thrown on the way to the fight", () => {
    expect(snowballs(crew, places, { a: { ...standing("snowball", 44, 104), walking: true } })).toEqual([]);
  });
});
