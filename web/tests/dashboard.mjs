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

test("mobile navigation, media uploads, filtering and account controls", { timeout: 60_000 }, async () => {
  const address = `127.0.0.1:${await freePort()}`;
  const base = `http://${address}`;
  const data = await mkdtemp(resolve(tmpdir(), "signox-browser-"));
  const password = randomBytes(20).toString("hex");
  const server = spawn(resolve(root, "target/debug/signox-server"), [], {
    env: { SIGNOX_LISTEN: address, SIGNOX_DATA_DIR: data, SIGNOX_WEB_DIR: resolve(root, "web/dist"),
      SIGNOX_ADMIN_PASSWORD: password, SIGNOX_FFMPEG: "off" },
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
    const page = await browser.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    page.setDefaultTimeout(7500);
    const button = (name) => page.getByRole("button", { name, exact: true });
    const field = (name) => page.getByLabel(name, { exact: true });
    await page.goto(base + "/#/library");
    await field("Username").fill("admin");
    await field("Password").fill(password);
    await button("Sign in").click();
    await button("Upload files").setInputFiles(["poster.jpg", "red-2s.mp4"].map((n) => resolve(root, "testdata/media", n)));
    await page.getByText(/^2 files ·/).waitFor();
    for (const width of [320, 375, 768, 1280]) await checkWidth(page, width);
    await field("Search files or playlists").fill("RED");
    await page.getByText(/^1 of 2 files/).waitFor();
    await field("Media type").selectOption("image");
    await page.getByText("No files match these filters.").waitFor();
    await button("Clear filters").click();
    await page.getByText(/^2 files ·/).waitFor();
    await page.getByRole("link", { name: "Settings" }).click();
    await button("Add administrator").waitFor();
    await checkWidth(page, 320);
    await button("Add administrator").click();
    const dialog = page.getByRole("dialog");
    await field("New username").fill("test-operator");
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
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    if (server.exitCode === null && server.kill()) await once(server, "exit");
    await rm(data, { recursive: true, force: true });
  }
});
