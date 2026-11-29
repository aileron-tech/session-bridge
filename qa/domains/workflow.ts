// The workflow on the Issues tab (REQ-048, AC-11..AC-14): the graph, the
// editor with the bridge's check, the mapping of a removed state's issues,
// and "Save as SVG". Skipped while the bridge has no `workflow` method.
import type { Ctx, Domain } from "../framework/context";
import { Skip } from "../framework/context";

type Json = Record<string, any>;

/** A live stand-in in a new project; its issues and moves over the socket. */
async function project(ctx: Ctx) {
  const name = ctx.uid("wfdev");
  const s = await ctx.bridge.addClaude(name, ctx.uid("wfp"));
  const sender = s.session_id as string;
  const reply = await ctx.bridge.page({ method: "workflow", project: s.cwd }).catch((e: Error) => ({ result: "error", message: e.message }));
  if (reply.result !== "workflow") throw new Skip(`the bridge has no workflow yet (${String(reply.message ?? reply.result).split(", expected")[0]})`);
  const create = async (fields: Json) => {
    const r = await ctx.bridge.rpc({ method: "create_issue", sender, criteria: ["It works"], owner: name, ...fields });
    ctx.expect(r.result === "issue_shown", `create_issue: ${JSON.stringify(r)}`);
    return r.issue.number as number;
  };
  const move = async (number: number, to: string, extra: Json = {}) => {
    const r = await ctx.bridge.rpc({ method: "move_issue", sender, number, to, note: `to ${to}`, ...extra });
    ctx.expect(r.result === "issue_shown", `move_issue ${to}: ${JSON.stringify(r)}`);
  };
  return { name, folder: s.cwd as string, create, move };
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

// REQ-048 A-1 (assignment rules, the release mark). With QA_A1_STUB=1, a
// page stand-in keeps the rules and the mark the bridge does not know yet:
// it adds them to the workflow, check, board and issue replies, checks the
// target's rules and `assign` on the user's moves as the agreed contract
// says, and forwards the rest without them.
const a1Stubbed = process.env.QA_A1_STUB === "1";

async function a1Stub(ctx: Ctx, roles: Record<string, string>) {
  if (!a1Stubbed) return;
  await ctx.page.evaluate((roles: Record<string, string>) => {
    const W = window as any;
    W.__realCall ??= W.call;
    const real = W.__realCall;
    // The page's own globals, read when a call comes: made here, since the
    // page's policy refuses eval at run time.
    const page = (0, eval)("() => ({ sessions, roleBook })");
    const state = (W.__a1 = { rules: {} as Record<string, Json[]>, release: "released" as string | null, assigned: {} as Record<string, Json>, calls: [] as Json[] });
    const fail = (text: string) => Object.assign(new Error(text), { status: 400 });
    const dress = (states: Json[]) => states.map((s: Json) => ({ ...s, ...(state.rules[s.id]?.length ? { rules: state.rules[s.id] } : {}), ...(state.release === s.id ? { release: true } : {}) }));
    const strip = (wf: Json) => ({ ...wf, states: wf.states.map(({ rules, release, ...s }: Json) => s) });
    const movesOf = (moves: Json[] = []) => moves.map((m: Json) => ({ ...m, ...(state.rules[m.to]?.length ? { rules: state.rules[m.to] } : {}) }));
    const roster = (folder: string) => (page().sessions as Json[]).filter((s) => s.cwd === folder && !s.host).map((s) => ({ name: s.name, role: roles[s.name] ?? null }));
    const check = (wf: Json) => {
      const errors: Json[] = [];
      const warnings: Json[] = [];
      const marked = wf.states.filter((s: Json) => s.release);
      if (marked.length > 1) errors.push({ text: `State ${marked[1].id}: only one state can be the release state`, state: marked[1].id });
      for (const s of wf.states) {
        if (s.start && s.rules?.length) errors.push({ text: `State ${s.id}: the start state cannot carry assignment rules`, state: s.id });
        (s.rules ?? []).forEach((r: Json, i: number) => {
          if (s.rules.findIndex((o: Json) => o.field === r.field) !== i) errors.push({ text: `State ${s.id}: the rule for ${r.field} is listed twice`, state: s.id, rule: i });
          for (const role of r.roles) if (!page().roleBook.roles.some((b: Json) => b.name === role) && role !== "root") warnings.push({ text: `State ${s.id}: the rule for ${r.field}: no role ${role} exists`, state: s.id, rule: i });
        });
      }
      return { errors, warnings };
    };
    const overlay = (issue: Json) => ({ ...issue, ...(state.assigned[issue.number] ?? {}), moves: movesOf(issue.moves) });
    W.call = async (body: Json) => {
      const m = body.method;
      if (m === "workflow") {
        const reply = await real(body);
        return { ...reply, workflow: { ...reply.workflow, states: dress(reply.workflow.states) } };
      }
      if (m === "workflow_check") {
        const reply = await real({ ...body, workflow: strip(body.workflow) });
        const mine = check(body.workflow);
        return { ...reply, errors: [...(reply.errors ?? []), ...mine.errors], warnings: [...(reply.warnings ?? []), ...mine.warnings] };
      }
      if (m === "user_save_workflow") {
        const mine = check(body.workflow);
        if (mine.errors.length) throw fail(mine.errors.map((e) => e.text).join("; "));
        const reply = await real({ ...body, workflow: strip(body.workflow) });
        state.rules = Object.fromEntries(body.workflow.states.filter((s: Json) => s.rules?.length).map((s: Json) => [s.id, s.rules]));
        state.release = body.workflow.states.find((s: Json) => s.release)?.id ?? null;
        state.calls.push(body);
        return { ...reply, workflow: { ...reply.workflow, states: dress(reply.workflow.states) } };
      }
      if (m === "issues") {
        const reply = await real(body);
        return { ...reply, states: dress(reply.states ?? []), roster: roster(reply.project), cards: (reply.cards ?? []).map(overlay) };
      }
      if (m === "issue") {
        const reply = await real(body);
        return { ...reply, issue: overlay(reply.issue) };
      }
      if (m === "user_move_issue") {
        state.calls.push(body);
        const current = overlay((await real({ method: "issue", project: body.project, number: body.number })).issue);
        const live = roster(body.project);
        for (const [field, name] of Object.entries(body.assign ?? {})) {
          if (name !== null && !live.some((s) => s.name === name)) throw fail(`${field}: ${name} is not a live session of this project`);
        }
        const next = { ...current, ...(body.assign ?? {}) };
        for (const rule of state.rules[body.to] ?? []) {
          const name = next[rule.field];
          const who = live.find((s) => s.name === name);
          if (!name) throw fail(`State ${body.to}: ${rule.field} is not set`);
          if (!who) throw fail(`State ${body.to}: ${rule.field} ${name} is not a live session`);
          if (rule.roles.length && !rule.roles.includes(who.role)) throw fail(`State ${body.to}: ${rule.field} ${name} holds ${who.role ?? "no role"}, needs one of ${rule.roles.join(", ")}`);
        }
        const { assign, ...rest } = body;
        const reply = await real(rest);
        if (assign) state.assigned[body.number] = { ...(state.assigned[body.number] ?? {}), ...assign };
        return { ...reply, issue: overlay(reply.issue) };
      }
      return real(body);
    };
  }, roles);
}

async function a1Probe(ctx: Ctx, folder: string) {
  if (a1Stubbed) return;
  const reply = await ctx.pageOk({ method: "workflow", project: folder });
  if (!reply.workflow.states.some((s: Json) => "release" in s)) throw new Skip("the bridge has no assignment rules yet (QA_A1_STUB=1 checks the page)");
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
     * and a move without the assignee is refused with the rule's reason. */
    rules: async (ctx) => {
      const p = await ctx.step("a project with a developer, a reviewer and a qa session", async () => {
        const base = await project(ctx);
        const [qa, rv] = [ctx.uid("wfqa"), ctx.uid("wfrv")];
        const key = base.folder.split("/").pop()!;
        for (const [name, role, prompt] of [[qa, "qa", "You test."], [rv, "reviewer", "You review."]]) {
          const added = await ctx.bridge.addClaude(name, key);
          await ctx.pageOk({ method: "save_role", name: role, prompt, previous: null }).catch(() => null);
          await ctx.pageOk({ method: "assign_role", session_id: added.session_id, role });
        }
        return { ...base, qa, rv };
      });
      await ctx.step("open the editor; the start state takes no rules", async () => {
        await a1Probe(ctx, p.folder);
        await openWorkflow(ctx, p.folder);
        await a1Stub(ctx, { [p.qa]: "qa", [p.rv]: "reviewer" });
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
        await ctx.page.textContains('[data-qa="wf-graph"]', "needs qa_owner: qa", 5_000);
        await ctx.page.textContains('[data-qa="wf-list"]', "needs reviewer: reviewer or architect");
        await ctx.page.textContains('[data-qa="wf-state:4"] [data-qa="wf-rule-roles"]', "qa");
      });
      await ctx.step("a field ruled twice: the error at that rule; removed, no problems", async () => {
        await ctx.page.click('[data-qa="wf-state:4"] [data-qa="wf-rule-add"]');
        await ctx.page.select('[data-qa="wf-state:4"] [data-qa="wf-rule:1"] [data-qa="wf-rule-field"]', "qa_owner");
        await ctx.page.textContains('[data-qa="wf-state:4"] [data-qa="wf-rule:1"] [data-qa="wf-rule-problem"]', "listed twice", 10_000);
        await ctx.page.click('[data-qa="wf-state:4"] [data-qa="wf-rule:1"] [data-qa="wf-rule-remove"]');
        // No error left; a role that does not exist (architect here) is a
        // note at its rule, not an error (V-7, as V-6).
        await ctx.eventually("no errors", async () => ctx.page.evaluate(() => !document.querySelector('[data-qa="wf-errors"] .wf-editor__error') && !document.querySelector('[data-qa="wf-state:4"] .wf-rule[data-error]')), 10_000);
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
        ctx.expect(JSON.stringify(qa.rules) === JSON.stringify([{ field: "qa_owner", roles: ["qa"] }]), JSON.stringify(qa));
        ctx.expect(saved.find((s: Json) => s.id === "released")?.release === true && saved.filter((s: Json) => s.release).length === 1, JSON.stringify(saved));
        await ctx.page.textContains('[data-qa="wf-graph"]', "needs qa_owner: qa");
      });
      const n = await ctx.step("an issue in review, its owner and reviewer set as the rules ask", async () => {
        const n = await p.create({ title: "Ready for QA", reviewer: p.rv });
        await p.move(n, "in-progress");
        await p.move(n, "review");
        return n;
      });
      await ctx.step("moving it to QA offers the qa sessions; without one it is refused, saying why", async () => {
        await ctx.nav("issues", "lane:review");
        await ctx.eventually("the card", async () => ctx.page.isVisible(`article[data-qa="issue:${n}"]`), 15_000);
        await ctx.page.click(`article[data-qa="issue:${n}"] .issue__open`);
        await ctx.page.visible('[data-qa="issue-detail"]');
        await ctx.page.click('[data-qa="issue-move:qa"]');
        await ctx.page.visible('[data-qa="issue-move-assign:qa_owner"]');
        const offered = await ctx.page.evaluate(() => [...document.querySelectorAll('[data-qa="issue-move-assign:qa_owner"] option')].map((o) => (o as HTMLOptionElement).value));
        ctx.expect(offered.includes(p.qa) && !offered.includes(p.name), `offered: ${offered.join(", ")}`);
        await ctx.page.textContains('[data-qa="issue-move-assign"]', "holding qa");
        await ctx.page.type('[data-qa="issue-move-note"]', "Reviewed.");
        await ctx.page.type('[data-qa="issue-move-evidence"]', "Read the diff.");
        await ctx.page.click('[data-qa="issue-move-submit"]');
        await ctx.page.textContains('[data-qa="issue-move-problem"]', "qa_owner", 10_000);
      });
      await ctx.step("chosen in the same move: assigned and moved together", async () => {
        await ctx.page.select('[data-qa="issue-move-assign:qa_owner"] select', p.qa);
        await ctx.page.click('[data-qa="issue-move-submit"]');
        await ctx.page.textContains("#issues-note", `#${n} moved to QA`, 10_000);
        const issue = (await ctx.page.evaluate(async (a: Json) => (await (window as any).call({ method: "issue", project: a.f, number: a.n })).issue, { f: p.folder, n }));
        ctx.expect(issue.state === "qa" && issue.qa_owner === p.qa, JSON.stringify({ state: issue.state, qa_owner: issue.qa_owner }));
        if (a1Stubbed) {
          const sent = await ctx.page.evaluate(() => (window as any).__a1.calls.filter((c: Json) => c.method === "user_move_issue").at(-1));
          ctx.expect(sent.assign?.qa_owner === p.qa && sent.to === "qa", JSON.stringify(sent));
        }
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
