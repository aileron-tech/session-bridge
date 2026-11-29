// The Requirements tab (REQ-044, AC-19..AC-24): a project's requirements as
// a tree with filters, search and the trace summary, one requirement's
// detail, and the user's creates and edits. Requirements are written by a
// stand-in session with the requirements role over the control socket, as
// its requirement tools would.
import { mkdirSync, writeFileSync } from "node:fs";
import { rename } from "node:fs/promises";
import { dirname } from "node:path";
import type { Ctx, Domain } from "../framework/context";

type Json = Record<string, any>;

/** A live stand-in with the requirements role in a new project. */
async function project(ctx: Ctx) {
  const name = ctx.uid("req");
  const s = await ctx.bridge.addClaude(name, ctx.uid("rqp"));
  const sender = s.session_id as string;
  await ctx.pageOk({ method: "save_role", name: "requirements", prompt: "You keep the requirements.", previous: null, version: null }).catch(() => null);
  await ctx.pageOk({ method: "assign_role", session_id: sender, role: "requirements" });
  const create = async (text: string, fields: Json = {}) => {
    const reply = await ctx.bridge.rpc({ method: "create_requirement", sender, text, level: "high", note: "", ...fields });
    ctx.expect(reply.result === "requirement", `create_requirement: ${JSON.stringify(reply)}`);
    return reply.requirement.id as string;
  };
  const update = async (id: string, fields: Json) => {
    const reply = await ctx.bridge.rpc({ method: "update_requirement", sender, id, note: "", ...fields });
    ctx.expect(reply.result === "requirement", `update_requirement: ${JSON.stringify(reply)}`);
  };
  const issue = async (title: string) => {
    const reply = await ctx.bridge.rpc({ method: "create_issue", sender, title, criteria: ["It works"] });
    ctx.expect(reply.result === "issue_shown", `create_issue: ${JSON.stringify(reply)}`);
    return reply.issue.number as number;
  };
  return { name, folder: s.cwd as string, create, update, issue };
}

/** Makes `folder` a git repository tracking `files` (path, text). */
function gitRepo(folder: string, files: [string, string][]) {
  const git = (...args: string[]) => {
    const r = Bun.spawnSync(["git", "-C", folder, ...args]);
    if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
  };
  git("init", "-q");
  for (const [path, text] of files) {
    mkdirSync(dirname(`${folder}/${path}`), { recursive: true });
    writeFileSync(`${folder}/${path}`, text);
  }
  git("add", "--", ...files.map(([path]) => path));
}

async function openTab(ctx: Ctx, folder: string) {
  await ctx.open("requirements");
  await ctx.page.select("#requirements-project", folder);
  await ctx.eventually(`the requirements of ${folder}`, async () =>
    (await ctx.page.evaluate((f: string) => document.getElementById("req-tree")?.dataset.project === f, folder)) || null);
}

const row = (id: string) => `[data-qa="req:${id}"]`;
const ids = (ctx: Ctx): Promise<string[]> =>
  ctx.page.evaluate(() => [...document.querySelectorAll('#req-tree [data-qa^="req:"]')].map((e) => (e as HTMLElement).dataset.qa!.slice(4)));
async function showsIds(ctx: Ctx, want: string[], what: string) {
  await ctx.eventually(what, async () => (JSON.stringify(await ids(ctx)) === JSON.stringify(want)) || null);
}
async function openDetail(ctx: Ctx, id: string) {
  // The detail replaces the list (the split pane): back to the list first.
  if (!(await ctx.page.isVisible(row(id)))) await ctx.page.click('[data-qa="nav:requirements:all"]');
  await ctx.page.click(row(id));
  await ctx.eventually(`${id} open`, async () =>
    (await ctx.page.evaluate((i: string) => document.getElementById("req-detail-title")?.textContent?.startsWith(i), id)) || null);
}

