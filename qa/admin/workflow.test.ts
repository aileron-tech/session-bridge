// The workflow graph's pure layout (src/admin/workflow.js, REQ-048 AC-11):
// deterministic, safe on cycles and unreachable states, back edges over the
// top, `*open` as one node.   bun test qa/admin
import { describe, expect, test } from "bun:test";

const W = require("../../src/admin/workflow.js");

const guard = (g: Record<string, unknown> = {}) => ({ note_label: "note", result: null, evidence: false, commit: false, criteria: false, owner: false, not_owner: false, roles: [], ...g });
const state = (id: string, extra: Record<string, unknown> = {}) => ({ id, label: id, start: false, open: true, ...extra });
const move = (from: string, to: string, g: Record<string, unknown> = {}) => ({ from, to, guard: guard(g) });

/* REQ-048: REQ-043's table, the default workflow (docs/workflow-requirements.md). */
function defaultWorkflow() {
  return {
    states: [
      state("defined", { label: "Defined", start: true }),
      state("in-progress", { label: "In progress" }),
      state("review", { label: "Review" }),
      state("fix", { label: "Fix" }),
      state("qa", { label: "QA" }),
      state("released", { label: "Released", open: false }),
      state("closed", { label: "Closed", open: false }),
    ],
    transitions: [
      move("defined", "in-progress", { criteria: true, owner: true }),
      move("in-progress", "review"),
      move("review", "qa", { result: "pass", evidence: true, not_owner: true }),
      move("review", "fix", { result: "not_pass" }),
      move("fix", "review"),
      move("qa", "released", { result: "pass", evidence: true, commit: true }),
      move("qa", "fix", { result: "not_pass" }),
      move("released", "fix", { result: "not_pass" }),
      move("*open", "closed", { note_label: "reason" }),
      move("released", "closed", { note_label: "reason" }),
    ],
  };
}

const finite = (n: number) => Number.isFinite(n);
const numbersIn = (path: string) => path.match(/-?\d+(\.\d+)?/g)!.map(Number);

describe("guard words", () => {
  /* REQ-048: AC-11: a guard reads as the spec's labels, in table order. */
  test("name each item in the guard's order", () => {
    expect(W.guardWords(guard({ result: "pass", evidence: true, not_owner: true }))).toEqual(["PASS", "evidence", "not owner"]);
    expect(W.guardWords(guard({ roles: ["reviewer", "qa"] }))).toEqual(["roles: reviewer, qa"]);
    expect(W.guardWords(guard({ note_label: "reason" }))).toEqual(["reason"]);
    expect(W.guardWords(guard())).toEqual([]);
  });
});

describe("expand", () => {
  /* REQ-048: AC-1: `*open` leaves every open state but its target;
  released (not open) keeps its explicit move to closed; only closed is final. */
  test("expands any open to the open states", () => {
    const moves = W.expand(defaultWorkflow());
    const toClosed = moves.filter((m: any) => m.to === "closed").map((m: any) => `${m.from}${m.any ? "*" : ""}`);
    expect(toClosed.sort()).toEqual(["defined*", "fix*", "in-progress*", "qa*", "released", "review*"]);
    expect([...W.finals(defaultWorkflow())]).toEqual(["closed"]);
  });
  test("an explicit transition wins its pair over any open", () => {
    const wf = defaultWorkflow();
    wf.transitions.push(move("review", "closed", { note_label: "note", owner: true }));
    const pair = W.expand(wf).filter((m: any) => m.from === "review" && m.to === "closed");
    expect(pair).toHaveLength(1);
    expect(pair[0].any).toBe(false);
    expect(pair[0].guard.owner).toBe(true);
  });
  test("an open state is not final while any open leads elsewhere", () => {
    const wf = { states: [state("a", { start: true }), state("b"), state("done", { open: false })], transitions: [move("a", "b"), move("*open", "done")] };
    expect([...W.finals(wf)]).toEqual(["done"]);
    expect(W.expand(wf).map((m: any) => `${m.from}->${m.to}`)).toEqual(["a->b", "a->done", "b->done"]);
  });
});

