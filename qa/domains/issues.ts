// The Issues tab (REQ-043, AC-18..AC-25): a project's board with a lane per
// SDLC state, a card's dialog with its criteria and history, and the user's
// moves. Issues are made and moved by a stand-in session over the control
// socket, as its issue tools would.
import { rename } from "node:fs/promises";
import type { Ctx, Domain } from "../framework/context";

type Json = Record<string, any>;

/** A live stand-in in a new project, and its issues. */
async function project(ctx: Ctx) {
  const name = ctx.uid("dev");
  const s = await ctx.bridge.addClaude(name, ctx.uid("isp"));
  const sender = s.session_id as string;
  const create = async (fields: Json) => {
    const reply = await ctx.bridge.rpc({ method: "create_issue", sender, criteria: ["It works"], ...fields });
    ctx.expect(reply.result === "issue_shown", `create_issue: ${JSON.stringify(reply)}`);
    return reply.issue.number as number;
  };
  const move = async (number: number, to: string, extra: Json = {}) => {
    const reply = await ctx.bridge.rpc({ method: "move_issue", sender, number, to, note: `to ${to}`, ...extra });
    ctx.expect(reply.result === "issue_shown", `move_issue: ${JSON.stringify(reply)}`);
  };
  return { name, folder: s.cwd as string, create, move };
}

async function openBoard(ctx: Ctx, folder: string) {
  await ctx.open("issues");
  await ctx.page.select("#issues-project", folder);
  // The board of that project, not the one shown before it.
  await ctx.eventually(`the board of ${folder}`, async () =>
    (await ctx.page.evaluate((f: string) => document.getElementById("issues-board")?.dataset.project === f, folder)) || null);
  await ctx.page.visible("#issues-board");
}

const card = (n: number) => `article[data-qa="issue:${n}"]`;
const lane = (state: string) => `[data-qa="lane:${state}"]`;

async function openCard(ctx: Ctx, n: number) {
  await ctx.page.click(`${card(n)} .issue__open`);
  await ctx.page.visible('[data-qa="issue-detail"]');
}

