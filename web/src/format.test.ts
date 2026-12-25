import { expect, test } from "vitest";
import { toError } from "./api";
import { ago, bytes, clock, days, duration, hue, rule } from "./format";

test("bytes and durations", () => {
  expect([0, 999, 1500, 123_456_789].map(bytes)).toEqual(["0 B", "999 B", "1.5 KB", "123 MB"]);
  expect([4_000, 65_400, 3_725_000].map(duration)).toEqual(["0:04", "1:05", "1:02:05"]);
});

test("relative times", () => {
  const now = 1_000_000_000;
  expect(ago(now + 5000, now)).toBe("just now");
  expect(ago(now - 5 * 60_000, now)).toBe("5 minutes ago");
  expect(ago(now - 3 * 86_400_000, now)).toBe("3 days ago");
});

test("weekday summaries", () => {
  expect(days([5, 4, 3, 2, 1])).toBe("Monday to Friday");
  expect(days([7, 6])).toBe("Weekends");
  expect(days([3, 1])).toBe("Mon, Wed");
});

test("schedule rules read as sentences", () => {
  const weekly = { kind: "weekly", days: [1], valid_from: null, valid_until: null } as const;
  const make = (start_time: string, end_time: string) => rule({ ...weekly, days: [1], start_time, end_time });
  expect(make("09:00", "17:00")).toBe("Mon, 09:00 to 17:00");
  expect(make("22:00", "06:00")).toBe("Mon, 22:00 to 06:00 the next day");
  expect(make("18:00", "00:00")).toBe("Mon, 18:00 to 00:00");
  expect(make("00:00", "00:00")).toBe("Mon, all day");
  expect(rule({ ...weekly, days: [1], start_time: "09:00", end_time: "10:00", valid_until: "2026-03-01" })).toBe(
    "Mon, 09:00 to 10:00, until 1 Mar 2026",
  );
  expect(rule({ kind: "once", start: "2026-12-24T18:00", end: "2026-12-24T23:00" })).toBe("24 Dec 2026, 18:00 to 23:00");
});

test("times use the timezone of the display", () => {
  expect(clock(Date.UTC(2026, 0, 5, 12, 30), "Asia/Tokyo")).toBe("21:30");
});

test("a playlist keeps its colour", () => {
  expect(hue(3)).toBe(hue(11));
});

test("errors keep the message and field from the server", () => {
  const error = toError(422, '{"error":{"code":"invalid","message":"No.","field":"name"}}');
  expect([error.code, error.message, error.field]).toEqual(["invalid", "No.", "name"]);
  expect(toError(502, "<html>").message).toContain("502");
});