describe("layout", () => {
  /* REQ-048: AC-11: the same workflow draws the same graph, also from a
  copy; every state and transition is drawn. */
  test("is deterministic", () => {
    const a = W.layout(defaultWorkflow());
    const b = W.layout(JSON.parse(JSON.stringify(defaultWorkflow())));
    expect(b).toEqual(a);
    expect(JSON.stringify(W.layout(defaultWorkflow()))).toBe(JSON.stringify(a));
    expect(a.nodes.map((n: any) => n.id).sort()).toEqual(["*open", "closed", "defined", "fix", "in-progress", "qa", "released", "review"]);
    expect(a.edges).toHaveLength(defaultWorkflow().transitions.length);
  });

  test("marks start, final, not-open and any open", () => {
    const { nodes } = W.layout(defaultWorkflow());
    const node = (id: string) => nodes.find((n: any) => n.id === id);
    expect(node("defined").start).toBe(true);
    expect(node("closed").final).toBe(true);
    expect(node("released").open).toBe(false);
    expect(node("*open")).toMatchObject({ pseudo: true, label: "any open state" });
  });

  /* REQ-048: back edges are found by the walk from the start and drawn
  curved over the top; forward edges run left to right. */
  test("draws the fix loop as a back edge and the rest forward", () => {
    const { nodes, edges } = W.layout(defaultWorkflow());
    const x = (id: string) => nodes.find((n: any) => n.id === id).x;
    const backs = edges.filter((e: any) => e.back).map((e: any) => `${e.from}->${e.to}`);
    expect(backs).toEqual(["fix->review"]);
    for (const e of edges.filter((e: any) => !e.back)) expect(x(e.to)).toBeGreaterThan(x(e.from));
    // Layers follow the longest path: defined, in-progress, review, qa, released.
    expect(["defined", "in-progress", "review", "qa", "released"].map(x)).toEqual([...new Set(["defined", "in-progress", "review", "qa", "released"].map(x))].sort((p, q) => p - q));
    const loop = edges.find((e: any) => e.back);
    const top = Math.min(...nodes.map((n: any) => n.y));
    expect(Math.min(...numbersIn(loop.d).filter((_: number, i: number) => i % 2 === 1))).toBeLessThan(top);
  });

  test("labels an edge with its guard words", () => {
    const { edges } = W.layout(defaultWorkflow());
    const label = (from: string, to: string) => edges.find((e: any) => e.from === from && e.to === to).label;
    expect(label("review", "qa")).toBe("PASS, evidence, not owner");
    expect(label("*open", "closed")).toBe("reason");
    expect(label("in-progress", "review")).toBe("");
  });

  /* REQ-048: a workflow being edited may be invalid: a pure cycle, an
  unreachable state, no start: the layout still ends and draws them all. */
  test("survives cycles, unreachable states and no start", () => {
    const cycle = { states: [state("a", { start: true }), state("b"), state("c")], transitions: [move("a", "b"), move("b", "c"), move("c", "a")] };
    const drawn = W.layout(cycle);
    expect(drawn.edges.filter((e: any) => e.back)).toHaveLength(1);
    const lonely = { states: [state("a", { start: true }), state("b"), state("island")], transitions: [move("a", "b")] };
    expect(W.layout(lonely).nodes).toHaveLength(3);
    const noStart = { states: [state("x"), state("y")], transitions: [move("x", "y"), move("y", "x")] };
    expect(W.layout(noStart).edges).toHaveLength(2);
    expect(W.layout({ states: [], transitions: [] })).toMatchObject({ nodes: [], edges: [] });
  });

  test("ignores self loops and unknown endpoints, never yields NaN", () => {
    const wf = { states: [state("a", { start: true }), state("b")], transitions: [move("a", "a"), move("a", "ghost"), move("a", "b")] };
    const drawn = W.layout(wf);
    expect(drawn.edges.map((e: any) => `${e.from}->${e.to}`)).toEqual(["a->b"]);
    expect(drawn.edges[0].index).toBe(2);
    for (const n of drawn.nodes) expect([n.x, n.y, n.w, n.h].every(finite)).toBe(true);
    for (const e of drawn.edges) expect(numbersIn(e.d).every(finite) && finite(e.lx) && finite(e.ly)).toBe(true);
    expect(finite(drawn.width) && finite(drawn.height)).toBe(true);
  });

  /* REQ-048: AC-11: labels stay data; markup in a label is not parsed here. */
  test("keeps a label with markup as plain data", () => {
    const wf = defaultWorkflow();
    wf.states[0].label = '<img src=x onerror="alert(1)">';
    expect(W.layout(wf).nodes.find((n: any) => n.id === "defined").label).toBe('<img src=x onerror="alert(1)">');
  });

  test("orders a layer to avoid crossings in a diamond", () => {
    // a -> {b, c}; b -> e, c -> d: d and e should not cross b and c's lines.
    const wf = {
      states: [state("a", { start: true }), state("b"), state("c"), state("d", { open: false }), state("e", { open: false })],
      transitions: [move("a", "b"), move("a", "c"), move("c", "d"), move("b", "e")],
    };
    const { nodes } = W.layout(wf);
    const y = (id: string) => nodes.find((n: any) => n.id === id).y;
    expect(Math.sign(y("b") - y("c"))).toBe(Math.sign(y("e") - y("d")));
  });
});

