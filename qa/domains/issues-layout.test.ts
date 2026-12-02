import { expect, test } from "bun:test";
import { readFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { launch } from "../framework/browser";
import { Bridge } from "../framework/bridge";
import { Ctx } from "../framework/context";
import { issuesLayout } from "./issues-layout";

/* REQ-043: A failed keyboard-scroll check keeps the failing viewport image before cleanup. */
test("layout failure preserves its 900px screenshot and restores the viewport", async () => {
  process.env.QA_DRIVER = "cdp";
  const out = mkdtempSync(join(tmpdir(), "sbqa-layout-failure-"));
  const bridge = await Bridge.start("layout-failure");
  const browser = await launch();
  const page = await browser.page(await bridge.admin());
  const ctx = new Ctx(page, bridge, (name) => join(out, `${name}.png`), false, browser);
  const wire = page as unknown as { send(method: string, params?: object): Promise<unknown> };
  const send = wire.send.bind(page);
  let width = 0;
  wire.send = async (method, params = {}) => {
    if (method === "Emulation.setDeviceMetricsOverride") {
      width = (params as { width: number }).width;
    }
    if (method === "Input.dispatchKeyEvent" && width === 900) {
      // Controlled browser-edge failure, not a reproduction of the original CI cause.
      await page.evaluate(() => document.addEventListener("keydown", (event) => event.preventDefault(), { once: true }));
    }
    return send(method, params);
  };
  try {
    await page.waitFor(() => document.readyState === "complete");
    const original = await page.evaluate(() => ({ width: innerWidth, height: innerHeight }));
    await expect(issuesLayout.actions.table(ctx)).rejects.toThrow("keyboard horizontal scroll");
    expect(await page.evaluate(() => ({ width: innerWidth, height: innerHeight }))).toEqual(original);
    expect(ctx.failureScreenshot).toBeDefined();
    expect(await ctx.captureFailure()).toBe(ctx.failureScreenshot);
    const png = readFileSync(ctx.failureScreenshot!);
    expect(png.readUInt32BE(16)).toBe(900);
    expect(png.readUInt32BE(20)).toBe(900);
    expect(await page.takeErrors()).toEqual([]);
  } finally {
    await ctx.cleanup();
    await browser.close();
    await bridge.stop();
    rmSync(out, { recursive: true, force: true });
  }
}, 60_000);
