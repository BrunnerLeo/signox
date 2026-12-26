import { expect, test } from "vitest";
import { describe, filterMedia, type LibraryFilter } from "./library";
import type { Media } from "./api";

const files = [
  { id: 1, name: "Tour 10.mp4", kind: "video", used_in: [], size: 33 },
  { id: 2, name: "Tour 2.mp4", kind: "video", used_in: ["Entry Hall"], size: 44 },
  { id: 3, name: "Tour.png", kind: "image", used_in: [], size: 22 },
] as Media[];

const find = (options: Partial<LibraryFilter>) =>
  filterMedia(files, { query: "", kind: "", unused: false, sort: "recent", ...options }).map((m) => m.id);

test("the library labels both new and older WebM uploads", () => {
  for (const codec of ["V_VP8", "V_VP9", "V_AV1", null]) {
    expect(describe({ ...files[0]!, duration_ms: null, codec })).toContain("WebM");
  }
});

test("search includes playlists and respects both media and usage filters", () => {
  expect(find({ query: "  HALL\t" })).toEqual([2]);
  expect(find({ query: "  tour", kind: "video", unused: true })).toEqual([1]);
  expect(find({ query: "entry", unused: true })).toEqual([]);
  expect(find({ kind: "image", unused: true })).toEqual([3]);
});

test("size and natural name order preserve the server's newest-first list", () => {
  expect(find({ sort: "size" })).toEqual([2, 1, 3]);
  expect(find({ sort: "name", kind: "video" })).toEqual([2, 1]);
  expect(find({})).toEqual([1, 2, 3]);
});
