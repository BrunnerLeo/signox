import { expect, test } from "vitest";
import type { Device } from "./api";
import { problemsFirst } from "./devices";

const status = {
  app_version: "0.2.1", os_version: "14", playback: "playing", playlist_id: 1, schedule_id: null, media_id: 1,
  cache_bytes: 0, free_bytes: 0, pending_bytes: 0, sync_error: null,
} as const;
const display = (name: string, values: Partial<Device> = {}): Device => ({
  id: 1, revision: "", name, timezone: null, default_playlist_id: null, rotation: 0, volume: 0, model: "TV",
  paired: true, online: true, last_seen_at: 1, clock_skew_ms: 0, status, preview: null, in_sync: true,
  expected_playlist_id: null, expected_schedule_id: null, ...values,
});
const names = (list: Device[]) => list.map((d) => d.name);

test("displays with a problem come first, the others keep their order", () => {
  const list = [
    display("Café"),
    display("Entrance", { online: false }),
    display("Hall", { in_sync: false }),
    display("Lobby", { status: { ...status, playback: "error" } }),
    display("Studio"),
  ];
  expect(names(problemsFirst(list))).toEqual(["Entrance", "Lobby", "Café", "Hall", "Studio"]);
});

test("sorting leaves the loaded list untouched", () => {
  const list = [display("A"), display("B", { paired: false })];
  problemsFirst(list);
  expect(names(list)).toEqual(["A", "B"]);
});
