// The shared view module on the admin page (REQ-054, src/admin/views.js):
// the components no tab uses yet are built into a fixture node on the real
// page and driven with real keys (CDP). The tabs' own views are checked by
// their domains (issues, requirements). QA_DRIVER=cdp.
import type { Ctx, Domain } from "../framework/context";
import { Skip } from "../framework/context";

/** The page's CDP handle, for real key presses. */
function cdp(ctx: Ctx): any {
  const page = ctx.page as any;
  if (typeof page.send !== "function") throw new Skip("presses real keys: run with QA_DRIVER=cdp");
  return page;
}
async function press(ctx: Ctx, key: string) {
  const codes: Record<string, number> = { ArrowDown: 40, ArrowUp: 38, ArrowRight: 39, ArrowLeft: 37, Enter: 13, Escape: 27, Home: 36, End: 35 };
  for (const type of ["keyDown", "keyUp"]) {
    await cdp(ctx).send("Input.dispatchKeyEvent", { type, key, code: key, windowsVirtualKeyCode: codes[key] ?? 0 });
  }
}
const focused = (ctx: Ctx) => ctx.page.evaluate(() => {
  const a = document.activeElement as HTMLElement | null;
  return a ? (a.dataset.key ?? a.dataset.value ?? a.id ?? a.tagName) : null;
});