describe("sizes from text", () => {
  /* REQ-048: AC-11: a node fits its label (two lines when long) and a column
  gap fits the guard label of the moves leaving it, so labels do not cover
  nodes. */
  test("a long label gets two lines and a wider node", () => {
    expect(W.labelLines("In progress")).toEqual(["In progress"]);
    expect(W.labelLines("Waiting for the customer reply")).toEqual(["Waiting for the", "customer reply"]);
    const wf = defaultWorkflow();
    wf.states[1].label = "Waiting for the customer reply";
    const { nodes } = W.layout(wf);
    const node = (id: string) => nodes.find((n: any) => n.id === id);
    expect(node("in-progress").lines).toHaveLength(2);
    expect(node("in-progress").w).toBeGreaterThan(node("qa").w);
  });
  test("a gap is wide enough for its widest guard label", () => {
    const { nodes, edges } = W.layout(defaultWorkflow());
    const node = (id: string) => nodes.find((n: any) => n.id === id);
    for (const e of edges.filter((e: any) => !e.back && e.label)) {
      const from = node(e.from);
      const gapAfter = Math.min(...nodes.filter((n: any) => n.x > from.x).map((n: any) => n.x)) - (from.x + from.w);
      expect(gapAfter).toBeGreaterThanOrEqual(e.label.length * 6.2);
    }
  });
});

