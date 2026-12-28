import { expect, test } from "vitest";
import type { Rule } from "./api";
import { axisTicks, changes, hourTicks, weekSpans } from "./guide";

const weekly = (days: number[], start_time: string, end_time: string): Rule => ({
  kind: "weekly",
  days,
  start_time,
  end_time,
  valid_from: null,
  valid_until: null,
});
const hours = (rule: Rule) => weekSpans(rule).map((s) => [s.from, s.to].map((n) => Math.round(n * 168 * 100) / 100));

test("weekly rules on the week axis", () => {
  expect(hours(weekly([1, 7], "09:00", "17:30"))).toEqual([[9, 17.5], [153, 161.5]]);
  expect(hours(weekly([1], "00:00", "00:00"))).toEqual([[0, 24]]);
  expect(hours({ kind: "once", start: "2026-01-01T10:00", end: "2026-01-01T11:00" })).toEqual([]);
});

test("a rule that runs past Sunday midnight continues on Monday", () => {
  expect(hours(weekly([7], "22:00", "02:00"))).toEqual([[166, 168], [0, 2]]);
});

test("hour ticks follow the zone, also with a half-hour offset", () => {
  const start = Date.UTC(2026, 0, 5, 1, 10);
  const labels = (zone: string) => hourTicks(start, start + 6 * 3_600_000, zone, 3).map((t) => t.label);
  expect(labels("UTC")).toEqual(["03:00", "06:00"]);
  expect(labels("Asia/Kolkata")).toEqual(["09:00", "12:00"]);
});

test("the first mark leaves room for the current time on a small phone", () => {
  // The axis of a card is 264 px wide at 320 px, and the time about 42 px.
  const first = (minutes: number) => axisTicks(Date.UTC(2026, 0, 5, 14, minutes), 24, "UTC", 6)[0]!;
  expect(first(45).label).toBe("00:00");
  expect(first(45).at * 264).toBeGreaterThan(46);
  expect(axisTicks(Date.UTC(2026, 0, 5, 13, 0), 24, "UTC", 6)[0]!.label).toBe("18:00");
});

test("coming changes as a sentence", () => {
  const segments = [1, 2, 2, 1, 3, 1, 2].map((playlist_id, i) => ({ start_ms: i, end_ms: i + 1, schedule_id: null, playlist_id }));
  const say = (n: number) => changes(segments.slice(0, n), (id) => `P${id}`, (ms) => `t${ms}`);
  expect(say(1)).toBe("");
  expect(say(4)).toBe("Next: P2 at t1, P1 at t3");
  expect(say(6)).toBe("Next: P2 at t1, P1 at t3, P3 at t4, and 1 more change");
  expect(say(7)).toBe("Next: P2 at t1, P1 at t3, P3 at t4, and 2 more changes");
});
