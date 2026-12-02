/* REQ-043: The Issues List stays readable and keyboard-scrollable beside detail. */
import { driverName } from "../framework/browser";
import { Skip, type Domain } from "../framework/context";

export const issuesLayout: Domain = {
  name: "issues-layout",
  actions: {
    table: async (ctx) => {
      if (driverName() !== "cdp") throw new Skip("responsive layout requires headless CDP");
      const session = await ctx.bridge.addClaude("layout-dev", ctx.uid("issue-layout"));
      const sender = String(session.session_id);
      const created = await ctx.bridge.rpc({ method: "create_issue", sender, title: "A readable issue title beside its open detail panel", criteria: ["It works"] });
      ctx.expect(created.result === "issue_shown", `create_issue: ${JSON.stringify(created)}`);
      const other = await ctx.bridge.rpc({ method: "create_issue", sender, title: "Another issue", criteria: ["It works"] });
      ctx.expect(other.result === "issue_shown", `create_issue: ${JSON.stringify(other)}`);
      const row = `[data-qa="row:${created.issue.number}"]`;
      await ctx.open("issues");
      await ctx.page.select("#issues-project", String(session.cwd));
      await ctx.eventually("project board", async () => await ctx.page.evaluate((folder: string) => document.getElementById("issues-board")?.dataset.project === folder, String(session.cwd)));
      await ctx.page.click('[data-qa="issues-switch"] [data-value="list"]');
      await ctx.page.visible(row);
      const cdpPage = ctx.page as unknown as { send: (method: string, params: object) => Promise<unknown> };
      const originalViewport = await ctx.page.evaluate(() => ({ width: window.innerWidth, height: window.innerHeight, deviceScaleFactor: window.devicePixelRatio }));
      const measure = () => ctx.page.evaluate((selector: string) => {
        const region = document.getElementById("issues-table")!;
        const title = region.querySelector(`${selector} td:nth-child(2)`) as HTMLElement;
        const main = document.querySelector("#tab-issues .split__main")!;
        return { titleWidth: title.getBoundingClientRect().width, scrollWidth: region.scrollWidth, clientWidth: region.clientWidth, regionRight: region.getBoundingClientRect().right, mainRight: main.getBoundingClientRect().right };
      }, row);
      const results = [];
      try {
        for (const width of [1440, 1100, 900]) {
          await cdpPage.send("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
          await ctx.page.waitFor((expected: number) => window.innerWidth === expected, { args: [width], message: "viewport width" });
          const closed = await measure();
          ctx.expect(closed.titleWidth >= 240 && closed.regionRight <= closed.mainRight + 1, `closed at ${width}: ${JSON.stringify(closed)}`);
          await ctx.step(`${width} detail open`, async () => {
            await ctx.page.click(row);
            await ctx.page.visible('[data-qa="issue-detail"]');
          });
          const opened = await measure();
          ctx.expect(opened.titleWidth >= 240 && opened.scrollWidth > opened.clientWidth && opened.regionRight <= opened.mainRight + 1, `open at ${width}: ${JSON.stringify(opened)}`);
          const focused = await ctx.page.evaluate(() => {
            const region = document.getElementById("issues-table")!;
            region.scrollLeft = 0;
            region.focus();
            return document.activeElement === region;
          });
          ctx.expect(focused, `table scroll region is not keyboard focusable at ${width}`);
          await cdpPage.send("Input.dispatchKeyEvent", { type: "keyDown", key: "ArrowRight", code: "ArrowRight", windowsVirtualKeyCode: 39 });
          await cdpPage.send("Input.dispatchKeyEvent", { type: "keyUp", key: "ArrowRight", code: "ArrowRight", windowsVirtualKeyCode: 39 });
          const keyboardScroll = await ctx.page.waitFor(() => document.getElementById("issues-table")!.scrollLeft > 0, { message: "keyboard horizontal scroll" });
          ctx.expect(keyboardScroll, `table did not keyboard-scroll at ${width}`);
          await ctx.step(`${width} detail closed`, async () => {
            await ctx.page.click('[data-qa="issue-detail-close"]');
            await ctx.page.hidden('[data-qa="issue-detail"]');
            await ctx.page.visible(row);
          });
          const restored = await measure();
          ctx.expect(restored.clientWidth === closed.clientWidth && restored.titleWidth >= 240, `table did not restore after Close at ${width}: before ${JSON.stringify(closed)}, after ${JSON.stringify(restored)}`);
          results.push({ width, closed, opened, restored });
        }
        await ctx.page.type('[data-qa="filter:q"] input', "readable");
        await ctx.eventually("filtered row", async () => await ctx.page.evaluate((selector: string) => document.querySelectorAll('#issues-table tbody tr').length === 1 && !!document.querySelector(selector), row));
        await ctx.page.click(row);
        await ctx.page.visible('[data-qa="issue-detail"]');
        await ctx.page.click('[data-qa="issue-detail-close"]');
        await ctx.page.hidden('[data-qa="issue-detail"]');
        await ctx.page.visible(row);
        ctx.expect((await ctx.page.evaluate(() => location.hash)).includes("q=readable"), "search was lost after closing detail");
        console.log(JSON.stringify({ issue: 137, measurements: results }));
      } catch (error) {
        await ctx.captureFailure();
        try {
          const failure = await ctx.page.evaluate(() => {
            const region = document.getElementById("issues-table");
            return {
              width: innerWidth, height: innerHeight, deviceScaleFactor: devicePixelRatio,
              focus: document.activeElement?.id,
              scrollLeft: region?.scrollLeft, scrollWidth: region?.scrollWidth, clientWidth: region?.clientWidth,
            };
          });
          console.error(JSON.stringify({ issue: 173, failure, screenshot: ctx.failureScreenshot }));
        } catch (diagnosticError) {
          console.error(`layout failure diagnostics: ${diagnosticError}`);
        }
        throw error;
      } finally {
        await cdpPage.send("Emulation.setDeviceMetricsOverride", { ...originalViewport, mobile: false });
      }
      const restoredViewport = await ctx.page.evaluate(() => ({ width: window.innerWidth, height: window.innerHeight, deviceScaleFactor: window.devicePixelRatio }));
      ctx.expect(JSON.stringify(restoredViewport) === JSON.stringify(originalViewport), `viewport was not restored: ${JSON.stringify(restoredViewport)}`);
    },
  },
};