/* REQ-048: A-1 AC-21: the rules of a state as the board and the graph say
them, and the example preset (D-9) the editor offers. */
describe("assignment rules", () => {
  /* REQ-060: Workflow choices and example rules use the single current assignee. */
  test("offers only the current assigned field", () => {
    expect(W.ASSIGNEE_FIELDS).toEqual([["assigned", "Assigned"]]);
    const { states: next } = W.withExampleRules([state("in-progress"), state("review"), state("qa")]);
    expect(next.flatMap((s: { rules: { field: string }[] }) => s.rules.map((r) => r.field))).toEqual(["assigned", "assigned", "assigned"]);
  });
  test("say each field with its roles, or alone for any session", () => {
    expect(W.ruleWords([{ field: "owner", roles: [] }, { field: "reviewer", roles: ["reviewer", "architect"] }, { field: "qa_owner", roles: ["qa"] }]))
      .toEqual(["owner", "reviewer: reviewer or architect", "qa_owner: qa"]);
    expect(W.ruleWords(undefined)).toEqual([]);
  });

  /* REQ-060: The example replaces the current assignee rule and skips the start and missing states. */
  test("the example sets its three rules and skips the start and missing states", () => {
    const states = [state("defined", { start: true }), state("in-progress", { rules: [{ field: "assigned", roles: ["lead"] }] }), state("review"), state("done")];
    const { states: next, changed } = W.withExampleRules(states);
    expect(changed).toEqual(["in-progress", "review"]);
    expect(next[0]).toBe(states[0]);
    expect(next[1].rules).toEqual([{ field: "assigned", roles: ["developer"] }]);
    expect(next[2].rules).toEqual([{ field: "assigned", roles: ["reviewer", "architect"] }]);
    expect(next[3]).toBe(states[3]);
    // The input is never changed.
    expect(states[2].rules).toBeUndefined();
  });

  /* REQ-060: The example replaces the existing current assignee rule. */
  test("the example replaces a rule for the same field", () => {
    const { states: next } = W.withExampleRules([state("qa", { rules: [{ field: "assigned", roles: [] }] })]);
    expect(next[0].rules).toEqual([{ field: "assigned", roles: ["qa"] }]);
  });

  test("the layout carries each node's rules and release mark", () => {
    const drawn = W.layout({ states: [state("a", { start: true }), state("b", { rules: [{ field: "qa_owner", roles: ["qa"] }], release: true })], transitions: [move("a", "b")] });
    const b = drawn.nodes.find((n: { id: string }) => n.id === "b");
    expect(b.rules).toEqual(["qa_owner: qa"]);
    expect(b.release).toBe(true);
    expect(drawn.nodes.find((n: { id: string }) => n.id === "a").release).toBe(false);
  });
});

/* REQ-048: A-1 AC-21 (architect-1's review): a state's tag fits its node,
so neighbouring columns' tags never meet; a tag past the cap is cut. */
describe("rule tags", () => {
  const rules = (roles: string[]) => [{ field: "reviewer", roles }];
  test("a node is as wide as its tag", () => {
    const drawn = W.layout({ states: [state("a", { start: true }), state("review", { rules: rules(["reviewer", "architect"]) }), state("qa", { rules: [{ field: "qa_owner", roles: ["qa"] }], release: true })], transitions: [move("a", "review"), move("review", "qa")] });
    for (const n of drawn.nodes) expect(n.tag.length * W.LABEL_CHAR + 12).toBeLessThanOrEqual(n.w);
    expect(drawn.nodes.find((n: { id: string }) => n.id === "review").tag).toBe("needs reviewer: reviewer or architect");
    expect(drawn.nodes.find((n: { id: string }) => n.id === "qa").tag).toBe("release; needs qa_owner: qa");
    expect(drawn.nodes.find((n: { id: string }) => n.id === "a").tag).toBe("");
  });
  test("a tag that just fits a node is not cut (no float rounding cut)", () => {
    const drawn = W.layout({ states: [state("a", { start: true }), state("qa", { label: "QA", rules: [{ field: "qa_owner", roles: ["qa"] }] })], transitions: [move("a", "qa")] });
    expect(drawn.nodes.find((n: { id: string }) => n.id === "qa").tag).toBe("needs qa_owner: qa");
  });
  test("a very long tag is cut to the cap", () => {
    const drawn = W.layout({ states: [state("a", { start: true }), state("b", { rules: rules(["a-very-long-role-name", "another-very-long-role", "and-a-third-one"]) })], transitions: [move("a", "b")] });
    const b = drawn.nodes.find((n: { id: string }) => n.id === "b");
    expect(b.w).toBeLessThanOrEqual(320);
    expect(b.tag.endsWith("...")).toBe(true);
    expect(b.tag.length * W.LABEL_CHAR + 12).toBeLessThanOrEqual(b.w);
  });
});
