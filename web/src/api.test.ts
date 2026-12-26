import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { api, setSignedOutHandler } from "./api";

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  setSignedOutHandler(() => {});
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

test("a read that stalls after its headers times out and releases the timer", async () => {
  vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => new Response(new ReadableStream({
    start(body) {
      init.signal!.addEventListener("abort", () => body.error(init.signal!.reason), { once: true });
    },
  })));
  const result = expect(api.devices()).rejects.toMatchObject({ code: "timeout" });
  await vi.advanceTimersByTimeAsync(30_000);
  await result;
  expect(vi.getTimerCount()).toBe(0);
});

test("the read deadline leaves a slow settings write alone", async () => {
  vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
    await new Promise((resolve) => setTimeout(resolve, 35_000));
    expect(init.signal?.aborted).toBeFalsy();
    return Response.json({ revision: "saved" });
  });
  const result = api.saveSettings({ timezone: "UTC" });
  await vi.advanceTimersByTimeAsync(35_000);
  await expect(result).resolves.toMatchObject({ revision: "saved" });
  expect(vi.getTimerCount()).toBe(0);
});

test("malformed data and expired sessions keep distinct errors and release timers", async () => {
  const signedOut = vi.fn();
  setSignedOutHandler(signedOut);
  vi.stubGlobal("fetch", vi.fn()
    .mockResolvedValueOnce(new Response("incomplete"))
    .mockResolvedValueOnce(Response.json({ error: { code: "unauthenticated", message: "Sign in." } }, { status: 401 })));
  await expect(api.settings()).rejects.toMatchObject({ code: "unexpected" });
  expect(signedOut).not.toHaveBeenCalled();
  await expect(api.settings()).rejects.toMatchObject({ status: 401, code: "unauthenticated" });
  expect(signedOut).toHaveBeenCalledOnce();
  expect(vi.getTimerCount()).toBe(0);
});