export const issues: Domain = {
  name: "issues",
  actions: {
    /** AC-18..AC-20, AC-25: lanes in SDLC order with counts, cards with
     * #N, title, owner, requirement ids and a blocker mark, as text. */
    board: async (ctx) => {
      const p = await ctx.step("a project with three issues", () => project(ctx));
      const markup = '<img src=x onerror="window.__issue=1"> **bold**';
      const [first, blocked, plain] = await ctx.step("create them", async () => [
        await p.create({ title: "Cart total", owner: p.name, requirements: ["REQ-043"] }),
        await p.create({ title: "Checkout waits", blocker: "API key missing" }),
        await p.create({ title: markup }),
      ]);
      await ctx.step("one starts", () => p.move(first, "in-progress"));
      await ctx.step("open the board of that project", () => openBoard(ctx, p.folder));
      await ctx.step("AC-18: the tab follows Projects and works like the others", async () => {
        const tab = await ctx.page.evaluate(() => {
          const tabs = [...document.querySelectorAll(".tabs__tab")] as HTMLElement[];
          const button = document.getElementById("tabbtn-issues")!;
          return {
            after: tabs[tabs.indexOf(button) - 1]?.dataset.tab,
            role: button.getAttribute("role"),
            controls: button.getAttribute("aria-controls"),
            selected: button.getAttribute("aria-selected"),
            tabIndex: button.tabIndex,
            others: tabs.filter((t) => t !== button).every((t) => t.tabIndex === -1),
          };
        });
        ctx.expect(tab.after === "projects" && tab.role === "tab" && tab.controls === "tab-issues", JSON.stringify(tab));
        ctx.expect(tab.selected === "true" && tab.tabIndex === 0 && tab.others, `roving tabindex: ${JSON.stringify(tab)}`);
      });
      await ctx.step("seven lanes in SDLC order; closed is collapsed", async () => {
        const lanes = await ctx.page.evaluate(() => [...document.querySelectorAll("#issues-board [data-qa^='lane:']")].map((el) => (el as HTMLElement).dataset.qa));
        ctx.expect(lanes.join() === "lane:defined,lane:in-progress,lane:review,lane:fix,lane:qa,lane:released,lane:closed", lanes.join());
        ctx.expect(!(await ctx.page.evaluate(() => (document.querySelector("[data-qa='lane:closed']") as HTMLDetailsElement).open)), "closed is open");
      });
      await ctx.step("cards in their lanes, with counts", async () => {
        await ctx.page.visible(`${lane("in-progress")} ${card(first)}`);
        await ctx.page.visible(`${lane("defined")} ${card(blocked)}`);
        await ctx.page.textContains(`${lane("defined")} .lane__count`, "2");
      });
      await ctx.step("a card shows #N, owner, requirement and the blocker", async () => {
        await ctx.page.textContains(card(first), `#${first}`);
        await ctx.page.textContains(card(first), p.name);
        await ctx.page.textContains(card(first), "REQ-043");
        await ctx.page.textContains(`${card(blocked)} .badge--blocked`, "Blocked: API key missing");
      });
      await ctx.step("markup in a title is shown as typed", async () => {
        await ctx.page.textContains(card(plain), markup);
        const built = await ctx.page.evaluate(() => document.querySelectorAll("#issues-board img").length + ((window as any).__issue ? 1 : 0));
        ctx.expect(built === 0, "the title was rendered as markup");
      });
    },

    /** AC-21, AC-23: the dialog shows criteria and history oldest first; the
     * Move menu offers only the allowed targets; a move is recorded as you. */
    move: async (ctx) => {
      const p = await ctx.step("a project with an owned issue", () => project(ctx));
      const n = await ctx.step("create it", () => p.create({ title: "Ship the cart", owner: p.name, next_step: "Write the test" }));
      await ctx.step("open its card", async () => {
        await openBoard(ctx, p.folder);
        await openCard(ctx, n);
      });
      await ctx.step("criteria, next step and history", async () => {
        await ctx.page.textContains('[data-qa="issue-detail"]', "It works");
        await ctx.page.textContains('[data-qa="issue-detail"]', "Write the test");
        await ctx.page.textContains(".issue-history", "created it");
      });
      await ctx.step("only the allowed targets", async () => {
        const targets = await ctx.page.evaluate(() => [...document.querySelectorAll("[data-qa^='issue-move:']")].map((b) => (b as HTMLElement).dataset.qa));
        ctx.expect(targets.join() === "issue-move:in-progress,issue-move:closed", targets.join());
      });
      await ctx.step("move it to In progress with a note", async () => {
        await ctx.page.click('[data-qa="issue-move:in-progress"]');
        await ctx.page.type('[data-qa="issue-move-note"]', "Starting now");
        await ctx.page.click('[data-qa="issue-move-submit"]');
        await ctx.page.textContains(".issue-history", "you moved it from Defined to In progress");
      });
      await ctx.step("the board shows it in its new lane", async () => {
        await ctx.page.click('[data-qa="issue-detail-close"]');
        await ctx.page.visible(`${lane("in-progress")} ${card(n)}`);
      });
    },

    /** AC-23: a check the move fails shows the bridge's text; AC-24: a stale
     * version is refused and the form keeps what was typed. */
    refusals: async (ctx) => {
      const p = await ctx.step("an issue in review", () => project(ctx));
      const n = await ctx.step("create and move it", async () => {
        const n = await p.create({ title: "Review me", owner: p.name });
        await p.move(n, "in-progress");
        await p.move(n, "review");
        return n;
      });
      await ctx.step("open it and ask for QA without evidence", async () => {
        await openBoard(ctx, p.folder);
        await openCard(ctx, n);
        await ctx.page.click('[data-qa="issue-move:qa"]');
        await ctx.page.textContains("#issue-move-result", "Result: PASS");
        await ctx.page.type('[data-qa="issue-move-note"]', "Looks good");
        await ctx.page.click('[data-qa="issue-move-submit"]');
        await ctx.page.textContains('[data-qa="issue-move-problem"]', "evidence");
      });
      await ctx.step("a stale version: refused, text kept", async () => {
        // The page's state is a top-level `let`: reached by indirect eval.
        await ctx.page.evaluate(() => { (0, eval)("openCard.view.version -= 1"); });
        await ctx.page.click('[data-qa="issue-move:fix"]');
        await ctx.page.type('[data-qa="issue-move-note"]', "Found a bug");
        await ctx.page.click('[data-qa="issue-move-submit"]');
        await ctx.page.textContains('[data-qa="issue-move-problem"]', "Changed since you opened it");
        ctx.expect((await ctx.page.value('[data-qa="issue-move-note"]')) === "Found a bug", "the note was lost");
      });
    },

    /** AC-9c: a project whose folder is gone shows a read-only board: the
     * notice, its cards, and no Move menu. */
    missing: async (ctx) => {
      const p = await ctx.step("a project with an issue", () => project(ctx));
      const n = await ctx.step("create it", () => p.create({ title: "Left behind", owner: p.name }));
      await ctx.step("its session ends and its folder is moved away", async () => {
        ctx.bridge.endSession(p.name);
        await ctx.bridge.waitGone(p.name);
        await rename(p.folder, `${p.folder}-moved`);
      });
      await ctx.step("the board says read-only and keeps the card", async () => {
        await openBoard(ctx, p.folder);
        await ctx.page.visible("#issues-missing");
        await ctx.page.textContains("#issues-project", "(folder missing)");
        await ctx.page.visible(card(n));
      });
      await ctx.step("its card has no Move menu", async () => {
        await openCard(ctx, n);
        await ctx.page.textContains("#issue-detail-state", "read-only");
        await ctx.page.hidden('[data-qa="issue-move"]');
      });
    },

    /** AC-22: a session's move shows on the open board and in the open
     * card without a reload; AC-19: closed expands with its cards. */
    live: async (ctx) => {
      const p = await ctx.step("a project with an issue", () => project(ctx));
      const n = await ctx.step("create it", () => p.create({ title: "Live one", owner: p.name }));
      await ctx.step("open its card", async () => {
        await openBoard(ctx, p.folder);
        await openCard(ctx, n);
      });
      await ctx.step("the session starts it: the open card follows", async () => {
        await p.move(n, "in-progress");
        await ctx.page.textContains("#issue-detail-state", "In progress", 5_000);
        await ctx.page.textContains(".issue-history", "from Defined to In progress", 5_000);
      });
      await ctx.step("the session closes it: closed expands with it", async () => {
        await ctx.page.click('[data-qa="issue-detail-close"]');
        await p.move(n, "closed");
        await ctx.page.textContains(`${lane("closed")} .lane__count`, "1", 5_000);
        await ctx.page.click(`${lane("closed")} summary`);
        await ctx.page.visible(`${lane("closed")} ${card(n)}`, 5_000);
      });
    },
  },
};