export const views: Domain = {
  name: "views",
  actions: {
    /* REQ-054: C-4, AC-1: the shared table: sortable headers with aria-sort, one tab stop over the rows, Up/Down move, Enter opens; a re-render keeps the focused row and the scroll. */
    table: async (ctx) => {
      cdp(ctx);
      await ctx.open("chats");
      await ctx.step("a table of 30 rows in a fixture", () => ctx.page.evaluate(() => {
        const W = window as any;
        const host = document.createElement("div");
        host.id = "qa-views";
        host.style.cssText = "position:fixed;inset:10px;z-index:99;background:#fff;overflow:auto;max-height:300px";
        document.body.append(host);
        W.__opened = [];
        W.__sorts = [];
        W.__rows = Array.from({ length: 30 }, (_, i) => ({ n: i + 1, title: `Row ${i + 1}` }));
        W.__draw = (sort: any) => W.Views.table(host, {
          columns: [{ key: "n", label: "#", sortable: true }, { key: "title", label: "Title", sortable: true }],
          rows: W.__rows,
          key: (r: any) => r.n,
          sort,
          onSort: (s: any) => { W.__sorts.push(s); W.__draw(s); },
          onOpen: (r: any) => W.__opened.push(r.n),
        });
        W.__draw({ col: "n", dir: "asc" });
        return true;
      }));
      const heads = await ctx.page.evaluate(() => [...document.querySelectorAll("#qa-views th")].map((th) => [th.getAttribute("scope"), th.getAttribute("aria-sort")]));
      ctx.expect(JSON.stringify(heads) === JSON.stringify([["col", "ascending"], ["col", "none"]]), JSON.stringify(heads));
      const stops = await ctx.page.evaluate(() => [...document.querySelectorAll("#qa-views tbody tr")].filter((tr) => (tr as HTMLElement).tabIndex === 0).length);
      ctx.expect(stops === 1, `${stops} tab stops over the rows`);
      await ctx.step("Down twice and Enter open row 3", async () => {
        await ctx.page.evaluate(() => { (document.querySelector("#qa-views tbody tr") as HTMLElement).focus(); return true; });
        await press(ctx, "ArrowDown");
        await press(ctx, "ArrowDown");
        await press(ctx, "Enter");
      });
      ctx.expect((await ctx.page.evaluate(() => (window as any).__opened)).join() === "3", "Enter opens the focused row");
      await ctx.step("a re-render keeps the focused row and the scroll", async () => {
        await press(ctx, "End");
        const before = await ctx.page.evaluate(() => (document.getElementById("qa-views") as HTMLElement).scrollTop);
        await ctx.page.evaluate(() => { (window as any).__draw({ col: "n", dir: "asc" }); return true; });
        const after = await ctx.page.evaluate(() => (document.getElementById("qa-views") as HTMLElement).scrollTop);
        ctx.expect((await focused(ctx)) === "30" && after === before && before > 0, `focus ${await focused(ctx)}, scroll ${before} -> ${after}`);
      });
      await ctx.step("a header sorts and says so", async () => {
        await ctx.page.click("#qa-views th:nth-child(2) button");
        const sort = await ctx.page.evaluate(() => [document.querySelector("#qa-views th:nth-child(2)")!.getAttribute("aria-sort"), (window as any).__sorts.at(-1).col]);
        ctx.expect(sort[0] === "ascending" && sort[1] === "title", JSON.stringify(sort));
      });
      await ctx.page.evaluate(() => { document.getElementById("qa-views")!.remove(); return true; });
    },

    /* REQ-054: C-5, AC-8: the shared detail panel: focus moves in on open and back on close (Close or Esc); every text, markup included, is shown as text. */
    detail: async (ctx) => {
      cdp(ctx);
      await ctx.open("chats");
      await ctx.page.evaluate(() => {
        const W = window as any;
        const opener = document.createElement("button");
        opener.id = "qa-opener";
        opener.textContent = "open";
        const panel = document.createElement("aside");
        panel.id = "qa-panel";
        panel.hidden = true;
        document.body.append(opener, panel);
        W.__x = undefined;
        W.__closed = 0;
        opener.addEventListener("click", () => W.Views.detail(panel, {
          title: '<img src=x onerror="window.__x=1"> #6',
          badges: [],
          sections: [{ heading: "Notes", nodes: [Object.assign(document.createElement("p"), { textContent: "**bold** <b>b</b>" })] }],
          onClose: () => W.__closed++,
        }));
        return true;
      });
      await ctx.page.click("#qa-opener");
      const open = await ctx.page.evaluate(() => ({
        shown: !document.getElementById("qa-panel")!.hidden,
        focus: document.activeElement?.id,
        role: document.getElementById("qa-panel")!.getAttribute("role"),
        labelled: document.getElementById("qa-panel")!.getAttribute("aria-labelledby"),
        imgs: document.querySelectorAll("#qa-panel img, #qa-panel b").length,
        title: document.getElementById("qa-panel-title")!.textContent,
      }));
      ctx.expect(open.shown && open.focus === "qa-panel-title" && open.role === "region" && open.labelled === "qa-panel-title", JSON.stringify(open));
      ctx.expect(open.imgs === 0 && open.title!.startsWith("<img"), `markup is text: ${JSON.stringify(open)}`);
      await press(ctx, "Escape");
      const closed = await ctx.page.evaluate(() => ({ hidden: document.getElementById("qa-panel")!.hidden, focus: document.activeElement?.id, closed: (window as any).__closed, x: (window as any).__x }));
      ctx.expect(closed.hidden && closed.focus === "qa-opener" && closed.closed === 1 && closed.x === undefined, `Esc closes, focus back: ${JSON.stringify(closed)}`);
      await ctx.page.click("#qa-opener");
      await ctx.page.click("#qa-panel .view-detail__close");
      ctx.expect((await focused(ctx)) === "qa-opener", "Close returns focus to the opener");
      await ctx.page.evaluate(() => { document.getElementById("qa-opener")!.remove(); document.getElementById("qa-panel")!.remove(); return true; });
    },

    /* REQ-054: C-1, C-2: the switcher (arrow keys select, one tab stop) and the filter bar (search debounced, Esc clears, selects). */
    controls: async (ctx) => {
      cdp(ctx);
      await ctx.open("chats");
      await ctx.page.evaluate(() => {
        const W = window as any;
        const host = document.createElement("div");
        host.id = "qa-controls";
        document.body.prepend(host);
        const sw = document.createElement("div");
        const bar = document.createElement("div");
        host.append(sw, bar);
        W.__view = "board";
        W.__filters = [];
        // The caller only redraws: the switcher itself keeps the focus on the checked option.
        const draw = () => W.Views.switcher(sw, [{ value: "board", label: "Board" }, { value: "list", label: "List" }], W.__view, (v: string) => { W.__view = v; draw(); });
        draw();
        W.Views.filterBar(bar, [
          { key: "q", label: "Search", kind: "search" },
          { key: "owner", label: "Owner", kind: "select", options: [{ value: "dev-1", label: "dev-1" }, { value: "-", label: "No owner" }] },
        ], {}, (v: any) => W.__filters.push(v));
        return true;
      });
      const radios = await ctx.page.evaluate(() => [...document.querySelectorAll("#qa-controls [role=radio]")].map((b) => [b.getAttribute("aria-checked"), (b as HTMLElement).tabIndex]));
      ctx.expect(JSON.stringify(radios) === JSON.stringify([["true", 0], ["false", -1]]), JSON.stringify(radios));
      await ctx.page.evaluate(() => { document.querySelector<HTMLElement>("#qa-controls [data-value=board]")!.focus(); return true; });
      await press(ctx, "ArrowRight");
      ctx.expect((await ctx.page.evaluate(() => (window as any).__view)) === "list" && (await focused(ctx)) === "list", "ArrowRight selects List, focus stays on it");
      const handlers = await ctx.page.evaluate(() => {
        const W = window as any;
        const sw = document.querySelector("#qa-controls > div")!;
        for (let i = 0; i < 5; i++) W.Views.switcher(sw, [{ value: "board", label: "Board" }, { value: "list", label: "List" }], W.__view, () => {});
        return typeof (sw as HTMLElement).onkeydown;
      });
      ctx.expect(handlers === "function", "one keydown handler on the group, however often it is drawn");
      await ctx.page.type("#view-filter-q", "cart");
      await ctx.eventually("the search after its pause", async () => (await ctx.page.evaluate(() => (window as any).__filters.at(-1)?.q)) === "cart" || null, 3000);
      await ctx.page.evaluate(() => { document.getElementById("view-filter-q")!.focus(); return true; });
      await press(ctx, "Escape");
      ctx.expect((await ctx.page.evaluate(() => (window as any).__filters.at(-1)?.q)) === null, "Esc clears the search");
      await ctx.page.select("#view-filter-owner", "-");
      ctx.expect((await ctx.page.evaluate(() => (window as any).__filters.at(-1)?.owner)) === "-", "the owner select");
      await ctx.page.evaluate(() => { document.getElementById("qa-controls")!.remove(); return true; });
    },

    /* REQ-054: C-3, X-2: go() pushes a view and Back returns the earlier one with its scroll; a link only navigates (X-5). */
    back: async (ctx) => {
      cdp(ctx);
      await ctx.open("chats");
      const states = await ctx.page.evaluate(async () => {
        const W = window as any;
        const seen: any[] = [];
        W.Views.onState((state: any, how: any) => seen.push({ hash: W.Views.formatHash(state), scroll: how.scroll }));
        const a = { ...W.Views.emptyState("issues"), view: "list", q: "cart" };
        W.Views.go(a, { push: false });
        const link = W.Views.issueLink("/w/shop", 6);
        document.body.append(link);
        link.click();
        const pushed = location.hash;
        history.back();
        await new Promise((r) => setTimeout(r, 300));
        link.remove();
        return { seen, pushed, back: location.hash };
      });
      ctx.expect(states.pushed === "#issues?project=%2Fw%2Fshop&sel=%236", `the link pushes its state: ${states.pushed}`);
      ctx.expect(states.back === "#issues?view=list&q=cart", `Back returns: ${states.back}`);
      ctx.expect(states.seen.at(-1).hash === "#issues?view=list&q=cart" && typeof states.seen.at(-1).scroll === "number", JSON.stringify(states.seen));
      const bare = await ctx.page.evaluate(async () => {
        const W = window as any;
        history.replaceState(null, "", location.pathname + location.search);
        W.Views.go({ ...W.Views.emptyState("issues"), q: "x" }, { push: true });
        history.back();
        await new Promise((r) => setTimeout(r, 300));
        return location.href;
      });
      ctx.expect(!bare.includes("#"), `Back to a page without a hash leaves no bare "#": ${bare}`);
    },
  },
};