export const requirements: Domain = {
  name: "requirements",
  actions: {
    /** AC-19..AC-22: the tab, the picker, the tree with children and an
     * orphan, filters, ranked search with marks, the trace summary before a
     * trace, and the detail with its links. */
    tree: async (ctx) => {
      const p = await ctx.step("a project with a requirements keeper", () => project(ctx));
      const markup = 'Text <img src=x onerror="window.__req=1"> and **markdown** stay literal';
      const [high, low] = await ctx.step("create a tree", async () => {
        const high = await p.create("Sessions message each other");
        const low = await p.create("A send to an ended session is refused", { level: "low", parent: high });
        await p.create("Logs rotate daily", { level: "low", derived: true, status: "approved" });
        await p.create(markup);
        return [high, low];
      });
      const issue = await ctx.step("an issue linked to the high-level one", async () => {
        const n = await p.issue("Messaging");
        await p.update(high, { add_issues: [n] });
        return n;
      });
      await ctx.step("open the tab on that project", () => openTab(ctx, p.folder));
      await ctx.step("AC-19: the tab follows Issues and works like the others", async () => {
        const tab = await ctx.page.evaluate(() => {
          const tabs = [...document.querySelectorAll(".tabs__tab")] as HTMLElement[];
          const button = document.getElementById("tabbtn-requirements")!;
          return { after: tabs[tabs.indexOf(button) - 1]?.dataset.tab, controls: button.getAttribute("aria-controls"), selected: button.getAttribute("aria-selected") };
        });
        ctx.expect(tab.after === "issues" && tab.controls === "tab-requirements" && tab.selected === "true", JSON.stringify(tab));
        const picked = await ctx.page.evaluate(() => (document.getElementById("requirements-project") as HTMLSelectElement).value);
        ctx.expect(picked === p.folder, `picker shows ${picked}`);
      });
      await ctx.step("AC-20: high level with its low-level children; derived on top", async () => {
        const tree = await ctx.page.evaluate((h: string) => ({
          top: [...document.querySelectorAll("#req-tree > li > .req-row")].map((b) => (b as HTMLElement).dataset.qa),
          nested: [...document.querySelectorAll(`#req-tree [data-qa="req:${h}"] + ul .req-row`)].map((b) => (b as HTMLElement).dataset.qa),
        }), high);
        ctx.expect(JSON.stringify(tree.top) === JSON.stringify(["req:REQ-001", "req:REQ-003", "req:REQ-004"]), JSON.stringify(tree));
        ctx.expect(JSON.stringify(tree.nested) === JSON.stringify([`req:${low}`]), JSON.stringify(tree));
      });
      await ctx.step("AC-20: level and status filters", async () => {
        await ctx.page.select("#req-level", "low");
        await showsIds(ctx, ["REQ-002", "REQ-003"], "low only");
        await ctx.page.select("#req-level", "");
        await ctx.page.select("#req-status", "deprecated");
        await ctx.page.visible('[data-qa="req-empty"]');
        await ctx.page.select("#req-status", "");
        await showsIds(ctx, ["REQ-001", "REQ-002", "REQ-003", "REQ-004"], "all again");
      });
      await ctx.step("AC-20: search ranks matches and marks the words (BM25)", async () => {
        await ctx.page.type("#req-query", "ended session");
        await ctx.eventually("search results", async () => ((await ids(ctx))[0] === "REQ-002") || null);
        const marks = await ctx.page.evaluate(() => [...document.querySelectorAll(`[data-qa="req:REQ-002"] mark`)].map((m) => m.textContent));
        ctx.expect(marks.includes("ended") && marks.includes("session"), JSON.stringify(marks));
        await ctx.page.type("#req-query", "");
        await showsIds(ctx, ["REQ-001", "REQ-002", "REQ-003", "REQ-004"], "search cleared");
      });
      await ctx.step("AC-22: a project that is no git repository: the summary says why there is no trace", async () => {
        await ctx.eventually("the failed trace", async () => (await ctx.page.text("#req-trace-state")).startsWith("The trace failed: git ls-files") || null);
        const gaps = await ctx.page.evaluate(() => (document.getElementById("req-gaps") as HTMLInputElement).disabled);
        ctx.expect(gaps, "Gaps only is off without a trace (the bridge refuses a gap filter)");
      });
      await ctx.step("history names an import as an import, not as a session of that name", async () => {
        const who = await ctx.page.evaluate(() => (window as any).Views.whoText({ kind: "import", name: "docs/requirements.md" }));
        ctx.expect(who === "import (docs/requirements.md)", who);
      });
      await ctx.step("AC-21: the detail, its child and its issue", async () => {
        await openDetail(ctx, high);
        const detail = await ctx.page.evaluate(() => ({
          text: document.getElementById("req-detail-text")!.textContent,
          attrs: document.getElementById("req-detail-attrs")!.textContent,
          issues: [...document.querySelectorAll("#req-detail-issues li")].map((li) => li.textContent),
          history: [...document.querySelectorAll("#req-detail-history li")].map((li) => li.textContent),
        }));
        ctx.expect(detail.text === "Sessions message each other", JSON.stringify(detail));
        ctx.expect(detail.attrs!.includes(low), `children: ${detail.attrs}`);
        ctx.expect(detail.issues[0] === `#${issue} Messaging (defined)`, JSON.stringify(detail.issues));
        ctx.expect(detail.history.some((h: string | null) => h!.includes(p.name)), JSON.stringify(detail.history));
        await ctx.page.click(`[data-qa="req-link:${low}"]`);
        await ctx.eventually("the child opens", async () =>
          (await ctx.page.evaluate((i: string) => document.getElementById("req-detail-title")!.textContent!.startsWith(i), low)) || null);
        await openDetail(ctx, high);
        await ctx.page.click(`[data-qa="req-issue:${issue}"]`);
        await ctx.page.visible('[data-qa="issue-detail"]');
        ctx.expect(!(await ctx.page.evaluate(() => document.getElementById("tab-issues")!.hidden)), "the Issues tab is shown");
      });
      await ctx.step("AC-21: from an issue card, openRequirement opens it; text is literal", async () => {
        await ctx.page.evaluate((f: string) => ((window as any).openRequirement(f, "REQ-004"), true), p.folder);
        await ctx.eventually("REQ-004 opens", async () =>
          (await ctx.page.evaluate(() => !document.getElementById("tab-requirements")!.hidden && document.getElementById("req-detail-title")!.textContent!.startsWith("REQ-004"))) || null);
        const literal = await ctx.page.evaluate(() => ({
          text: document.getElementById("req-detail-text")!.textContent,
          markup: document.querySelectorAll("#req-detail-text img, #req-detail-text strong").length,
          ran: (window as any).__req ?? null,
        }));
        ctx.expect(literal.text === markup && literal.markup === 0 && literal.ran === null, JSON.stringify(literal));
      });
    },

    /* REQ-054: AC-1, AC-4..AC-7: both details share the panel's structure; an issue number on Requirements opens the issue's detail on Issues and a requirement id there opens its detail; Back restores the earlier view and its filters; a filtered-out item opens without changing the filters, an unknown one says not found; following links changes no history. */
    crosslinks: async (ctx) => {
      const p = await ctx.step("a project with a requirements keeper", () => project(ctx));
      const [high, other] = await ctx.step("two high-level requirements", async () => [
        await p.create("Sessions message each other"),
        await p.create("Logs rotate daily", { status: "approved" }),
      ]);
      const [issue, spare] = await ctx.step("an issue linked to the first, and one more", async () => {
        const n = await p.issue("Messaging");
        await p.update(high, { add_issues: [n] });
        return [n, await p.issue("Delivery")];
      });
      const histories = async () => JSON.stringify([
        (await ctx.pageOk({ method: "requirement", project: p.folder, id: high })).requirement.history,
        (await ctx.pageOk({ method: "requirement", project: p.folder, id: other })).requirement.history,
        (await ctx.pageOk({ method: "issue", project: p.folder, number: issue })).issue.history,
      ]);
      const before = await histories();
      const hash = () => ctx.page.evaluate(() => location.hash);
      const shown = () => ctx.page.evaluate(() => ({
        issues: !document.getElementById("tab-issues")!.hidden,
        requirements: !document.getElementById("tab-requirements")!.hidden,
        issue: (document.getElementById("issue-detail") as HTMLElement).hidden ? null : document.getElementById("issue-detail-title")?.textContent ?? null,
        req: document.getElementById("req-detail")!.hidden || document.getElementById("req-detail")!.classList.contains("pane--off") ? null : document.getElementById("req-detail-title")?.textContent ?? null,
        level: (document.getElementById("req-level") as HTMLSelectElement).value,
        status: (document.getElementById("req-status") as HTMLSelectElement).value,
      }));
      await ctx.step("open the tab on that project", () => openTab(ctx, p.folder));
      await ctx.step("AC-6: an unknown requirement first in a fresh page, then a real one opens", async () => {
        await ctx.page.evaluate((f: string) => { const W = window as any; W.Views.go({ ...W.Views.emptyState("requirements"), project: f, sel: "REQ-999" }, { push: true }); return true; }, p.folder);
        await ctx.eventually("REQ-999 not found", async () => ((await ctx.page.text('[data-qa="req-detail"]')).includes("REQ-999 not found")) || null);
        await ctx.page.click('[data-qa="nav:requirements:all"]');
        await ctx.page.click(row(high));
        await ctx.eventually("the real one", async () => ((await shown()).req?.startsWith(high) && (await ctx.page.text("#req-detail-text")) === "Sessions message each other") || null);
        // Back to the list for the next step: the detail replaces it on this tab.
        await ctx.page.click('[data-qa="req-detail-close"]');
        await ctx.eventually("the list again", async () => ((await shown()).req === null) || null);
      });
      const start = await ctx.step("a filter and a selection: both in the address", async () => {
        await ctx.page.select("#req-level", "high");
        await showsIds(ctx, [high, other], "high only");
        await openDetail(ctx, high);
        const h = await hash();
        ctx.expect(h.startsWith("#requirements?project=") && h.includes("level=high") && h.endsWith(`sel=${high}`), h);
        return h;
      });
      // A panel's structure: its parts in order (repeated sections once) and its header's parts.
      const structure = (selector: string) => ctx.page.evaluate((s: string) => {
        const panel = document.querySelector(s)!;
        const parts = [...panel.children].map((c) => c.className).filter((c, i, all) => c !== all[i - 1]);
        const head = [...panel.querySelector(".view-detail__head")!.children].map((c) => c.className);
        return JSON.stringify({ role: panel.getAttribute("role"), parts, head });
      }, selector);
      const reqShape = await structure('[data-qa="req-detail"]');
      await ctx.step("AC-5: the requirement lists its issue with its state", async () => {
        const issues = await ctx.page.evaluate(() => [...document.querySelectorAll("#req-detail-issues li")].map((li) => li.textContent));
        ctx.expect(issues[0] === `#${issue} Messaging (defined)`, JSON.stringify(issues));
      });
      await ctx.step("AC-4: the issue number opens Issues with the card's detail", async () => {
        await ctx.page.click(`[data-qa="req-issue:${issue}"]`);
        await ctx.eventually("the issue's detail", async () => ((await shown()).issue === "Messaging") || null);
        const s = await shown();
        ctx.expect(s.issues && !s.requirements, JSON.stringify(s));
        ctx.expect((await hash()).endsWith(`sel=%23${issue}`), await hash());
        ctx.expect(await ctx.page.isVisible('[data-qa="issue-detail"] .view-detail__back'), "the panel offers Back after a cross-link (X-2)");
      });
      await ctx.step("AC-1: the issue's and the requirement's details have one structure", async () => {
        const issueShape = (await structure('[data-qa="issue-detail"]')).replace(',"button button--quiet view-detail__back"', "");
        ctx.expect(issueShape === reqShape, `${issueShape} != ${reqShape}`);
      });
      await ctx.step("AC-5: the issue lists its requirement; its id opens that requirement", async () => {
        await ctx.page.click(`[data-qa="issue-detail"] [data-qa="issue-req:${high}"]`);
        await ctx.eventually("the requirement's detail", async () => ((await shown()).req?.startsWith(high)) || null);
        ctx.expect((await shown()).level === "high", "the Requirements filter is kept");
      });
      await ctx.step("AC-4: Back returns to the issue, Back again to the first view with its filter and selection", async () => {
        await ctx.page.evaluate(() => { history.back(); return true; });
        await ctx.eventually("back on the issue", async () => ((await shown()).issue === "Messaging") || null);
        await ctx.page.click('[data-qa="issue-detail"] .view-detail__back');
        await ctx.eventually("back on Requirements", async () => {
          const s = await shown();
          return (s.requirements && s.req?.startsWith(high) && s.level === "high") || null;
        });
        ctx.expect((await hash()) === start, `${await hash()} != ${start}`);
      });
      await ctx.step("a reload opens the same view", async () => {
        const url = await ctx.page.evaluate(() => { const u = new URL(location.href); u.searchParams.set("qa", `r${Date.now()}`); return u.toString(); });
        await ctx.page.goto(url);
        await ctx.eventually("the same view after a reload", async () => {
          const s = await shown();
          return (s.requirements && s.req?.startsWith(high) && s.level === "high") || null;
        });
      });
      await ctx.step("AC-6: a filtered-out requirement opens without changing the filters", async () => {
        await ctx.page.click('[data-qa="nav:requirements:all"]');
        await ctx.page.select("#req-status", "deprecated");
        await ctx.page.visible('[data-qa="req-empty"]');
        await ctx.page.click('.tabs__tab[data-tab="issues"]');
        await ctx.page.click(`#issue-open-${issue}`);
        await ctx.eventually("the issue's detail", async () => ((await shown()).issue === "Messaging") || null);
        await ctx.page.click(`[data-qa="issue-detail"] [data-qa="issue-req:${high}"]`);
        await ctx.eventually("the hidden requirement's detail", async () => ((await shown()).req?.startsWith(high)) || null);
        const s = await shown();
        ctx.expect(s.status === "deprecated" && s.level === "high", `filters changed: ${JSON.stringify(s)}`);
      });
      await ctx.step("AC-6: an unknown requirement and an unknown issue say not found", async () => {
        await ctx.page.evaluate((f: string) => { const W = window as any; W.Views.go({ ...W.Views.emptyState("requirements"), project: f, sel: "REQ-999" }, { push: true }); return true; }, p.folder);
        await ctx.eventually("REQ-999 not found", async () => ((await ctx.page.text('[data-qa="req-detail"]')).includes("REQ-999 not found")) || null);
        await ctx.page.evaluate((f: string) => { const W = window as any; W.Views.go({ ...W.Views.emptyState("issues"), project: f, sel: "#9999" }, { push: true }); return true; }, p.folder);
        await ctx.eventually("#9999 not found", async () => ((await ctx.page.text('[data-qa="issue-detail"]')).includes("Issue #9999 not found")) || null);
      });
      await ctx.step("Back that closes a panel moves focus to its card, not to a hidden node", async () => {
        await ctx.page.click('[data-qa="issue-detail-close"]');
        await ctx.page.click(`#issue-open-${issue}`);
        await ctx.eventually("the issue's detail", async () => ((await shown()).issue === "Messaging") || null);
        await ctx.page.evaluate(() => { (document.querySelector('[data-qa="issue-detail-close"]') as HTMLElement).focus(); history.back(); return true; });
        await ctx.eventually("closed, focus on the card", async () =>
          (await ctx.page.evaluate((n: number) => document.getElementById("issue-detail")!.hidden && document.activeElement?.id === `issue-open-${n}`, issue)) || null);
      });
      await ctx.step("Close after opening a row steps back: no second entry of the same view", async () => {
        await ctx.page.click('.tabs__tab[data-tab="requirements"]');
        await ctx.page.click('[data-qa="nav:requirements:all"]');
        await ctx.page.select("#req-status", "");
        await ctx.page.select("#req-level", "");
        await ctx.page.visible(row(other));
        // Let the tab's own refresh and poll pass first: a forced redraw of
        // the tree (pre-existing, it restores no focus) is not what this checks.
        await new Promise((r) => setTimeout(r, 2500));
        const before = await hash();
        await ctx.page.click(row(other));
        await ctx.eventually("the row's detail", async () => ((await shown()).req?.startsWith(other)) || null);
        const opened = await hash();
        await ctx.page.click('[data-qa="req-detail-close"]');
        await ctx.eventually("back on the list's own entry", async () => ((await hash()) === before) || null);
        // This Close went through history.back(): past a poll, no refresh redrew the list under the focus it gave back.
        await new Promise((r) => setTimeout(r, 2500));
        const back = await ctx.page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.qa ?? document.activeElement?.tagName);
        ctx.expect(back === `req:${other}`, `focus stays on the row after Close by Back: ${back}`);
        // history.length stops at the browser's cap (50 in Chrome) in a long run,
        // so step to the entries themselves: the opened one is still forward
        // (Close went back; a pushed or replaced entry would have dropped it).
        await ctx.page.evaluate(() => history.forward());
        await ctx.eventually("the opened entry stays forward, no duplicate", async () => ((await hash()) === opened) || null);
        await ctx.page.evaluate(() => history.back());
        await ctx.eventually("the list's entry again", async () => ((await hash()) === before && (await shown()).req === null) || null);
        // Two items open one after the other, where that can happen: the
        // Issues board, whose detail sits beside the cards. Close then closes;
        // it is no Back onto the first card.
        await ctx.page.click('.tabs__tab[data-tab="issues"]');
        await ctx.page.visible(`#issue-open-${spare}`);
        if ((await shown()).issue !== null) {
          await ctx.page.click('[data-qa="issue-detail-close"]');
          await ctx.eventually("no card open", async () => ((await shown()).issue === null) || null);
        }
        const board = await hash();
        await ctx.page.click(`#issue-open-${issue}`);
        await ctx.eventually("the first card", async () => ((await shown()).issue === "Messaging") || null);
        await ctx.page.click(`#issue-open-${spare}`);
        await ctx.eventually("the second card", async () => ((await shown()).issue === "Delivery") || null);
        await ctx.page.click('[data-qa="issue-detail-close"]');
        await ctx.eventually("closed, on the board", async () => ((await shown()).issue === null && (await hash()) === board) || null);
      });
      await ctx.step("a redraw of the tree keeps the focus on its row (#24)", async () => {
        /* REQ-054: C-1 (#24): the same keyboard behaviour as the Issues List: a row's focus stays on it when a poll or a new trace redraws the tree. */
        await ctx.page.click('.tabs__tab[data-tab="requirements"]');
        await ctx.page.visible(row(other));
        await ctx.page.evaluate((id: string) => {
          const W = window as any;
          W.__oldTree = document.querySelector("#req-tree")!.firstElementChild;
          (document.querySelector(`#req-tree [data-qa="req:${id}"]`) as HTMLElement).focus();
          W.refreshRequirements(true);
          return true;
        }, other);
        await ctx.eventually("the tree redrawn", async () => (await ctx.page.evaluate(() => !(window as any).__oldTree.isConnected)) || null);
        const kept = await ctx.page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.qa ?? document.activeElement?.tagName);
        ctx.expect(kept === `req:${other}`, `focus after a redraw of the tree: ${kept}`);
      });
      await ctx.step("AC-7: following links changed no issue or requirement", async () => {
        ctx.expect((await histories()) === before, "a history changed");
      });
    },

    /* REQ-044: AC-31: the tab shows labels (id and issues) in the tree, the search results, the detail and its links, updated within 5 seconds of a link made elsewhere; the create form links issues; labels are text only. */
    labels: async (ctx) => {
      const p = await ctx.step("a project with a requirements keeper", () => project(ctx));
      const [high, low] = await ctx.step("a requirement and its child", async () => {
        const high = await p.create("Sessions message each other");
        return [high, await p.create("A send to an ended session is refused", { level: "low", parent: high })];
      });
      const [six, seven] = await ctx.step("two issues", async () => [await p.issue("Messaging"), await p.issue("Delivery")]);
      const rowLabel = (id: string) => ctx.page.evaluate((i: string) => document.querySelector(`[data-qa="req:${i}"] .req-row__id`)?.textContent ?? null, id);
      await ctx.step("open the tab on that project", () => openTab(ctx, p.folder));
      ctx.expect((await rowLabel(high)) === high, `no issue yet: ${await rowLabel(high)}`);
      await ctx.step("a link made by the agent shows within 5 seconds", async () => {
        await p.update(high, { add_issues: [seven, six] });
        await ctx.eventually("the row's label", async () => ((await rowLabel(high)) === `${high} #${six} #${seven}`) || null, 5_000);
      });
      await ctx.step("search results show labels too", async () => {
        await ctx.page.type("#req-query", "message");
        await ctx.eventually("the match", async () => ((await rowLabel(high)) === `${high} #${six} #${seven}`) || null);
        await ctx.page.type("#req-query", "");
      });
      await ctx.step("the detail: its label as title; its child's link shows the child's label", async () => {
        await openDetail(ctx, high);
        const title = await ctx.page.text("#req-detail-title");
        ctx.expect(title === `${high} #${six} #${seven}`, title);
        ctx.expect((await ctx.page.text(`[data-qa="req-link:${low}"]`)) === low, "the child has no issue");
      });
      await ctx.step("the create form links issues; the label is text", async () => {
        await ctx.nav("requirements", "new");
        await ctx.page.type("#req-text", "Delivery states show <b>bold</b>");
        await ctx.page.type("#req-issues", `#${six}, ${seven}`);
        await ctx.page.click('[data-qa="req-save"]');
        await ctx.eventually("created with its label", async () =>
          ((await ctx.page.text("#req-detail-title")) === `REQ-003 #${six} #${seven}`) || null);
        const markup = await ctx.page.evaluate(() => document.querySelectorAll("#req-detail b, #req-tree b").length);
        ctx.expect(markup === 0, "text only");
      });
      await ctx.step("an unknown issue creates nothing and says which", async () => {
        await ctx.nav("requirements", "new");
        await ctx.page.type("#req-text", "Never created");
        await ctx.page.type("#req-issues", "9999");
        await ctx.page.click('[data-qa="req-save"]');
        await ctx.eventually("the refusal", async () => ((await ctx.page.text("#req-form-changed")).includes("#9999 not found")) || null);
        ctx.expect((await ids(ctx)).length === 3, "nothing created");
      });
    },

    /** AC-23, AC-24: the user creates (a refused check names the field),
     * edits, meets a change made meanwhile (409, the form kept), saves after
     * review; an agent's change appears while the tab is open; a project
     * whose folder is gone is read-only. */
    edit: async (ctx) => {
      const p = await ctx.step("a project with one requirement", async () => {
        const p = await project(ctx);
        await p.create("Sessions message each other");
        return p;
      });
      await ctx.step("open the tab on that project", () => openTab(ctx, p.folder));
      await ctx.step("AC-23: a refused check names the field and keeps the form", async () => {
        await ctx.page.click('[data-qa="nav:requirements:new"]');
        await ctx.page.visible('[data-qa="req-form"]');
        await ctx.page.type("#req-text", "Phones pair by QR code");
        await ctx.page.select("#req-form-level", "low");
        await ctx.page.click('[data-qa="req-save"]');
        await ctx.eventually("the field is named", async () =>
          ((await ctx.page.text("#req-form-changed")).startsWith("parent:")) || null);
        ctx.expect((await ctx.page.value("#req-text")) === "Phones pair by QR code", "the text is kept");
      });
      await ctx.step("AC-23: create as the user", async () => {
        await ctx.page.select("#req-parent", "REQ-001");
        await ctx.page.type("#req-note", "from the phone spec");
        await ctx.page.click('[data-qa="req-save"]');
        await ctx.eventually("REQ-002 created", async () =>
          ((await ctx.page.text("#req-detail-title")).startsWith("REQ-002")) || null);
        const history = await ctx.page.text("#req-detail-history");
        ctx.expect(history.includes("you") && history.includes("from the phone spec"), history);
      });
      await ctx.step("AC-23: a stale edit is refused (409); the form takes their change and keeps the user's", async () => {
        await ctx.page.click('[data-qa="req-edit"]');
        await ctx.page.visible('[data-qa="req-form"]');
        await ctx.page.type("#req-text", "Phones pair by a QR code with a one-time code");
        await p.update("REQ-002", { status: "approved" });
        await ctx.page.click('[data-qa="req-save"]');
        await ctx.eventually("the change meanwhile is named", async () =>
          ((await ctx.page.text("#req-form-changed")).includes("Taken into the form: status")) || null);
        ctx.expect((await ctx.page.value("#req-text")) === "Phones pair by a QR code with a one-time code", "the edit is kept");
        ctx.expect((await ctx.page.value("#req-form-status")) === "approved", "their status is taken, not reverted");
        await ctx.page.click('[data-qa="req-save"]');
        await ctx.eventually("saved after review", async () =>
          ((await ctx.page.text("#req-detail-text")) === "Phones pair by a QR code with a one-time code") || null);
        // The status badge sits in the shared panel's header, beside the title (REQ-054 C-5).
        const title = await ctx.page.text('[data-qa="req-detail"] .view-detail__head');
        ctx.expect(title.includes("approved"), `no lost update: ${title}`);
      });
      await ctx.step("AC-24: an agent's change shows while the tab is open", async () => {
        await ctx.page.click('[data-qa="nav:requirements:all"]');
        const t0 = performance.now();
        await p.create("Added by an agent");
        await ctx.page.visible(row("REQ-003"), 6000);
        ctx.expect(performance.now() - t0 < 6000, `${performance.now() - t0} ms`);
      });
      await ctx.step("a project whose folder is gone is read-only", async () => {
        await rename(p.folder, `${p.folder}-moved`);
        await ctx.eventually("the read-only note", async () =>
          ((await ctx.page.text("#requirements-note")).includes("read-only")) || null, 20_000);
        ctx.expect(!(await ctx.page.isVisible('[data-qa="nav:requirements:new"]')), "no New requirement");
      });
    },

    /** AC-22, AC-21: in a git repository the bridge traces the project: the
     * summary names the mode and counts each gap, a count lists those
     * requirements, Gaps only works, and a detail shows its tests. */
    trace: async (ctx) => {
      const p = await ctx.step("a project in a git repository", async () => {
        const p = await project(ctx);
        await p.create("Sessions message each other", { status: "approved" });
        await p.create("Messages are kept", { status: "approved" });
        gitRepo(p.folder, [["tests/a.rs", "/* REQ-002: kept */\n#[test]\nfn kept() {}\n"]]);
        await p.update("REQ-002", { add_issues: [await p.issue("Keep messages")] });
        return p;
      });
      await ctx.step("open the tab on that project", () => openTab(ctx, p.folder));
      await ctx.step("AC-22: the summary: as of, the mode, a count per gap", async () => {
        // The trace may lag the store by a refresh (it says "as of"): wait
        // for the one that read both requirements.
        const summary = await ctx.eventually("the current trace", async () => {
          const now = await ctx.page.evaluate(() => ({
            state: document.getElementById("req-trace-state")!.textContent!,
            gaps: [...document.querySelectorAll('[data-qa^="req-gap:"]')].map((b) => b.textContent),
            off: (document.getElementById("req-gaps") as HTMLInputElement).disabled,
          }));
          return JSON.stringify(now.gaps) === JSON.stringify(["G-1: 1", "G-6: 1"]) ? now : null;
        }, 30_000);
        ctx.expect(summary.state.startsWith("Trace ") && summary.state.includes("annotation mode"), summary.state);
        ctx.expect(JSON.stringify(summary.gaps) === JSON.stringify(["G-1: 1", "G-6: 1"]), JSON.stringify(summary.gaps));
        ctx.expect(!summary.off, "Gaps only works once there is a trace");
        await ctx.eventually("the list shows the gaps with the summary", async () =>
          (await ctx.page.evaluate(() => [...document.querySelectorAll('[data-qa="req:REQ-001"] .badge')].map((b) => b.textContent).join())).includes("G-1") || null, 5_000);
      });
      await ctx.step("AC-22: a count opens the list filtered to that gap", async () => {
        await ctx.page.click('[data-qa="req-gap:G-6"]');
        await showsIds(ctx, ["REQ-001"], "G-6 only");
        await ctx.page.click('[data-qa="req-gap-chip"]');
        await showsIds(ctx, ["REQ-001", "REQ-002"], "all again");
        await ctx.page.click('[data-qa="req-gaps"]');
        await showsIds(ctx, ["REQ-001"], "Gaps only");
        await ctx.page.click('[data-qa="req-gaps"]');
        await showsIds(ctx, ["REQ-001", "REQ-002"], "all again");
      });
      await ctx.step("AC-21: a detail shows its tests from the trace", async () => {
        await openDetail(ctx, "REQ-002");
        const tests = await ctx.eventually("its tests", async () => {
          const now = await ctx.page.evaluate(() => [...document.querySelectorAll("#req-detail-tests li")].map((li) => li.textContent));
          return JSON.stringify(now) === JSON.stringify(["tests/a.rs:1"]) ? now : null;
        }, 10_000);
        ctx.expect(tests.length === 1, JSON.stringify(tests));
      });
    },
  },
};
