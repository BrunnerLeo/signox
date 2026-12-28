// Exercise the compiled dashboard against a fresh CMS and the installed Chrome.
// No additional browser download or permanent data directory is required.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { test } from "node:test";
import { setTimeout as wait } from "node:timers/promises";
import { chromium } from "playwright-core";

const root = resolve(import.meta.dirname, "../..");

async function freePort() {
  const socket = createServer();
  socket.listen(0, "127.0.0.1");
  await once(socket, "listening");
  const { port } = socket.address();
  socket.close();
  await once(socket, "close");
  return port;
}

async function checkWidth(page, width) {
  await page.setViewportSize({ width, height: 812 });
  await page.evaluate(() => document.fonts.ready);
  const viewport = await page.evaluate(() => document.documentElement.scrollWidth);
  assert.equal(viewport, width, `page overflows the ${width}px viewport`);
  for (const link of await page.getByRole("navigation").getByRole("link").all()) {
    const bounds = await link.boundingBox();
    assert.ok(bounds && bounds.x >= 0 && bounds.x + bounds.width <= width, `clipped ${await link.innerText()}`);
  }
}

// Inspect the names computed by the browser. Label text in the DOM alone
// does not prove that the control is named in the accessibility tree.
async function checkControls(page, section) {
  const cdp = await page.context().newCDPSession(page);
  try {
    const { nodes } = await cdp.send("Accessibility.getFullAXTree");
    const roles = new Set(["button", "checkbox", "combobox", "dialog", "link", "progressbar",
      "radio", "searchbox", "slider", "spinbutton", "switch", "textbox"]);
    const controls = nodes.filter((n) => !n.ignored && roles.has(n.role?.value));
    assert.ok(controls.length, `missing accessibility tree on ${section}`);
    const unnamed = controls.filter((n) => !n.name?.value?.trim()).map((n) => n.role.value);
    assert.deepEqual(unnamed, [], `unnamed controls on ${section}: ${unnamed}`);
  } finally {
    await cdp.detach();
  }
}

async function dashboard(action) {
  const address = `127.0.0.1:${await freePort()}`;
  const base = `http://${address}`;
  const data = await mkdtemp(resolve(tmpdir(), "signox-browser-"));
  const password = randomBytes(20).toString("hex");
  const server = spawn(resolve(root, "target/debug/signox-server"), [], {
    env: { SIGNOX_LISTEN: address, SIGNOX_DATA_DIR: data, SIGNOX_WEB_DIR: resolve(root, "web/dist"),
      SIGNOX_ADMIN_PASSWORD: password, SIGNOX_FFMPEG: "off", SIGNOX_MAX_UPLOAD_MB: "1" },
    stdio: "ignore",
  });
  let browser;
  try {
    for (let i = 0; i < 150; i++) {
      if (server.exitCode !== null) throw new Error("CMS process exited");
      if ((await fetch(base + "/healthz").catch(() => null))?.ok) break;
      await wait(100);
    }
    const executablePath = process.env.CHROME_BIN;
    browser = await chromium.launch(executablePath ? { executablePath } : { channel: "chrome" });
    const context = await browser.newContext();
    const page = await context.newPage();
    await page.clock.install();
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    page.setDefaultTimeout(7500);
    const button = (name) => page.getByRole("button", { name, exact: true });
    const field = (name) => page.getByLabel(name, { exact: true });
    await page.goto(base + "/#/library");
    await field("Username").fill("admin");
    await checkControls(page, "sign in");
    await field("Password").fill(password);
    await button("Sign in").click();
    await button("Upload files").waitFor({ state: "attached" });
    const post = async (path, data) => {
      const result = await page.request.post(base + "/api/" + path, { data, headers: { "x-signox-request": "1" } });
      assert.equal(result.ok(), true, path);
      return result.json();
    };
    await action({ page, base, password, post, field, button });
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    if (server.exitCode === null && server.kill()) await once(server, "exit");
    await rm(data, { recursive: true, force: true });
  }
}

