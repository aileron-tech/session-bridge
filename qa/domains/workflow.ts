// The workflow on the Issues tab (REQ-048, AC-11..AC-14): the graph, the
// editor with the bridge's check, the mapping of a removed state's issues,
// and "Save as SVG".
import type { Ctx, Domain } from "../framework/context";

type Json = Record<string, any>;

type IssueInput = {
  title: string;
  assigned?: string;
  release?: string;
  requirements?: string[];
  blocker?: string;
  next_step?: string;
};
type MoveInput = { note?: string; result?: "pass" | "not_pass"; evidence?: string; commit?: string };


/* REQ-060: create and hand off through the real default pipeline and stable IDs. */
async function project(ctx: Ctx) {
  const name = ctx.uid("wfdev");
  const projectName = ctx.uid("wfp");
  const s = await ctx.bridge.addClaude(name, projectName);
  const sender = s.session_id as string;
  const reply = await ctx.bridge.page({ method: "workflow", project: s.cwd });
  ctx.expect(reply.result === "workflow", `workflow: ${JSON.stringify(reply)}`);
  const actors = new Map<string, { session_id: string; name: string }>();
  const actor = async (role: string) => {
    const known = actors.get(role);
    if (known) return known;
    const added = await ctx.bridge.addClaude(ctx.uid(role), projectName);
    await ctx.pageOk({ method: "assign_role", session_id: added.session_id, role });
    const value = { session_id: String(added.session_id), name: String(added.name) };
    actors.set(role, value);
    return value;
  };
  const create = async (fields: IssueInput) => {
    const manager = await actor("project-manager");
    if (!actors.has("clarify")) {
      await ctx.pageOk({ method: "assign_role", session_id: sender, role: "clarify" });
      actors.set("clarify", { session_id: sender, name });
      await ctx.pageOk({ method: "user_create_release", project: s.cwd, version: "0.8.0", title: "Release 0.8.0" });
    }
    const r = await ctx.bridge.rpc({ method: "create_issue", sender: manager.session_id, criteria: ["It works"], assigned: sender, release: "0.8.0", ...fields });
    ctx.expect(r.result === "issue_shown", `create_issue: ${JSON.stringify(r)}`);
    return r.issue.number as number;
  };
  const move = async (number: number, to: string, extra: MoveInput = {}) => {
    const issue = (await ctx.pageOk({ method: "issue", project: s.cwd, number })).issue;
    const r = await ctx.bridge.rpc({ method: "move_issue", sender: issue.assigned, number, to, note: `to ${to}`, ...extra });
    ctx.expect(r.result === "issue_shown", `move_issue ${to}: ${JSON.stringify(r)}`);
    const role = to === "in-progress" || to === "fix" ? "developer" : to === "review" ? "reviewer" : to === "qa" ? "qa" : null;
    if (role) {
      const target = await actor(role);
      const manager = await actor("project-manager");
      const assigned = await ctx.bridge.rpc({ method: "update_issue", sender: manager.session_id, number, assigned: target.session_id });
      ctx.expect(assigned.result === "issue_shown", `assign successor: ${JSON.stringify(assigned)}`);
    }
  };
  return { name, sender, folder: s.cwd as string, create, move, actor };
}

async function openWorkflow(ctx: Ctx, folder: string) {
  await ctx.open("issues");
  await ctx.page.select("#issues-project", folder);
  await ctx.eventually(`the board of ${folder}`, async () =>
    (await ctx.page.evaluate((f: string) => document.getElementById("issues-board")?.dataset.project === f, folder)) || null);
  await ctx.nav("issues", "workflow");
  await ctx.page.visible('[data-qa="wf-graph"] svg', 10_000);
}

const graph = (ctx: Ctx) => ctx.page.evaluate(() => {
  const svg = document.querySelector('[data-qa="wf-graph"] svg')!;
  return {
    nodes: svg.querySelectorAll("g.wf-node").length,
    edges: svg.querySelectorAll("path.wf-edge").length,
    labels: [...svg.querySelectorAll("text.wf-label")].map((t) => t.textContent),
    html: svg.outerHTML,
  };
});

