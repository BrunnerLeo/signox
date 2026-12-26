import { afterEach, expect, test, vi } from "vitest";
import { addUploads, dismissUpload, retryUpload, uploadsActive } from "./uploads";

class Request {
  static pending: Request[] = [];
  upload = { onload: () => {} };
  onload = () => {};
  onerror = () => {};
  status = 201;
  responseText = '{"id":7}';
  open() {}
  setRequestHeader() {}
  send() { Request.pending.push(this); }
}

const file = new File(["video"], "screen.mp4", { type: "video/mp4" });

afterEach(() => {
  vi.unstubAllGlobals();
  Request.pending = [];
});

test("a broken proxy response cannot block the next upload", async () => {
  vi.stubGlobal("XMLHttpRequest", Request);
  const ids = addUploads([file, file]);
  await vi.waitFor(() => expect(Request.pending).toHaveLength(1));
  const first = Request.pending[0]!;
  first.responseText = "<html>gateway error</html>";
  first.onload();
  await vi.waitFor(() => expect(Request.pending).toHaveLength(2));
  Request.pending[1]!.onload();
  await vi.waitFor(() => expect(uploadsActive()).toBe(false));
  ids.forEach(dismissUpload);
});

test("retry uses the waiting queue exactly once after a connection loss", async () => {
  vi.stubGlobal("XMLHttpRequest", Request);
  const id = addUploads([file])[0]!;
  await vi.waitFor(() => expect(Request.pending).toHaveLength(1));
  Request.pending[0]!.onerror();
  await vi.waitFor(() => expect(uploadsActive()).toBe(false));
  retryUpload(id);
  retryUpload(id);
  await vi.waitFor(() => expect(Request.pending).toHaveLength(2));
  Request.pending[1]!.onload();
  await vi.waitFor(() => expect(uploadsActive()).toBe(false));
  retryUpload(id);
  expect(uploadsActive()).toBe(false);
  dismissUpload(id);
});
