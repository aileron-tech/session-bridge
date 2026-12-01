// The Issues tab (REQ-043, AC-18..AC-25): a project's board with a lane per
// SDLC state, a card's dialog with its criteria and history, and the user's
// moves. Issues are made and moved by a stand-in session over the control
// socket, as its issue tools would.
import { rename } from "node:fs/promises";
import type { Ctx, Domain } from "../framework/context";

type IssueInput = {
  title: string;
  assigned?: string;
  release?: string;
  requirements?: string[];
  blocker?: string;
  next_step?: string;
};
type MoveInput = { note?: string; result?: "pass" | "not_pass"; evidence?: string; commit?: string };


/* REQ-060: default-pipeline fixtures use PM assignment, a release and real phase actors. */
async function project(ctx: Ctx, bare = false) {
  const name = ctx.uid("dev");
  const projectName = ctx.uid("isp");
  const s = await ctx.bridge.addClaude(name, projectName);
  const sender = s.session_id as string;
  const actors = new Map<string, { session_id: string; name: string }>();
  const actor = async (role: string) => {
    const known = actors.get(role);
    if (known) return known;
    const added = await ctx.bridge.addClaude(ctx.uid(role), projectName);
    const result = await ctx.bridge.page({ method: "assign_role", session_id: added.session_id, role });
    ctx.expect(result.result !== "error", `assign_role: ${JSON.stringify(result)}`);
    const value = { session_id: String(added.session_id), name: String(added.name) };
    actors.set(role, value);
    return value;
  };
  let creator = sender;
  if (!bare) {
    const role = await ctx.bridge.page({ method: "assign_role", session_id: sender, role: "clarify" });
    ctx.expect(role.result !== "error", `assign_role: ${JSON.stringify(role)}`);
    actors.set("clarify", { session_id: sender, name });
    creator = (await actor("project-manager")).session_id;
    const release = await ctx.bridge.page({ method: "user_create_release", project: s.cwd, version: "0.8.0", title: "Release 0.8.0" });
    ctx.expect(release.result !== "error", `user_create_release: ${JSON.stringify(release)}`);
  }
  const create = async (fields: IssueInput) => {
    const reply = await ctx.bridge.rpc({ method: "create_issue", sender: creator, criteria: ["It works"], ...(!bare ? { release: "0.8.0" } : {}), ...fields });
    ctx.expect(reply.result === "issue_shown", `create_issue: ${JSON.stringify(reply)}`);
    return reply.issue.number as number;
  };
  const move = async (number: number, to: string, extra: MoveInput = {}) => {
    const current = await ctx.bridge.page({ method: "issue", project: s.cwd, number });
    const reply = to === "closed" && !current.issue.assigned
      ? await ctx.bridge.page({ method: "user_move_issue", project: s.cwd, version: current.issue.version, number, to, note: `to ${to}`, ...extra })
      : await ctx.bridge.rpc({ method: "move_issue", sender: current.issue.assigned, number, to, note: `to ${to}`, ...extra });
    ctx.expect(reply.result === "issue_shown", `move_issue: ${JSON.stringify(reply)}`);
    const role = to === "in-progress" || to === "fix" ? "developer" : to === "review" ? "reviewer" : to === "qa" ? "qa" : null;
    if (!bare && role) {
      const target = await actor(role);
      const assigned = await ctx.bridge.rpc({ method: "update_issue", sender: creator, number, assigned: target.session_id });
      ctx.expect(assigned.result === "issue_shown", `assign successor: ${JSON.stringify(assigned)}`);
    }
  };
  return { name, sender, projectName, folder: s.cwd as string, create, move, actor, creator };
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
    /* REQ-060: Release and assigned filters survive navigation without crossing projects. */
    pipeline: async (ctx) => {
      const p = await ctx.step("a project and release", () => project(ctx, true));
      await ctx.bridge.page({ method: "user_create_release", project: p.folder, version: "0.8.0", title: "Release 0.8.0" });
      // REQ-060: use real clean-home default roles; assignment proves provisioning.
      const assignment = await ctx.bridge.page({ method: "assign_role", session_id: p.sender, role: "project-manager" });
      ctx.expect(assignment.result !== "error", `assign_role: ${JSON.stringify(assignment)}`);
      const workerName = ctx.uid("clarify");
      const worker = await ctx.bridge.addClaude(workerName, p.projectName);
      const workerRole = await ctx.bridge.page({ method: "assign_role", session_id: worker.session_id, role: "clarify" });
      ctx.expect(workerRole.result !== "error", `assign_role: ${JSON.stringify(workerRole)}`);
      const developer = await ctx.bridge.addClaude(ctx.uid("developer"), p.projectName);
      const developerRole = await ctx.bridge.page({ method: "assign_role", session_id: developer.session_id, role: "developer" });
      ctx.expect(developerRole.result !== "error", `assign_role: ${JSON.stringify(developerRole)}`);
      const assigned = await p.create({ title: "Assigned pipeline issue", assigned: worker.session_id, release: "0.8.0" });
      const unassigned = await p.create({ title: "Unassigned pipeline issue" });
      const linkedUnassigned = await p.create({ title: "Unassigned release issue", release: "0.8.0" });
      await openBoard(ctx, p.folder);
      await ctx.page.visible(card(unassigned));
      await ctx.page.select('[data-qa="issues-release"]', "0.8.0");
      await ctx.page.visible(card(assigned));
      await ctx.page.hidden(card(unassigned));
      await ctx.page.click('[data-qa="issues-switch"] [data-value="list"]');
      await ctx.page.select('[data-qa="filter:release"] select', "0.8.0");
      await ctx.eventually("release filters the list", async () => {
        const rows = await ctx.page.evaluate(() => [...document.querySelectorAll('[data-qa="issues-table"] tbody tr')].map((r) => (r as HTMLElement).dataset.key));
        return rows.includes(String(assigned)) && rows.includes(String(linkedUnassigned)) && !rows.includes(String(unassigned));
      });
      await ctx.page.select('[data-qa="filter:assigned"] select', "-");
      await ctx.page.visible(`[data-qa="row:${linkedUnassigned}"]`);
      await ctx.page.hidden(`[data-qa="row:${assigned}"]`);
      await ctx.page.select('[data-qa="filter:assigned"] select', worker.session_id);
      await ctx.page.textContains(`[data-qa="row:${assigned}"]`, workerName);
      await ctx.step("assignee name and role changes redraw without losing focus", async () => {
        const result = await ctx.page.evaluate((id: string) => window.eval(`(() => {
          const session = sessions.find((s) => s.session_id === ${JSON.stringify(id)});
          const chip = document.querySelector('[data-qa="issues-table"] [data-qa="assignee:assigned"]');
          chip.focus();
          session.name = 'renamed-assignee';
          roleBook.assignments[session.name] = 'reviewer';
          renderList();
          const updated = document.querySelector('[data-qa="issues-table"] [data-qa="assignee:assigned"]');
          return { text: updated.textContent, title: updated.title, focused: document.activeElement === updated };
        })()`), worker.session_id);
        ctx.expect(result.text.includes("renamed-assignee") && result.title.includes("reviewer") && result.focused, JSON.stringify(result));
      });
      const hash = await ctx.page.evaluate(() => location.hash);
      ctx.expect(hash.includes("assigned=") && hash.includes("release=0.8.0"), `filters absent from ${hash}`);
      await ctx.step("move uses the stable session ID and surfaces a stale version", async () => {
        await ctx.eventually("developer roster and role", async () => (await ctx.page.evaluate(({ id, name }: { id: string; name: string }) => window.eval(`sessions.some((s) => s.session_id === ${JSON.stringify(id)}) && roleBook.assignments[${JSON.stringify(name)}] === 'developer'`), { id: developer.session_id, name: developer.name })) || null);
        await ctx.page.click(`[data-qa="row:${assigned}"]`);
        await ctx.page.click('[data-qa="issue-move:in-progress"]');
        const selector = '[data-qa="issue-move-assign:assigned"] select';
        await ctx.eventually("developer ID option", async () => (await ctx.page.evaluate(({ sel, id }: { sel: string; id: string }) => [...document.querySelectorAll<HTMLOptionElement>(`${sel} option`)].some((o) => o.value === id), { sel: selector, id: developer.session_id })) || null);
        await ctx.page.select(selector, developer.session_id);
        const changed = await ctx.bridge.rpc({ method: "update_issue", sender: p.sender, number: assigned, next_step: "Changed by another session" });
        ctx.expect(changed.result === "issue_shown", `update_issue: ${JSON.stringify(changed)}`);
        await ctx.page.click('[data-qa="issue-move-submit"]');
        await ctx.page.textContains("#issue-move-problem", "Changed since you opened it");
        await ctx.page.click('[data-qa="issue-detail-close"]');
      });
      await ctx.page.evaluate(() => location.reload());
      await ctx.page.visible(`[data-qa="row:${assigned}"]`, 15_000);
      ctx.expect((await ctx.page.evaluate(() => location.hash)).includes("release=0.8.0"), "release filter was not restored");
      await ctx.step("phase move assigns the selected developer", async () => {
        await ctx.page.click(`[data-qa="row:${assigned}"]`);
        await ctx.page.click('[data-qa="issue-move:in-progress"]');
        const selector = '[data-qa="issue-move-assign:assigned"] select';
        await ctx.eventually("developer ID option after reload", async () => (await ctx.page.evaluate(({ sel, id }: { sel: string; id: string }) => [...document.querySelectorAll<HTMLOptionElement>(`${sel} option`)].some((o) => o.value === id), { sel: selector, id: developer.session_id })) || null);
        await ctx.page.select(selector, developer.session_id);
        await ctx.page.click('[data-qa="issue-move-submit"]');
        await ctx.page.textContains("#issue-move-problem", "needs note");
        await ctx.page.type("#issue-move-note", "Begin development");
        await ctx.page.click('[data-qa="issue-move-submit"]');
        await ctx.page.textContains("#issue-detail-state", "In progress");
        await ctx.page.textContains('[data-qa="issue-detail"]', developer.name);
        await ctx.page.click('[data-qa="issue-detail-close"]');
        await ctx.page.select('[data-qa="filter:assigned"] select', developer.session_id);
        await ctx.page.visible(`[data-qa="row:${assigned}"]`);
      });
      await ctx.step("future-release work stays visible and outside active WIP", async () => {
        await ctx.page.evaluate(() => (document.querySelector('[data-qa="filter:assigned"] select') as HTMLSelectElement).focus());
        const futureRelease = await ctx.bridge.page({ method: "user_create_release", project: p.folder, version: "0.9.0", title: "Future release" });
        ctx.expect(futureRelease.result !== "error", `user_create_release: ${JSON.stringify(futureRelease)}`);
        const future = await p.create({ title: "Future queued issue", assigned: worker.session_id, release: "0.9.0" });
        await ctx.eventually("future release option", async () => (await ctx.page.evaluate(() => [...document.querySelectorAll<HTMLOptionElement>('[data-qa="filter:release"] select option')].some((o) => o.value === "0.9.0"))) || null);
        ctx.expect(await ctx.page.evaluate(() => document.activeElement === document.querySelector('[data-qa="filter:assigned"] select')), "filter focus was lost while options updated");
        await ctx.page.select('[data-qa="filter:release"] select', "0.9.0");
        await ctx.page.select('[data-qa="filter:assigned"] select', worker.session_id);
        await ctx.page.visible(`[data-qa="row:${future}"]`);
        await ctx.eventually("future assignment does not count as WIP", async () => {
          const session = (await ctx.bridge.sessions(p.folder)).find((s) => s.session_id === worker.session_id);
          return session?.working_on?.number === future && session.working_on.wip === 0;
        });
      });
      const other = await project(ctx, true);
      await other.create({ title: "Other project only" });
      await ctx.eventually("the other project option", async () => (await ctx.page.evaluate((f: string) => [...document.querySelectorAll<HTMLSelectElement>("#issues-project option")].some((o) => o.value === f), other.folder)) || null);
      await ctx.page.select("#issues-project", other.folder);
      await ctx.eventually("the other project board", async () => (await ctx.page.evaluate((f: string) => document.getElementById("issues-board")?.dataset.project === f, other.folder)) || null);
      await ctx.eventually("the other project list", async () => (await ctx.page.text('[data-qa="issues-table"]')).includes("Other project only"));
      ctx.expect(!(await ctx.page.text('[data-qa="issues-table"]')).includes("Assigned pipeline issue"), "previous project row leaked");
    },
    /** A-1 AC-33..AC-40: the List: every issue with closed ones, a search
     * with snippets, filters, sorts both ways, the address keeps the view and
     * a reload restores it, a row opens its panel, a session's move shows
     * within 5 seconds keeping the focused row, markup is text, and the
     * table's headers and rows work by keyboard. */
    /* REQ-060: list keeps its UI assertions under single assignment and default role guards. */
    list: async (ctx) => {
      const p = await ctx.step("a project with four issues, one closed", () => project(ctx));
      const markup = '<img src=x onerror="window.__list=1"> Checkout';
      const other = await ctx.bridge.addClaude(ctx.uid("clarify"), p.projectName);
      const otherRole = await ctx.bridge.page({ method: "assign_role", session_id: other.session_id, role: "clarify" });
      ctx.expect(otherRole.result !== "error", `assign_role: ${JSON.stringify(otherRole)}`);
      const [cart, nobody, closed, odd] = await ctx.step("create them", async () => [
        await p.create({ title: "Cart total is wrong", assigned: p.sender }),
        await p.create({ title: "Address form loses the postcode" }),
        await p.create({ title: "Old banner" }),
        await p.create({ title: markup, assigned: other.session_id }),
      ]);
      await ctx.step("close one, start one", async () => {
        await p.move(closed, "closed", { note: "not needed" });
        await p.move(cart, "in-progress");
      });
      const rows = () => ctx.page.evaluate(() => [...document.querySelectorAll('[data-qa="issues-table"] tbody tr')].map((r) => Number((r as HTMLElement).dataset.key)));
      await ctx.step("AC-33, AC-34: List shows every issue, closed included, with the seven current columns", async () => {
        await openBoard(ctx, p.folder);
        await ctx.page.click('[data-qa="issues-switch"] [data-value="list"]');
        await ctx.eventually("four rows", async () => (await rows()).length === 4);
        const heads: [string | null, string | null, string | null][] = await ctx.page.evaluate(() => [...document.querySelectorAll('[data-qa="issues-table"] th')].map((th) => [th.textContent, th.getAttribute("scope"), th.getAttribute("aria-sort")]));
        ctx.expect(heads.length === 7 && heads.every(([, scope]) => scope === "col"), JSON.stringify(heads));
        ctx.expect(heads.filter(([, , sort]) => sort === "none").length === 6, "six sortable columns");
        ctx.expect((await ctx.page.evaluate(() => location.hash)).includes("view=list"), "the hash has no view=list");
      });
      await ctx.step("AC-40: a title with markup is text", async () => {
        await ctx.page.textContains(`[data-qa="row:${odd}"]`, "<img src=x");
        ctx.expect(await ctx.page.evaluate(() => !document.querySelector('[data-qa="issues-table"] img') && !(window as any).__list), "markup was built");
      });
      await ctx.step("AC-35: a search lists the matches with their snippet marked", async () => {
        await ctx.page.type('[data-qa="filter:q"] input', "postcode");
        await ctx.eventually("one match", async () => JSON.stringify(await rows()) === JSON.stringify([nobody]));
        ctx.expect((await ctx.page.text(`[data-qa="row:${nobody}"] mark`)).toLowerCase() === "postcode", "no marked word");
        ctx.expect((await ctx.page.evaluate(() => location.hash)).includes("q=postcode"), "the hash has no query");
      });
      await ctx.step("AC-36: the state and assigned filters narrow and combine", async () => {
        await ctx.page.evaluate(() => {
          // Esc clears the search box (the filter bar's own key).
          const input = document.querySelector('[data-qa="filter:q"] input') as HTMLInputElement;
          input.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
        });
        await ctx.eventually("four again", async () => (await rows()).length === 4);
        await ctx.page.click('[data-qa="filter:state"] input[value="closed"]');
        await ctx.eventually("the closed one", async () => JSON.stringify(await rows()) === JSON.stringify([closed]));
        await ctx.page.click('[data-qa="filter:state"] input[value="closed"]');
        await ctx.page.select('[data-qa="filter:assigned"] select', "-");
        await ctx.eventually("the ownerless ones", async () => JSON.stringify((await rows()).sort()) === JSON.stringify([nobody, closed].sort()));
        await ctx.page.select('[data-qa="filter:assigned"] select', "");
        await ctx.eventually("four again", async () => (await rows()).length === 4);
      });
      await ctx.step("AC-37: a column sorts both ways and says so", async () => {
        await ctx.page.click('[data-qa="issues-table"] th:nth-child(2) button');
        await ctx.eventually("ascending", async () => (await ctx.page.evaluate(() => document.querySelector('[data-qa="issues-table"] th:nth-child(2)')!.getAttribute("aria-sort"))) === "ascending");
        await ctx.eventually("by title", async () => JSON.stringify(await rows()) === JSON.stringify([odd, nobody, cart, closed]));
        await ctx.page.click('[data-qa="issues-table"] th:nth-child(2) button');
        await ctx.eventually("descending", async () => JSON.stringify(await rows()) === JSON.stringify([closed, cart, nobody, odd]));
        ctx.expect((await ctx.page.evaluate(() => location.hash)).includes("sort=title%3Adesc") || (await ctx.page.evaluate(() => location.hash)).includes("sort=title:desc"), await ctx.page.evaluate(() => location.hash));
      });
      await ctx.step("AC-33: a reload restores the List and its sort", async () => {
        await ctx.page.evaluate(() => location.reload());
        await ctx.page.visible('[data-qa="issues-table"] tbody tr', 15_000);
        await ctx.eventually("the sorted list", async () => JSON.stringify(await rows()) === JSON.stringify([closed, cart, nobody, odd]));
        ctx.expect((await ctx.page.evaluate(() => document.querySelector('[data-qa="issues-switch"] [aria-checked="true"]')?.getAttribute("data-value"))) === "list", "not the List");
      });
      await ctx.step("AC-40: rows are reachable by keyboard; Enter opens; AC-38 the panel", async () => {
        await ctx.page.evaluate(() => (document.querySelector('[data-qa="issues-table"] tbody tr[tabindex="0"]') as HTMLElement).focus());
        await ctx.page.evaluate(() => document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })));
        ctx.expect((await ctx.page.evaluate(() => (document.activeElement as HTMLElement).dataset.key)) === String(cart), "ArrowDown did not move to the next row");
        await ctx.page.evaluate(() => document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })));
        await ctx.page.visible('[data-qa="issue-detail"]');
        await ctx.page.textContains('[data-qa="issue-detail"]', "Cart total is wrong");
        await ctx.page.textContains('[data-qa="issue-detail"]', "None linked.");
        await ctx.page.click('[data-qa="issue-detail-close"]');
      });
      await ctx.step("AC-39: a session's move shows within 5 seconds, the focused row kept", async () => {
        await ctx.page.evaluate((n: number) => (document.querySelector(`[data-qa="row:${n}"]`) as HTMLElement).focus(), cart);
        await p.move(cart, "review");
        await ctx.eventually("Review in its row", async () => (await ctx.page.text(`[data-qa="row:${cart}"]`)).includes("Review"), 8_000);
        ctx.expect((await ctx.page.evaluate(() => (document.activeElement as HTMLElement).dataset?.key)) === String(cart), "the focus left the row");
      });
      // What has the focus: a row's key and the control's data-qa, or a header's column.
      const focused = () => ctx.page.evaluate(() => {
        const a = document.activeElement as HTMLElement | null;
        const row = a?.closest("tr[data-key]") as HTMLElement | null;
        return JSON.stringify({ row: row?.dataset.key ?? null, qa: a === row ? null : a?.dataset.qa ?? null, col: a?.dataset.col ?? null, tag: a?.tagName ?? null });
      });
      const chip = `[data-qa="row:${cart}"] button[data-qa="assignee:assigned"]`;
      await ctx.step("AC-39, AC-40: a button in a row and a sort header keep the focus across a poll", async () => {
        await ctx.page.visible(chip);
        await ctx.page.evaluate((sel: string) => (document.querySelector(sel) as HTMLElement).focus(), chip);
        const want = JSON.stringify({ row: String(cart), qa: "assignee:assigned", col: null, tag: "BUTTON" });
        ctx.expect((await focused()) === want, `the chip took no focus: ${await focused()}`);
        await new Promise((r) => setTimeout(r, 2500));
        ctx.expect((await focused()) === want, `the chip lost the focus to a poll: ${await focused()}`);
        await ctx.page.evaluate(() => (document.querySelector('[data-qa="issues-table"] th:nth-child(1) button') as HTMLElement).focus());
        await new Promise((r) => setTimeout(r, 2500));
        ctx.expect((await focused()) === JSON.stringify({ row: null, qa: null, col: "number", tag: "BUTTON" }), `the header lost the focus to a poll: ${await focused()}`);
      });
      await ctx.step("AC-39: a session's move redraws the row and the focused chip in it keeps the focus", async () => {
        await ctx.page.evaluate((sel: string) => (document.querySelector(sel) as HTMLElement).focus(), chip);
        await p.move(cart, "fix", { result: "not_pass" });
        await ctx.eventually("Fix in its row", async () => (await ctx.page.text(`[data-qa="row:${cart}"]`)).includes("Fix"), 8_000);
        ctx.expect((await focused()) === JSON.stringify({ row: String(cart), qa: "assignee:assigned", col: null, tag: "BUTTON" }), `the chip lost the focus to the redraw: ${await focused()}`);
      });
      await ctx.step("AC-37, AC-40: a sort by keyboard (Enter on a header) keeps the focus on that header", async () => {
        const header = '[data-qa="issues-table"] th:nth-child(1)';
        await ctx.page.evaluate((sel: string) => (document.querySelector(`${sel} button`) as HTMLElement).focus(), header);
        const page = ctx.page as any;
        if (typeof page.send === "function") {
          // Chrome activates a focused button from the key's text (its keypress):
          // a keyDown without text reaches keydown listeners only.
          await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r", unmodifiedText: "\r" });
          await page.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
        } else {
          // Enter on a focused button is its click.
          await ctx.page.evaluate((sel: string) => (document.querySelector(`${sel} button`) as HTMLElement).click(), header);
        }
        await ctx.eventually("sorted by number", async () => (await ctx.page.evaluate((sel: string) => document.querySelector(sel)!.getAttribute("aria-sort"), header)) === "ascending" || null);
        await ctx.eventually("in number order", async () => JSON.stringify(await rows()) === JSON.stringify([cart, nobody, closed, odd]) || null);
        ctx.expect((await focused()) === JSON.stringify({ row: null, qa: null, col: "number", tag: "BUTTON" }), `the header lost the focus to the sort: ${await focused()}`);
      });
      await ctx.step("AC-38: Close of a row opened from the List steps back to the List's own entry, no duplicate", async () => {
        const hash = () => ctx.page.evaluate(() => location.hash);
        // Let the List's own refresh and poll pass first.
        await new Promise((r) => setTimeout(r, 2500));
        const before = await hash();
        await ctx.page.click(`[data-qa="row:${nobody}"]`);
        await ctx.page.textContains('[data-qa="issue-detail"]', "Address form loses the postcode");
        const opened = await hash();
        ctx.expect(opened !== before, "opening a row wrote no entry");
        await ctx.page.click('[data-qa="issue-detail-close"]');
        await ctx.eventually("back on the List's own entry", async () => ((await hash()) === before) || null);
        await ctx.page.hidden('[data-qa="issue-detail"]');
        // Past a poll: no redraw took the focus Close gave back.
        await new Promise((r) => setTimeout(r, 2500));
        const focus = await ctx.page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.qa ?? document.activeElement?.tagName);
        ctx.expect(focus === `row:${nobody}`, `focus is back on the row after Close: ${focus}`);
        // history.length stops at the browser's cap (50 in Chrome) in a long run,
        // so step to the entries themselves: the opened one is still forward
        // (Close went back; a pushed or replaced entry would have dropped it).
        await ctx.page.evaluate(() => history.forward());
        await ctx.eventually("the opened entry stays forward, no duplicate", async () => ((await hash()) === opened) || null);
        await ctx.page.evaluate(() => history.back());
        await ctx.eventually("the List's entry again", async () => ((await hash()) === before) || null);
        await ctx.page.hidden('[data-qa="issue-detail"]');
      });
      await ctx.step("AC-38: Close of an issue the List does not show puts focus in the List's search field", async () => {
        await ctx.page.type('[data-qa="filter:q"] input', "postcode");
        await ctx.eventually("one match", async () => JSON.stringify(await rows()) === JSON.stringify([nobody]));
        // The cart issue, opened by the address (a link, Back), is no row here.
        await ctx.page.evaluate((n: number) => {
          const views = (window as any).Views;
          location.hash = views.formatHash({ ...views.parseHash(location.hash), sel: `#${n}` });
        }, cart);
        await ctx.page.textContains('[data-qa="issue-detail"]', "Cart total is wrong");
        await ctx.page.click('[data-qa="issue-detail-close"]');
        await ctx.page.hidden('[data-qa="issue-detail"]');
        const focus = await ctx.page.evaluate(() => {
          const active = document.activeElement as HTMLElement | null;
          return active?.closest("[data-qa]")?.getAttribute("data-qa") ?? active?.tagName;
        });
        ctx.expect(focus === "filter:q", `focus is in the search field after Close: ${focus}`);
        await ctx.page.evaluate(() => {
          const input = document.querySelector('[data-qa="filter:q"] input') as HTMLInputElement;
          input.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
        });
        await ctx.eventually("four again", async () => (await rows()).length === 4);
      });
      await ctx.step("the state filter is one key: on the Board it says it applies to the List, and Clear removes it", async () => {
        await ctx.page.click('[data-qa="filter:state"] input[value="closed"]');
        await ctx.eventually("the closed one", async () => JSON.stringify(await rows()) === JSON.stringify([closed]));
        await ctx.page.click('[data-qa="issues-switch"] [data-value="board"]');
        await ctx.page.visible('[data-qa="issues-state-note"]');
        await ctx.page.textContains('[data-qa="issues-state-note"]', "applies to the List view");
        ctx.expect((await ctx.page.evaluate(() => location.hash)).includes("state=closed"), "the key was dropped on the Board");
        await ctx.page.click('[data-qa="issues-state-clear"]');
        await ctx.page.hidden('[data-qa="issues-state-note"]');
        ctx.expect(!(await ctx.page.evaluate(() => location.hash)).includes("state="), "the key stayed after Clear");
      });
      await ctx.step("AC-41: the board's link opens the List filtered to the finished issues, newest first, the search empty", async () => {
        await ctx.page.textContains('[data-qa="issues-closed-open"]', "1 finished issue in the List");
        await ctx.page.click('[data-qa="issues-closed-open"]');
        await ctx.eventually("the closed one in the List", async () => JSON.stringify(await rows()) === JSON.stringify([closed]));
        const view = await ctx.page.evaluate(() => ({ hash: location.hash, q: (document.querySelector('[data-qa="filter:q"] input') as HTMLInputElement).value }));
        ctx.expect(view.hash.includes("view=list") && view.hash.includes("state=closed") && !view.hash.includes("sort=") && view.q === "", JSON.stringify(view));
      });
      await ctx.step("AC-37: without a query the List is newest first", async () => {
        await ctx.page.click('[data-qa="filter:state"] input[value="closed"]');
        await ctx.eventually("newest first", async () => JSON.stringify(await rows()) === JSON.stringify([odd, closed, nobody, cart]));
      });
    },

    /** #19: each card names its current assigned session, with live,
     * waiting and unavailable states. Chips open their exact session;
     * a same-name session in a twin folder cannot replace the stored ID.
     * The assigned filter narrows the board and its open lane counts. */
    /* REQ-060: assigned keeps its UI assertions under single assignment and default role guards. */
    assigned: async (ctx) => {
      const p = await project(ctx);
      const [dev, rev, qa] = [p.name, `${p.projectName}-rev`, ctx.uid("qa")];
      const added = [];
      for (const name of [rev, qa]) {
        const session = await ctx.bridge.addClaude(name, p.projectName);
        const role = await ctx.bridge.page({ method: "assign_role", session_id: session.session_id, role: "clarify" });
        ctx.expect(role.result !== "error", `assign_role: ${JSON.stringify(role)}`);
        added.push(session);
      }
      const done = await p.create({ title: "Done", assigned: p.sender });
      await p.move(done, "closed", { note: "not needed" });
      const n = await p.create({ title: "Assigned", assigned: p.sender });
      const waiting = await p.create({ title: "Waiting", assigned: added[0].session_id });
      const ended = await p.create({ title: "Ended", assigned: added[1].session_id });
      const loose = await p.create({ title: "Nobody's" });
      const chip = (number: number) => `${card(number)} [data-qa="assignee:assigned"]`;
      const state = (number: number) => ctx.page.evaluate((sel: string) => (document.querySelector(sel) as HTMLElement | null)?.dataset.state ?? null, chip(number));
      await ctx.step("each card shows its current assigned session as a live chip, without the project prefix", async () => {
        await openBoard(ctx, p.folder);
        for (const [number, name] of [[n, dev], [waiting, "rev"], [ended, qa]] as const) {
          ctx.expect((await ctx.page.text(`${chip(number)} .assignee__name`)) === name, `${number} shows ${await ctx.page.text(`${chip(number)} .assignee__name`)}`);
          ctx.expect((await state(number)) === "live", `${number}: ${await state(number)}`);
          const fits = await ctx.page.evaluate((sel: string) => {
            const c = document.querySelector(sel)!.getBoundingClientRect();
            const l = document.querySelector(sel)!.closest(".lane")!.getBoundingClientRect();
            const chips = [...document.querySelectorAll(`${sel} .assignee`)].map((e) => e.getBoundingClientRect());
            const names = [...document.querySelectorAll(`${sel} .assignee__name`)] as HTMLElement[];
            return c.right <= l.right && c.left >= l.left && chips.every((r) => r.right <= c.right && r.width > 0) && names.every((e) => e.scrollWidth <= e.clientWidth + 1);
          }, card(number));
          ctx.expect(fits, "the card or its chips are wider than the lane, or a short name is cut");
        }
      });
      await ctx.step("a session waiting for you and one that ended are marked", async () => {
        ctx.bridge.setWaitingFor(rev, "Approve the plan");
        ctx.bridge.endSession(qa);
        await ctx.bridge.waitGone(qa);
        await ctx.eventually("the assigned reviewer waiting", async () => (await state(waiting)) === "asking", 20_000);
        await ctx.eventually("the assigned QA session unavailable", async () => (await state(ended)) === "ended", 20_000);
        await ctx.page.textContains(chip(waiting), "waiting for your answer");
        await ctx.page.textContains(chip(ended), "unavailable");
      });
      await ctx.step("an unavailable chip opens nothing; a twin folder's same name cannot replace its ID", async () => {
        const tag = await ctx.page.evaluate((sel: string) => document.querySelector(sel)?.tagName, chip(ended));
        ctx.expect(tag === "SPAN", `the unavailable chip is a ${tag}`);
        await ctx.bridge.addClaude(qa, ctx.uid("twin"));
        await ctx.page.evaluate(() => { (0, eval)("refreshSessions()"); });
        await Bun.sleep(3_000);
        ctx.expect((await state(ended)) === "ended", `a twin folder's ${qa} shows as ${await state(ended)}`);
      });
      await ctx.step("the assigned filter narrows the board; open counts are filtered and closed counts stay total", async () => {
        const counts = () => ctx.page.evaluate(() => ({
          lane: document.querySelector('[data-qa="lane:defined"] .lane__count')?.textContent,
          nav: document.querySelector('[data-qa="nav:issues:lane:defined"] .split__item-sub')?.textContent,
          closed: document.querySelector('[data-qa="lane:closed"] .lane__count')?.textContent,
          navClosed: document.querySelector('[data-qa="nav:issues:lane:closed"] .split__item-sub')?.textContent,
        }));
        const expectCounts = async (open: string, why: string) => {
          const c = await counts();
          ctx.expect(c.lane === open && c.nav === open && c.closed === "1" && c.navClosed === "1", `${why}: ${JSON.stringify(c)}`);
        };
        await expectCounts("4", "every assignee");
        await ctx.page.select('[data-qa="issues-owner"]', p.sender);
        await ctx.page.hidden(card(loose));
        await ctx.page.visible(card(n));
        await ctx.page.hidden(card(waiting));
        await ctx.page.hidden(card(ended));
        await expectCounts("1", `assigned ${dev}`);
        await ctx.page.select('[data-qa="issues-owner"]', ":none");
        await ctx.page.hidden(card(n));
        await ctx.page.visible(card(loose));
        await expectCounts("1", "unassigned");
        await ctx.page.select('[data-qa="issues-owner"]', "");
        await ctx.page.visible(card(n));
        await expectCounts("4", "every assignee again");
      });
      await ctx.step("a chip opens that session's chat", async () => {
        await ctx.page.click(chip(n));
        await ctx.page.visible("#tab-chats");
        await ctx.page.textContains("#thread-title", dev);
      });
    },

    /** AC-18..AC-20, AC-25: lanes in SDLC order with counts, cards with
     * #N, title, owner, requirement ids and a blocker mark, as text. */
    /* REQ-060: board keeps its UI assertions under single assignment and default role guards. */
    board: async (ctx) => {
      const p = await ctx.step("a project with three issues", () => project(ctx));
      const markup = '<img src=x onerror="window.__issue=1"> **bold**';
      const [first, blocked, plain] = await ctx.step("create them", async () => [
        await p.create({ title: "Cart total", assigned: p.sender, requirements: ["REQ-043"] }),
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
        await ctx.page.textContains(card(first), (await p.actor("developer")).name);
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
    /* REQ-060: move keeps its UI assertions under single assignment and default role guards. */
    move: async (ctx) => {
      const p = await ctx.step("a project with an owned issue", () => project(ctx));
      const n = await ctx.step("create it", () => p.create({ title: "Ship the cart", assigned: p.sender, next_step: "Write the test" }));
      const developer = await p.actor("developer");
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
        await ctx.page.select('[data-qa="issue-move-assign:assigned"] select', developer.session_id);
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
    /* REQ-060: refusals keeps its UI assertions under single assignment and default role guards. */
    refusals: async (ctx) => {
      const p = await ctx.step("an issue in review", () => project(ctx));
      const n = await ctx.step("create and move it", async () => {
        const n = await p.create({ title: "Review me", assigned: p.sender });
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
    /* REQ-060: missing keeps its UI assertions under single assignment and default role guards. */
    missing: async (ctx) => {
      const p = await ctx.step("a project with an issue", () => project(ctx));
      const n = await ctx.step("create it", () => p.create({ title: "Left behind", assigned: p.sender }));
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
    /* REQ-060: live keeps its UI assertions under single assignment and default role guards. */
    live: async (ctx) => {
      const p = await ctx.step("a project with an issue", () => project(ctx));
      const n = await ctx.step("create it", () => p.create({ title: "Live one", assigned: p.sender }));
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