/* REQ-060: assignment rules and release marks are checked by the real bridge. */
export async function a1Probe(ctx: Pick<Ctx, "pageOk" | "expect">, folder: string) {
  const reply = await ctx.pageOk({ method: "workflow", project: folder });
  ctx.expect(reply.workflow.states.some((s: Json) => "release" in s), "the workflow reply is missing required release metadata");
}

export const workflow: Domain = {
  name: "workflow",
  actions: {
    /** AC-11: the default workflow as a graph with every state and
     * transition and their guard labels; the same workflow draws the same
     * SVG; a label with markup is text. */
    graph: async (ctx) => {
      const p = await ctx.step("a project", () => project(ctx));
      await ctx.step("open its workflow", () => openWorkflow(ctx, p.folder));
      const first = await ctx.step("every state and transition, with guards", async () => {
        const g = await graph(ctx);
        ctx.expect(g.nodes === 8 && g.edges === 10, `${g.nodes} nodes, ${g.edges} edges`);
        ctx.expect(g.labels.includes("PASS, evidence, not owner") && g.labels.includes("reason"), g.labels.join(" | "));
        await ctx.page.textContains('[data-qa="wf-list"]', "Any open state to Closed: reason");
        return g;
      });
      await ctx.step("the same workflow draws the same SVG", async () => {
        await ctx.nav("issues", "workflow");
        await ctx.page.evaluate(() => { (0, eval)("renderWorkflowPane(true)"); });
        ctx.expect((await graph(ctx)).html === first.html, "the drawing changed");
      });
      await ctx.step("a label with markup is text", async () => {
        const current = await ctx.pageOk({ method: "workflow", project: p.folder });
        const next = JSON.parse(JSON.stringify(current.workflow));
        next.states.find((s: Json) => s.id === "review").label = '<img src=x onerror="window.__wf=1">';
        await ctx.pageOk({ method: "user_save_workflow", project: p.folder, version: current.version, workflow: next, moves: {} });
        await ctx.page.evaluate(() => { (0, eval)("refreshWorkflow(true)"); });
        await ctx.page.textContains('[data-qa="wf-graph"]', "<img src=x", 10_000);
        const built = await ctx.page.evaluate(() => document.querySelectorAll('[data-qa="wf-graph"] img').length + ((window as any).__wf ? 1 : 0));
        ctx.expect(built === 0, "the label was rendered as markup");
      });
    },

    /** AC-12: the user adds and relabels states, adds transitions with a
     * guard; the page checks before saving and shows an error at its state. */
    edit: async (ctx) => {
      const p = await ctx.step("a project", () => project(ctx));
      await ctx.step("open the editor", async () => {
        await openWorkflow(ctx, p.folder);
        await ctx.page.click('[data-qa="wf-edit"]');
        await ctx.page.visible('[data-qa="wf-editor"]');
        await ctx.page.textContains('[data-qa="wf-errors"]', "No problems", 10_000);
      });
      await ctx.step("relabel a state", async () => {
        await ctx.page.type('[data-qa="wf-state:2"] [data-qa="wf-state-label"]', "Code review");
        await ctx.page.textContains('[data-qa="wf-graph"]', "Code review", 5_000);
      });
      await ctx.step("a new state is unreachable: its error is at its row and on the graph", async () => {
        await ctx.page.click('[data-qa="wf-add-state"]');
        await ctx.page.type('[data-qa="wf-state:7"] [data-qa="wf-state-id"]', "blocked");
        await ctx.page.type('[data-qa="wf-state:7"] [data-qa="wf-state-label"]', "Blocked");
        await ctx.eventually("the row's problem", async () => (await ctx.page.text('[data-qa="wf-state:7"] [data-qa="wf-row-problem"]')).trim() || null, 10_000);
        const marked = await ctx.page.evaluate(() => !!document.querySelector('[data-qa="wf-graph"] g.wf-node--error[data-state="blocked"]'));
        ctx.expect(marked, "the state is not marked on the graph");
      });
      await ctx.step("typing an id through a saved one leaves that state's moves", async () => {
        const fixMoves = () => ctx.page.evaluate(() => ((0, eval)("draftOut()").transitions as Json[]).filter((t) => t.from === "fix" || t.to === "fix").length);
        const before = await fixMoves();
        await ctx.page.click('[data-qa="wf-add-state"]');
        await ctx.page.type('[data-qa="wf-state:8"] [data-qa="wf-state-id"]', "fixed");
        await ctx.page.type('[data-qa="wf-state:8"] [data-qa="wf-state-label"]', "Fixed");
        const after = await fixMoves();
        ctx.expect(before > 0 && after === before, `Fix had ${before} moves, now ${after}`);
        await ctx.page.click('[data-qa="wf-state:8"] [data-qa="wf-state-remove"]');
      });
      await ctx.step("two transitions with a guard make it valid", async () => {
        await ctx.page.click('[data-qa="wf-add-transition"]');
        await ctx.page.select('[data-qa="wf-transition:10"] select[aria-label^="From"]', "in-progress");
        await ctx.page.select('[data-qa="wf-transition:10"] select[aria-label^="To"]', "blocked");
        await ctx.page.click('[data-qa="wf-add-transition"]');
        await ctx.page.select('[data-qa="wf-transition:11"] select[aria-label^="From"]', "blocked");
        await ctx.page.select('[data-qa="wf-transition:11"] select[aria-label^="To"]', "in-progress");
        await ctx.page.click('[data-qa="wf-transition:11"] [data-qa="wf-guard-owner"]');
        await ctx.page.textContains('[data-qa="wf-errors"]', "No problems", 10_000);
      });
      await ctx.step("someone saved meanwhile: refused, the edits kept", async () => {
        const current = await ctx.pageOk({ method: "workflow", project: p.folder });
        await ctx.pageOk({ method: "user_save_workflow", project: p.folder, version: current.version, workflow: current.workflow, moves: {} });
        await ctx.page.click('[data-qa="wf-save"]');
        await ctx.page.textContains('[data-qa="wf-save-problem"]', `changed meanwhile (now version ${current.version + 1})`, 10_000);
        const rows = await ctx.page.evaluate(() => document.querySelectorAll('[data-qa="wf-states"] tr').length);
        ctx.expect(rows === 8, `${rows} state rows after the refusal`);
      });
      await ctx.step("save again: the bridge keeps it", async () => {
        await ctx.page.click('[data-qa="wf-save"]');
        await ctx.page.hidden('[data-qa="wf-editor"]', 10_000);
        const saved = await ctx.pageOk({ method: "workflow", project: p.folder });
        ctx.expect(saved.version === 2 && saved.workflow.states.some((s: Json) => s.id === "blocked" && s.label === "Blocked"), JSON.stringify(saved.workflow.states));
        const guard = saved.workflow.transitions.find((t: Json) => t.from === "blocked" && t.to === "in-progress")?.guard;
        ctx.expect(guard?.owner === true, `guard: ${JSON.stringify(guard)}`);
      });
    },

    /** AC-13: removing a state that holds issues asks, on the page, where its
     * issues go and how many; the save moves them. */
    /* REQ-060: removed retains real workflow validation under the assigned contract. */
    removed: async (ctx) => {
      const p = await ctx.step("an issue in Fix", () => project(ctx));
      const n = await ctx.step("move it there", async () => {
        const n = await p.create({ title: "Needs a fix" });
        await p.move(n, "in-progress");
        await p.move(n, "review");
        await p.move(n, "fix", { result: "not_pass" });
        return n;
      });
      await ctx.step("remove Fix in the editor", async () => {
        await openWorkflow(ctx, p.folder);
        await ctx.page.click('[data-qa="wf-edit"]');
        await ctx.page.visible('[data-qa="wf-editor"]');
        await ctx.page.click('[data-qa="wf-state:3"] [data-qa="wf-state-remove"]');
        await ctx.page.textContains('[data-qa="wf-moving"]', "1 issue in Fix move to", 10_000);
      });
      await ctx.step("the save needs a target; no browser dialog", async () => {
        await ctx.page.click('[data-qa="wf-save"]');
        await ctx.page.textContains('[data-qa="wf-save-problem"]', "Choose where the issues of Fix go");
        ctx.expect((await ctx.page.dialogs()).length === 0, "a browser dialog opened");
      });
      await ctx.step("move them to Review and save", async () => {
        await ctx.page.select('[data-qa="wf-moving:fix"] select', "review");
        await ctx.page.click('[data-qa="wf-save"]');
        await ctx.page.hidden('[data-qa="wf-editor"]', 10_000);
        const issue = (await ctx.pageOk({ method: "issue", project: p.folder, number: n })).issue;
        ctx.expect(issue.state === "review", `state ${issue.state}`);
        ctx.expect(issue.history.at(-1)?.kind === "workflow", JSON.stringify(issue.history.at(-1)));
      });
    },

    /** A-1 AC-21 and the editor: the example rules (D-9), a rule's error at
     * its rule, no rules on the start state, one release mark; the graph
     * and the list show the rules; a move into a ruled state offers the
     * live sessions holding the role and assigns in the same move (D-11),
     * an explicit wrong role is refused; completion may queue an unassigned successor. */
    /* REQ-060: rules retains real workflow validation under the assigned contract. */
    rules: async (ctx) => {
      const p = await ctx.step("a project with a developer, a reviewer and a qa session", async () => {
        const base = await project(ctx);
        const qa = await base.actor("qa");
        await base.actor("reviewer");
        return { ...base, qa: qa.session_id };
      });
      await ctx.step("open the editor; the start state takes no rules", async () => {
        await a1Probe(ctx, p.folder);
        await openWorkflow(ctx, p.folder);
        await ctx.page.evaluate(() => { (0, eval)("refreshWorkflow(true)"); });
        // The default workflow marks Released (D-14).
        await ctx.eventually("the release mark", async () => ctx.page.evaluate(() => !!(0, eval)("wfReply")?.workflow.states.some((s: Json) => s.release)));
        await ctx.page.click('[data-qa="wf-edit"]');
        await ctx.page.visible('[data-qa="wf-editor"]');
        ctx.expect(await ctx.page.evaluate(() => (document.querySelector('[data-qa="wf-state:0"] [data-qa="wf-rule-add"]') as HTMLButtonElement).disabled), "the start state offers Add rule");
        ctx.expect(await ctx.page.evaluate(() => (document.querySelector('[data-qa="wf-state:5"] [data-qa="wf-state-release"]') as HTMLInputElement).checked), "Released is not the release state");
      });
      await ctx.step("the example rules, shown on the graph and in the list", async () => {
        await ctx.page.click('[data-qa="wf-example-rules"]');
        await ctx.page.textContains('[data-qa="wf-example-note"]', "Example rules set on In progress, Review, QA");
        await ctx.page.textContains('[data-qa="wf-graph"]', "needs assigned: qa", 5_000);
        await ctx.page.textContains('[data-qa="wf-list"]', "needs assigned: reviewer or architect");
        await ctx.page.textContains('[data-qa="wf-state:4"] [data-qa="wf-rule-roles"]', "qa");
      });
      await ctx.step("the single assigned field cannot be added twice; canonical validation rejects duplicate rules", async () => {
        ctx.expect(await ctx.page.evaluate(() => (document.querySelector('[data-qa="wf-state:4"] [data-qa="wf-rule-add"]') as HTMLButtonElement).disabled), "Add rule permits a duplicate assigned field");
        // An imported malformed draft still reports its error at the rule.
        await ctx.page.evaluate(() => { (0, eval)('wfDraft.states.find((s) => s.id === "qa").rules.push({ field: "assigned", roles: ["qa"] }); changed(true)'); });
        await ctx.page.textContains('[data-qa="wf-state:4"] [data-qa="wf-rule:1"] [data-qa="wf-rule-problem"]', "listed twice", 10_000);
        const before = await ctx.pageOk({ method: "workflow", project: p.folder });
        const draft = await ctx.page.evaluate(() => (0, eval)("draftOut()"));
        const checked = await ctx.pageOk({ method: "workflow_check", project: p.folder, workflow: draft, moves: {} });
        ctx.expect(checked.errors.some((problem: { state?: string; rule?: number; text: string }) => problem.state === "qa" && problem.rule === 1 && problem.text.includes("listed twice")), JSON.stringify(checked));
        const refused = await ctx.bridge.page({ method: "user_save_workflow", project: p.folder, version: before.version, workflow: draft, moves: {} });
        ctx.expect(refused.result === "error", `duplicate rules saved: ${JSON.stringify(refused)}`);
        const after = await ctx.pageOk({ method: "workflow", project: p.folder });
        ctx.expect(JSON.stringify(after) === JSON.stringify(before), "duplicate-rule refusal changed the saved workflow");
        await ctx.page.click('[data-qa="wf-state:4"] [data-qa="wf-rule:1"] [data-qa="wf-rule-remove"]');
        await ctx.eventually("no errors after removing the invalid rule", async () => ctx.page.evaluate(() => !document.querySelector('[data-qa="wf-errors"] .wf-editor__error') && !document.querySelector('[data-qa="wf-state:4"] .wf-rule[data-error]')), 10_000);
        if (!(await ctx.page.evaluate(() => (0, eval)("roleBook").roles.some((r: Json) => r.name === "architect")))) {
          await ctx.page.textContains('[data-qa="wf-state:2"] [data-qa="wf-rule-problem"]', "Note:", 10_000);
        }
      });
      await ctx.step("one release state: ticking another unticks it", async () => {
        await ctx.page.click('[data-qa="wf-state:4"] [data-qa="wf-state-release"]');
        const marks = await ctx.page.evaluate(() => [...document.querySelectorAll('[data-qa="wf-state-release"]')].map((b) => (b as HTMLInputElement).checked));
        ctx.expect(marks.filter(Boolean).length === 1 && marks[4], JSON.stringify(marks));
        await ctx.page.click('[data-qa="wf-state:5"] [data-qa="wf-state-release"]');
      });
      await ctx.step("save: the rules and the mark are kept", async () => {
        await ctx.page.click('[data-qa="wf-save"]');
        await ctx.page.hidden('[data-qa="wf-editor"]', 10_000);
        const saved = await ctx.page.evaluate(async (f: string) => (await (window as any).call({ method: "workflow", project: f })).workflow.states, p.folder);
        const qa = saved.find((s: Json) => s.id === "qa");
        ctx.expect(JSON.stringify(qa.rules) === JSON.stringify([{ field: "assigned", roles: ["qa"] }]), JSON.stringify(qa));
        ctx.expect(saved.find((s: Json) => s.id === "released")?.release === true && saved.filter((s: Json) => s.release).length === 1, JSON.stringify(saved));
        await ctx.page.textContains('[data-qa="wf-graph"]', "needs assigned: qa");
      });
      const n = await ctx.step("an issue completed by a developer and assigned to its reviewer", async () => {
        const n = await p.create({ title: "Ready for QA" });
        await p.move(n, "in-progress");
        await p.move(n, "review");
        return n;
      });
      await ctx.step("moving it to QA offers QA sessions; an explicit wrong role is refused without mutation", async () => {
        await ctx.nav("issues", "lane:review");
        await ctx.eventually("the card", async () => ctx.page.isVisible(`article[data-qa="issue:${n}"]`), 15_000);
        await ctx.page.click(`article[data-qa="issue:${n}"] .issue__open`);
        await ctx.page.visible('[data-qa="issue-detail"]');
        await ctx.page.click('[data-qa="issue-move:qa"]');
        await ctx.page.visible('[data-qa="issue-move-assign:assigned"]');
        const offered = await ctx.page.evaluate(() => [...document.querySelectorAll('[data-qa="issue-move-assign:assigned"] option')].map((o) => (o as HTMLOptionElement).value));
        ctx.expect(offered.includes(p.qa) && !offered.includes(p.sender), `offered: ${offered.join(", ")}`);
        await ctx.page.textContains('[data-qa="issue-move-assign"]', "holding qa");
        const before = (await ctx.pageOk({ method: "issue", project: p.folder, number: n })).issue;
        const refused = await ctx.bridge.page({ method: "user_move_issue", project: p.folder, number: n, version: before.version, to: "qa", note: "Reviewed.", result: "pass", evidence: "Read the diff.", assign: { assigned: p.sender } });
        ctx.expect(refused.result === "error" && refused.message.includes("assigned"), `wrong-role move: ${JSON.stringify(refused)}`);
        const after = (await ctx.pageOk({ method: "issue", project: p.folder, number: n })).issue;
        ctx.expect(JSON.stringify(after) === JSON.stringify(before), "wrong-role refusal changed the issue or its history");
      });
      await ctx.step("completing review without a new assignee queues QA unassigned", async () => {
        await ctx.page.type('[data-qa="issue-move-note"]', "Reviewed.");
        await ctx.page.type('[data-qa="issue-move-evidence"]', "Read the diff.");
        await ctx.page.click('[data-qa="issue-move-submit"]');
        await ctx.page.textContains("#issues-note", `#${n} moved to QA`, 10_000);
        const issue = (await ctx.pageOk({ method: "issue", project: p.folder, number: n })).issue;
        ctx.expect(issue.state === "qa" && !issue.assigned, JSON.stringify(issue));
        ctx.expect(issue.history.at(-1)?.to === "qa", JSON.stringify(issue.history.at(-1)));
        await ctx.page.click('[data-qa="issue-detail-close"]');
      });
      const chosen = await ctx.step("another completed issue in review", async () => {
        const number = await p.create({ title: "Ready for assigned QA" });
        await p.move(number, "in-progress");
        await p.move(number, "review");
        return number;
      });
      await ctx.step("chosen in the same move: assigned and moved together", async () => {
        await ctx.eventually("the next reviewed card", async () => ctx.page.isVisible(`article[data-qa="issue:${chosen}"]`), 15_000);
        await ctx.page.click(`article[data-qa="issue:${chosen}"] .issue__open`);
        await ctx.page.click('[data-qa="issue-move:qa"]');
        await ctx.page.type('[data-qa="issue-move-note"]', "Reviewed with a QA assignee.");
        await ctx.page.type('[data-qa="issue-move-evidence"]', "Read the second diff.");
        await ctx.page.select('[data-qa="issue-move-assign:assigned"] select', p.qa);
        await ctx.page.click('[data-qa="issue-move-submit"]');
        await ctx.page.textContains("#issues-note", `#${chosen} moved to QA`, 10_000);
        const issue = (await ctx.page.evaluate(async (a: Json) => (await (window as any).call({ method: "issue", project: a.f, number: a.n })).issue, { f: p.folder, n: chosen }));
        ctx.expect(issue.state === "qa" && issue.assigned === p.qa, JSON.stringify({ state: issue.state, assigned: issue.assigned }));
        ctx.expect(issue.history.at(-1)?.to === "qa", JSON.stringify(issue.history.at(-1)));
        ctx.expect((await ctx.page.dialogs()).length === 0, "a browser dialog opened");
      });
    },

    /** AC-14: "Save as SVG" gives the drawing as a file. */
    svg: async (ctx) => {
      const p = await ctx.step("a project", () => project(ctx));
      await ctx.step("open its workflow", () => openWorkflow(ctx, p.folder));
      await ctx.step("Save as SVG gives an SVG file of the drawing", async () => {
        await ctx.page.evaluate(() => {
          const W = window as any;
          const create = URL.createObjectURL;
          URL.createObjectURL = (b: Blob) => { W.__blob = b; return create(b); };
          const click = HTMLAnchorElement.prototype.click;
          HTMLAnchorElement.prototype.click = function (this: HTMLAnchorElement) { if (this.download) { W.__download = this.download; return; } return click.call(this); };
        });
        await ctx.page.click('[data-qa="wf-save-svg"]');
        const saved: { name: string; type: string; text: string } = await ctx.eventually("the file", async () => ctx.page.evaluate(async () => {
          const W = window as any;
          return W.__blob ? { name: W.__download, type: W.__blob.type, text: await W.__blob.text() } : null;
        }));
        ctx.expect(saved.name.startsWith("workflow-") && saved.name.endsWith(".svg") && saved.type === "image/svg+xml", JSON.stringify({ name: saved.name, type: saved.type }));
        ctx.expect(saved.text.startsWith("<?xml") && saved.text.includes("<svg") && saved.text.includes("<style>") && saved.text.includes("Review"), saved.text.slice(0, 120));
      });
    },
  },
};
