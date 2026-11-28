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
