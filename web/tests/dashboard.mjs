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

test("responsive dashboard, accessible controls, uploads, concurrent edits and accounts", { timeout: 60_000 }, async () => {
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
    const post = async (path, data) => {
      const result = await page.request.post(base + "/api/" + path, { data, headers: { "x-signox-request": "1" } });
      assert.equal(result.ok(), true, path);
      return result.json();
    };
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
    await page.locator(".guide .plan").nth(1).waitFor();
    await checkControls(page, "displays");
    await checkWidth(page, 375);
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
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    if (server.exitCode === null && server.kill()) await once(server, "exit");
    await rm(data, { recursive: true, force: true });
  }
});
