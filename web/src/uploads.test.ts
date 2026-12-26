import { afterEach, expect, test, vi } from "vitest";
import { addUploads, clearUploads, dismissUpload, retryUpload, uploadsActive } from "./uploads";
import { setSignedOutHandler } from "./api";

class Request {
  static pending: Request[] = [];
  upload = { onload: () => {} };
  onload = () => {};
  onerror = () => {};
  onabort = () => {};
  abort() { this.onabort(); }
  status = 201;
  responseText = '{"id":7}';
  open() {}
  setRequestHeader() {}
  send() { Request.pending.push(this); }
}

const file = new File(["video"], "screen.mp4", { type: "video/mp4" });

afterEach(() => {
  setSignedOutHandler(() => {});
  vi.unstubAllGlobals();
  Request.pending = [];
});

test("an expired session stops the queue before another account can send it", async () => {
  vi.stubGlobal("XMLHttpRequest", Request);
  const signedOut = vi.fn(clearUploads);
  setSignedOutHandler(signedOut);
  const ids = addUploads([file, file]);
  try {
    await vi.waitFor(() => expect(Request.pending).toHaveLength(1));
    const first = Request.pending[0]!;
    first.status = 401;
    first.responseText = '{"error":{"code":"unauthenticated","message":"Sign in again."}}';
    first.onload();
    await vi.waitFor(() => expect(signedOut).toHaveBeenCalledOnce());
    expect(uploadsActive()).toBe(false);
    ids.forEach(retryUpload);
    expect(Request.pending).toHaveLength(1);
  } finally {
    ids.forEach(dismissUpload);
  }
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