test("responsive dashboard, accessible controls, uploads, concurrent edits and accounts", { timeout: 60_000 },
  () => dashboard(async ({ page, base, password, post, field, button }) => {
    const sent = [];
    page.on("request", (r) => {
      if (r.method() === "POST" && new URL(r.url()).pathname === "/api/media") sent.push(r.url());
    });
    await button("Upload files").setInputFiles({
      name: "oversized.mp4", mimeType: "video/mp4", buffer: Buffer.alloc(1024 * 1024 + 1),
    });
    await page.getByRole("alert").filter({ hasText: /upload limit/i }).waitFor();
    assert.deepEqual(sent, []);
    await button("Dismiss oversized.mp4").click();
    await button("Upload files").setInputFiles(["poster.jpg", "red-2s.mp4"].map((n) => resolve(root, "testdata/media", n)));
    await page.getByText(/^2 files ·/).waitFor();
    assert.equal(sent.length, 2);
    for (const width of [320, 375, 768, 1280]) await checkWidth(page, width);
    await checkControls(page, "library");
    await field("Search files or playlists").fill("RED");
    await page.getByText(/^1 of 2 files/).waitFor();
    await field("Media type").selectOption("image");
    await page.getByText("No files match these filters.").waitFor();
    await button("Clear filters").click();
    await page.getByText(/^2 files ·/).waitFor();

    // Populate the wall through the real player and admin APIs using this
    // browser's session. A refresh should fetch neither video nor library.
    const files = await (await page.request.get(base + "/api/media")).json();
    const [file] = files;
    const poster = files.find((item) => item.mime === "image/jpeg");
    assert.ok(poster?.has_thumbnail);
    // Keep an ordinary tab without Playwright request interception, which
    // itself disables the HTTP cache. Its cookie follows the main tab.
    const previews = await page.context().newPage();
    await previews.goto(base + "/#/library");
    const fetchImages = () => previews.evaluate(async (id) => Promise.all(
      ["content", "thumbnail"].map(async (kind) => {
        const reply = await fetch(`/api/media/${id}/${kind}`);
        await reply.arrayBuffer();
        return reply.status;
      }),
    ), poster.id);
    assert.deepEqual(await fetchImages(), [200, 200]);
    const playlist = await post("playlists", { name: "Lobby", items: [{ media_id: file.id }] });
    const scheduled = await post("schedules", {
      name: "Morning", playlist_id: playlist.id, priority: 10, all_devices: true, enabled: true,
      rule: { kind: "weekly", days: [1, 2, 3, 4, 5], start_time: "09:00", end_time: "11:00" },
    });
    for (const name of ["North", "South"]) {
      const pairing = await post("device/pairing", { model: "TV" });
      await post("devices/pair", { name, code: pairing.code });
    }
    const requests = [];
    page.on("request", (r) => requests.push(new URL(r.url()).pathname));
    await page.getByRole("link", { name: "Displays", exact: true }).click();
    await page.locator(".wall .plan").nth(1).waitFor();
    await checkControls(page, "displays");
    for (const width of [320, 375, 768, 1280]) await checkWidth(page, width);

    // The chosen view survives a reload, and both views name every display.
    await page.getByRole("radio", { name: "Timeline" }).check();
    await page.locator(".guide .plan").nth(1).waitFor();
    await checkControls(page, "displays as a timeline");
    for (const width of [320, 1280]) await checkWidth(page, width);
    requests.length = 0;
    await page.reload();
    await page.locator(".guide .plan").nth(1).waitFor();
    await page.getByRole("radio", { name: "Wall" }).check();
    await page.locator(".wall .plan").nth(1).waitFor();
    const refresh = page.waitForResponse((response) => new URL(response.url()).pathname === "/api/devices");
    await page.clock.fastForward(11_000);
    await refresh;
    assert.equal(requests.filter((p) => p === "/api/devices/timelines").length, 1);
    assert.equal(requests.filter((p) => p === "/api/media" || p.endsWith("/timeline")).length, 0);

    // A background poll must not replace a draft or refresh its revision.
    await page.getByRole("link", { name: /North/ }).first().click();
    await field("Name").fill("Local draft");
    await checkControls(page, "display editor");
    const path = "/api/devices/" + new URL(page.url()).hash.split("/").pop();
    const saved = await (await page.request.get(base + path)).json();
    const other = await page.request.put(base + path, {
      data: { ...saved, name: "Remote edit" }, headers: { "x-signox-request": "1" },
    });
    assert.ok(other.ok());
    const poll = page.waitForResponse((response) => new URL(response.url()).pathname === path);
    await page.clock.fastForward(11_000);
    await poll;
    await page.getByRole("heading", { name: "Remote edit" }).waitFor();
    assert.equal(await field("Name").inputValue(), "Local draft");
    await button("Save display").click();
    await page.getByRole("alert").filter({ hasText: "changed while you were editing" }).waitFor();
    assert.equal((await (await page.request.get(base + path)).json()).name, "Remote edit");
    await page.getByRole("navigation").getByRole("link", { name: "Playlists" }).click();
    await page.getByRole("link", { name: /Lobby/ }).waitFor();
    await checkControls(page, "playlists");
    await page.getByRole("link", { name: /Lobby/ }).click();
    await field("Name").waitFor();
    await checkControls(page, "playlist editor");
    await checkWidth(page, 320);

    // Keep an actionable error in the accessibility tree until dismissed.
    await page.getByRole("link", { name: "Schedules" }).click();
    const toggle = page.getByRole("switch", { name: "Morning is active" });
    await toggle.waitFor();
    await checkControls(page, "schedules");
    await page.route(`**/api/schedules/${scheduled.id}`, (route) => route.fulfill({
      status: 409, json: { error: { code: "changed", message: "Refresh this schedule." } },
    }), { times: 1 });
    await toggle.click();
    await page.getByText("Refresh this schedule.").waitFor();
    await page.clock.fastForward(10_000);
    assert.equal(await page.getByRole("alert").filter({ hasText: "Refresh this schedule." }).count(), 1);
    await button("Dismiss error").click();
    await page.getByText("Refresh this schedule.").waitFor({ state: "hidden" });
    const patch = page.waitForRequest((request) => request.method() === "PATCH");
    await toggle.click();
    assert.deepEqual((await patch).postDataJSON(), { enabled: false });
    await page.locator("li.off").getByRole("button", { name: /Morning/ }).click();
    await field("Name").fill("Unsaved schedule");
    await checkControls(page, "schedule editor");
    const changed = await page.request.patch(base + "/api/schedules/" + scheduled.id, {
      data: { enabled: true }, headers: { "x-signox-request": "1" },
    });
    assert.ok(changed.ok());
    await button("Save schedule").click();
    await page.getByRole("alert").filter({ hasText: "changed while you were editing" }).waitFor();
    assert.equal(await field("Name").inputValue(), "Unsaved schedule");
    const [current] = await (await page.request.get(base + "/api/schedules")).json();
    assert.equal(current.name, "Morning");
    assert.equal(current.enabled, true);
    await page.keyboard.press("Escape");
    await page.getByRole("link", { name: "Settings" }).click();
    await button("Add administrator").waitFor();
    await checkControls(page, "settings");
    await checkWidth(page, 320);
    await button("Add administrator").click();
    const dialog = page.getByRole("dialog");
    await field("New username").fill("test-operator");
    await checkControls(page, "new administrator");
    await page.mouse.click(1, 1);
    assert.equal(await dialog.isVisible(), true);
    assert.equal(await field("New username").inputValue(), "test-operator");
    await field("Password for the new account").fill(randomBytes(20).toString("hex"));
    await field("Confirm with your own password").fill(password);
    await dialog.getByRole("button", { name: "Add administrator" }).click();
    await button("Remove test-operator").click();
    await field("Confirm with your own password").fill(password);
    await dialog.getByRole("button", { name: "Remove administrator" }).click();
    await dialog.waitFor({ state: "hidden" });
    assert.equal(await button("Remove test-operator").count(), 0);
    await button("Recent activity").click();
    await dialog.getByText(/Removed administrator #/).waitFor();
    await dialog.getByRole("button", { name: "Close" }).click();
    await button("Sign out here").click();
    await button("Sign in").waitFor();
    assert.deepEqual(await fetchImages(), [401, 401]);
    await previews.close();
  }));

test("a slow display poll can finish, report an error and recover on the next tick", { timeout: 30_000 },
  () => dashboard(async ({ page }) => {
    const gate = Promise.withResolvers();
    let requests = 0;
    await page.route("**/api/devices", async (route) => {
      if (++requests > 1) return route.continue();
      await gate.promise;
      await route.fulfill({ status: 503, json: { error: { code: "busy", message: "Displays unavailable." } } });
    });
    const first = page.waitForRequest("**/api/devices");
    await page.getByRole("link", { name: "Displays", exact: true }).click();
    await first;
    try {
      await page.clock.fastForward(11_000);
      await page.clock.fastForward(11_000);
      await page.evaluate(() => fetch("/healthz").then((r) => r.text()));
      assert.equal(requests, 1);
    } finally {
      gate.resolve();
    }
    const error = page.getByRole("alert").filter({ hasText: "Displays unavailable." });
    await error.waitFor();
    await page.clock.fastForward(11_000);
    await page.getByRole("heading", { name: "No displays yet" }).waitFor();
    assert.equal(requests, 2);
    assert.equal(await error.count(), 0);

    // A request which never returns should produce a warning, preserve
    // the last wall and allow the next refresh to recover.
    const stalled = Promise.withResolvers();
    await page.route("**/api/devices", async (route) => {
      await stalled.promise;
      await route.continue();
    }, { times: 1 });
    const hung = page.waitForRequest("**/api/devices");
    try {
      await page.clock.fastForward(11_000);
      await hung;
      await page.clock.fastForward(31_000);
      const stale = page.getByRole("alert").filter({ hasText: /took too long.*older information/i });
      await stale.waitFor();
      assert.ok(await page.getByRole("heading", { name: "No displays yet" }).isVisible());
      const recovered = page.waitForResponse("**/api/devices");
      await page.clock.fastForward(11_000);
      await recovered;
      await stale.waitFor({ state: "hidden" });
    } finally {
      stalled.resolve();
    }
  }));

test("a long name, error or playlist stays readable", { timeout: 30_000 },
  () => dashboard(async ({ page, base, post, button }) => {
    await button("Upload files").setInputFiles(resolve(root, "testdata/media/poster.jpg"));
    await page.getByText(/^1 file ·/).waitFor();
    const [file] = await (await page.request.get(base + "/api/media")).json();
    const items = Array.from({ length: 10 }, () => ({ media_id: file.id, duration_ms: 5000 }));
    const playlist = await post("playlists", { name: "Ten pictures", items });
    await post("schedules", {
      name: "Autumn promotion for the ground floor and the car park, valid until further notice",
      playlist_id: playlist.id, priority: 10, all_devices: true, enabled: true,
      rule: { kind: "weekly", days: [1, 2, 3, 4, 5, 6, 7], start_time: "09:00", end_time: "11:00" },
    });
    const pairing = await post("device/pairing", { model: "TV" });
    const device = await post("devices/pair", { name: "North", code: pairing.code });
    await page.route("**/api/devices", async (route) => {
      const response = await route.fetch();
      const devices = await response.json();
      Object.assign(devices[0], { online: true, last_seen_at: 1, status: {
        app_version: "1", os_version: "14", playback: "playing", playlist_id: null, schedule_id: null, media_id: null,
        cache_bytes: 0, free_bytes: 0, pending_bytes: 0, sync_error: "Cannot download https://example.org/" + "a".repeat(120),
      } });
      await route.fulfill({ response, json: devices });
    });
    const inside = (inner, outer) => page.locator(inner).first().evaluate((e, outer) => {
      const text = document.createRange();
      text.selectNodeContents(e);
      const [a, b] = [text.getBoundingClientRect(), e.closest(outer).getBoundingClientRect()];
      return a.width > 0 && a.left >= b.left && a.right <= b.right;
    }, outer);
    for (const width of [320, 1280]) {
      await page.setViewportSize({ width, height: 812 });
      await page.goto(base + "/#/displays");
      await page.locator(".nameplate .state.bad").waitFor();
      assert.ok(await inside(".nameplate .state", ".monitor"), `error is cut off at ${width}px`);
      await page.goto(base + "/#/playlists");
      await page.getByText("more", { exact: false }).waitFor({ state: "attached" });
      assert.ok(await inside(".film > span:not(.thumb)", ".playlists li"), `count is hidden at ${width}px`);
      await page.goto(base + "/#/displays/" + device.id);
      await page.locator(".plan-list strong").first().waitFor({ state: "attached" });
      const narrowest = await page.locator(".plan-list strong").evaluateAll((l) => Math.min(...l.map((e) => e.getBoundingClientRect().width)));
      assert.ok(narrowest > 60, `playlist name has ${narrowest}px at ${width}px`);
    }
  }));

test("a small phone shows the whole page and every date field", { timeout: 30_000 },
  () => dashboard(async ({ page, base, post, button, field }) => {
    await post("playlists", { name: "Doors", items: [] });
    const pairing = await post("device/pairing", { model: "TV" });
    const device = await post("devices/pair", { name: "Door", code: pairing.code });
    await page.route("**/api/devices/" + device.id, async (route) => {
      const response = await route.fetch();
      await route.fulfill({ response, json: { ...await response.json(), rotation: 90, online: true, last_seen_at: 1, status: {
        app_version: "1", os_version: "14", playback: "playing", playlist_id: null, schedule_id: null, media_id: null,
        cache_bytes: 0, free_bytes: 0, pending_bytes: 0, sync_error: "Cannot download https://example.org/" + "a".repeat(120),
      } } });
    });
    for (const width of [320, 390]) {
      await page.setViewportSize({ width, height: 812 });
      await page.goto(base + "/#/displays/" + device.id);
      await page.locator(".title .state.bad").waitFor();
      const outside = await page.evaluate(() => [".title .state", ".device .screen"].filter((name) => {
        const text = document.createRange();
        const element = document.querySelector(name);
        text.selectNodeContents(element);
        return Math.max(text.getBoundingClientRect().right, element.getBoundingClientRect().right) > innerWidth;
      }));
      assert.deepEqual(outside, [], `outside the ${width}px page`);
      await page.goto(base + "/#/schedules");
      await button("New schedule").click();
      for (const repeats of ["weekly", "once"]) {
        await field("Repeats").selectOption(repeats);
        const [content, visible] = await page.getByRole("dialog").evaluate((d) => [d.scrollWidth, d.clientWidth]);
        assert.equal(content, visible, `${repeats} schedule scrolls sideways at ${width}px`);
      }
    }
  }));

test("a state colours its own line only, and a button that is off stays quiet", { timeout: 30_000 },
  () => dashboard(async ({ page, base, post, button }) => {
    await button("Upload files").setInputFiles(resolve(root, "testdata/media/poster.jpg"));
    await page.getByText(/^1 file ·/).waitFor();
    const [file] = await (await page.request.get(base + "/api/media")).json();
    const playlist = await post("playlists", { name: "Morning", items: [{ media_id: file.id, duration_ms: 5000 }] });
    await post("schedules", {
      name: "Morning", playlist_id: playlist.id, priority: 10, all_devices: true, enabled: true,
      rule: { kind: "weekly", days: [1, 2, 3, 4, 5, 6, 7], start_time: "09:00", end_time: "11:00" },
    });
    const pairing = await post("device/pairing", { model: "TV" });
    await post("devices/pair", { name: "North", code: pairing.code });
    await page.route("**/api/devices", async (route) => {
      const response = await route.fetch();
      const devices = await response.json();
      Object.assign(devices[0], { online: true, in_sync: true, last_seen_at: 1, status: {
        app_version: "1", os_version: "14", playback: "playing", playlist_id: null, schedule_id: null, media_id: null,
        cache_bytes: 0, free_bytes: 0, pending_bytes: 0, sync_error: null,
      } });
      await route.fulfill({ response, json: devices });
    });
    await page.goto(base + "/#/displays");
    await page.locator(".monitor.good").waitFor();
    const nothing = page.locator(".monitor .band .none b").first();
    await nothing.waitFor({ state: "attached" });
    const [word, ink] = await nothing.evaluate((e) => [getComputedStyle(e).color, getComputedStyle(document.body).color]);
    assert.equal(word, ink);
    await page.goto(base + "/#/playlists/" + playlist.id);
    const up = button("Move poster up");
    await up.hover({ force: true });
    assert.equal(await up.isDisabled(), true);
    assert.equal(await up.evaluate((e) => e.matches(":hover")), true);
    assert.equal(await up.evaluate((e) => getComputedStyle(e).borderTopColor), "rgba(0, 0, 0, 0)");
  }));

test("a preview is sharp on the wall and still small enough for the server", { timeout: 30_000 },
  () => dashboard(async ({ page, base, button }) => {
    // A plain picture, and one so detailed that its large preview exceeds 256 KB.
    const draw = (detailed) => page.evaluate(async (detailed) => {
      const canvas = document.createElement("canvas");
      [canvas.width, canvas.height] = [1920, 1080];
      const pen = canvas.getContext("2d");
      let seed = 1;
      const next = () => (seed = (seed * 16807) % 2147483647) % 256;
      for (let y = 0; y < 1080; y += detailed ? 2 : 540) {
        for (let x = 0; x < 1920; x += detailed ? 2 : 960) {
          pen.fillStyle = `rgb(${next()} ${next()} ${next()})`;
          pen.fillRect(x, y, 960, 540);
        }
      }
      return canvas.toDataURL("image/jpeg", 0.5).split(",")[1];
    }, detailed);
    for (const [name, detailed] of [["plain", false], ["detailed", true]]) {
      await button("Upload files").setInputFiles({ name: name + ".jpg", mimeType: "image/jpeg", buffer: Buffer.from(await draw(detailed), "base64") });
      await page.getByRole("button", { name: new RegExp(name) }).waitFor();
    }
    await page.getByText(/^2 files ·/).waitFor();
    const sizes = {};
    for (const file of await (await page.request.get(base + "/api/media")).json()) {
      sizes[file.name] = file.has_thumbnail && await page.evaluate(async (url) => {
        const preview = new Image();
        preview.src = url;
        await preview.decode();
        return preview.naturalWidth;
      }, `/api/media/${file.id}/thumbnail`);
    }
    assert.equal(sizes["plain.jpg"], 960);
    assert.ok(sizes["detailed.jpg"] >= 480 && sizes["detailed.jpg"] < 960, `detailed preview: ${sizes["detailed.jpg"]}`);
  }));

test("activity navigation cannot reuse an old cursor while a page is loading", { timeout: 30_000 },
  () => dashboard(async ({ page, post, button }) => {
    for (let i = 0; i < 51; i++) await post("playlists", { name: "List " + i });
    await page.getByRole("link", { name: "Settings" }).click();
    await button("Recent activity").click();
    const older = button("Older");
    await older.waitFor();
    const first = await page.locator(".history li").first().innerText();
    const gate = Promise.withResolvers();
    await page.route("**/api/activity?before=*", async (route) => {
      await gate.promise;
      await route.continue();
    });
    const request = page.waitForRequest("**/api/activity?before=*");
    try {
      await older.click();
      await request;
      assert.equal(await older.isVisible() && await older.isEnabled(), false);
    } finally {
      gate.resolve();
    }
    await button("Newer").click();
    await older.waitFor();
    assert.equal(await page.locator(".history li").first().innerText(), first);
    assert.equal(await button("Newer").count(), 0);
  }));

test("saving either settings form preserves the other draft and updates its revision", { timeout: 30_000 },
  () => dashboard(async ({ page, base, field, button }) => {
    await page.getByRole("link", { name: "Settings" }).click();
    const pin = field("PIN for the menu of the players (optional)");
    const minutes = field("Minutes without contact before the alert");
    await pin.waitFor();
    let extraReads = 0;
    await page.route("**/api/settings", (route) => {
      if (route.request().method() !== "GET") return route.continue();
      extraReads++;
      return route.fulfill({ status: 503, body: "temporarily unavailable" });
    });
    const save = async (name) => {
      const saved = page.waitForResponse((r) => r.url() === base + "/api/settings" && r.request().method() === "PUT");
      await button(name).click();
      const reply = await saved;
      assert.ok(reply.ok(), name + " HTTP " + reply.status());
      const data = await reply.json();
      await button(name).and(page.locator(':not([aria-busy="true"])')).waitFor();
      return data;
    };
    await pin.fill("0420");
    await minutes.fill("9");
    assert.equal((await save("Save alerts")).alert_after_minutes, 9);
    assert.equal(await pin.inputValue(), "0420");
    await minutes.fill("10");
    assert.equal((await save("Save settings")).menu_pin, "0420");
    assert.equal(await minutes.inputValue(), "10");
    assert.equal((await save("Save alerts")).alert_after_minutes, 10);
    assert.equal(extraReads, 0);
    const persisted = await (await page.request.get(base + "/api/settings")).json();
    assert.equal(persisted.menu_pin, "0420");
    assert.equal(persisted.alert_after_minutes, 10);
  }));

test("a missing schedule target and empty weekday selection are announced", { timeout: 30_000 },
  () => dashboard(async ({ page, post, button }) => {
    const playlist = await post("playlists", { name: "Loop" });
    await post("schedules", {
      name: "Morning", playlist_id: playlist.id, priority: 10, all_devices: true, enabled: true,
      rule: { kind: "weekly", days: [1], start_time: "09:00", end_time: "11:00" },
    });
    await page.getByRole("link", { name: "Schedules" }).click();
    await page.getByRole("button", { name: /Morning/ }).click();
    await page.getByRole("radio", { name: "Only these displays" }).check();
    await button("Save schedule").click();
    await page.getByText("Choose at least one display or group.").waitFor();
    assert.equal(await page.getByRole("alert").filter({ hasText: "Choose at least one display or group." }).count(), 1);
    await page.getByRole("radio", { name: "All displays, including new ones" }).check();
    await page.locator(".weekdays input:checked").uncheck();
    await button("Save schedule").click();
    await page.getByRole("alert").filter({ hasText: "Select at least one weekday." }).waitFor();
    assert.equal(await page.getByRole("dialog").getByRole("alert").count(), 1);
    await page.locator(".weekdays input").first().check();
    await page.getByLabel("First day (optional)").fill("2026-03-31");
    await page.getByLabel("Last day (optional)").fill("2026-03-29");
    await button("Save schedule").click();
    await page.getByRole("alert").filter({ hasText: "Choose a last day on or after the first day." }).waitFor();
    assert.equal(await page.getByRole("dialog").getByRole("alert").count(), 1);
    await checkControls(page, "invalid schedule");
  }));

test("a display removed during a group edit produces an accessible error", { timeout: 30_000 },
  () => dashboard(async ({ page, base, post, field, button }) => {
    const { code } = await post("device/pairing", { model: "TV" });
    const device = await post("devices/pair", { name: "North", code });
    await page.getByRole("link", { name: "Displays", exact: true }).click();
    await button("Groups").click();
    await page.getByRole("dialog", { name: "New group" }).waitFor();
    await field("Name").fill("Entrances");
    await page.getByRole("checkbox", { name: "North" }).check();
    const removed = await page.request.delete(base + "/api/devices/" + device.id, { headers: { "x-signox-request": "1" } });
    assert.ok(removed.ok());
    await button("Save group").click();
    await page.getByText("One of the displays no longer exists.").waitFor();
    assert.equal(await page.getByRole("alert").filter({ hasText: /no longer exists/i }).count(), 1);
    await checkControls(page, "invalid group");
  }));
