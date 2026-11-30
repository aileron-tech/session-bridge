// A project's issue workflow as a graph (REQ-048). Pure: no DOM, no I/O;
// the same workflow gives the same layout. The admin page loads this file
// as a classic script (it sets `globalThis.Workflow`); the qa/ tests load it
// with require() and test the layout directly.
//
// A workflow: { states: [{ id, label, start, open, rules?, release? }], transitions: [{ from:
// "<id>" | "*open", to, guard: { note_label, result, evidence, commit,
// criteria, owner, not_owner, roles } }] }.
(function (root) {
  "use strict";

  const ANY_OPEN = "*open";
  const NODE_H = 44;
  const ROW_GAP = 34;
  const MARGIN = 24;
  const ARC_STEP = 22;
  // Sizes from text, estimated per character so the layout stays pure:
  // a node fits its label (13px), a column gap fits the widest guard label
  // (11px) of the moves leaving that column.
  const NODE_CHAR = 7.2;
  const LABEL_CHAR = 6.2;
  const clamp = (n, low, high) => Math.min(high, Math.max(low, n));
  // The tag under a state (A-1: its rules and the release mark) is set in
  // the label size; a node is as wide as its tag, up to TAG_MAX, and a
  // longer tag is cut there (the node's title has it whole).
  const TAG_MAX = 320;

  // A label on one line, or two split at the space nearest its middle.
  function labelLines(label) {
    if (label.length <= 18 || !label.includes(" ")) return [label];
    const middle = label.length / 2;
    let at = -1;
    for (let i = 0; i < label.length; i++) {
      if (label[i] === " " && (at < 0 || Math.abs(i - middle) < Math.abs(at - middle))) at = i;
    }
    return [label.slice(0, at), label.slice(at + 1)];
  }

  // What a move along a transition needs, in the guard's table order, as the
  // board and the graph say it.
  function guardWords(guard) {
    if (!guard) return [];
    const words = [];
    if (guard.note_label === "reason") words.push("reason");
    if (guard.result === "pass") words.push("PASS");
    if (guard.result === "not_pass") words.push("NOT PASS");
    if (guard.evidence) words.push("evidence");
    if (guard.commit) words.push("commit");
    if (guard.criteria) words.push("criteria");
    if (guard.owner) words.push("owner");
    if (guard.not_owner) words.push("not owner");
    if (guard.roles && guard.roles.length) words.push(`roles: ${guard.roles.join(", ")}`);
    return words;
  }

  // The assignee fields a state's rules name (REQ-048 A-1), with how the
  // page says them.
  const ASSIGNEE_FIELDS = [["owner", "Owner"], ["reviewer", "Reviewer"], ["qa_owner", "QA owner"]];

  // A state's assignment rules as the board says them: "owner, reviewer:
  // reviewer or architect, qa_owner: qa" (a rule with no roles: any live
  // session of the project).
  function ruleWords(rules) {
    return (rules || []).map((r) => (r.roles && r.roles.length ? `${r.field}: ${r.roles.join(" or ")}` : r.field));
  }

  // The example rules (A-1, D-9), for the states of `workflow` that have the
  // example's ids: in-progress needs an owner; review a reviewer acting as
  // reviewer or architect; qa a QA owner acting as qa. Returns the states
  // with those rules set (other rules kept) and the ids it changed.
  const EXAMPLE_RULES = [["in-progress", { field: "owner", roles: [] }], ["review", { field: "reviewer", roles: ["reviewer", "architect"] }], ["qa", { field: "qa_owner", roles: ["qa"] }]];
  function withExampleRules(states) {
    const changed = [];
    const next = states.map((s) => {
      const add = EXAMPLE_RULES.filter(([id]) => id === s.id && !s.start).map(([, rule]) => rule);
      if (!add.length) return s;
      changed.push(s.id);
      const kept = (s.rules || []).filter((r) => !add.some((a) => a.field === r.field));
      return { ...s, rules: [...kept, ...add.map((r) => ({ field: r.field, roles: [...r.roles] }))] };
    });
    return { states: next, changed };
  }

  // The tag under a state: "release; needs owner, qa_owner: qa", or "".
  function tagText(state) {
    return [state.release ? "release" : "", state.rules && state.rules.length ? `needs ${ruleWords(state.rules).join(", ")}` : ""].filter(Boolean).join("; ");
  }
  const tagWidth = (text) => (text ? Math.ceil(text.length * LABEL_CHAR) + 12 : 0);

  // Every (from, to) move with its guard, as src/workflow.rs expands them:
  // `*open -> X` leaves every open state but X; when an explicit transition
  // and `*open` give the same pair, the explicit one's guard wins, at the
  // position where the pair first appeared.
  function expand(workflow) {
    const pairs = new Map();
    for (const t of workflow.transitions) {
      const sources = t.from === ANY_OPEN
        ? workflow.states.filter((s) => s.open && s.id !== t.to).map((s) => s.id)
        : [t.from];
      for (const from of sources) {
        const key = `${from}\u0000${t.to}`;
        const any = t.from === ANY_OPEN;
        const seen = pairs.get(key);
        if (!seen) pairs.set(key, { from, to: t.to, guard: t.guard, any });
        else if (seen.any && !any) Object.assign(seen, { guard: t.guard, any: false });
      }
    }
    return [...pairs.values()];
  }

  // Final: a state with no move out of it (so an open state is never final
  // while some `*open` transition leads elsewhere).
  function finals(workflow) {
    const leaving = new Set(expand(workflow).map((m) => m.from));
    return new Set(workflow.states.filter((s) => !leaving.has(s.id)).map((s) => s.id));
  }

  const round = (n) => Math.round(n * 10) / 10;

  // The drawing: nodes in layers left to right by the longest path from the
  // start over the graph without its back edges (found by a depth-first walk
  // in state and transition order), ordered within a layer by the mean
  // position of their neighbours to reduce crossings. `*open` is one node,
  // "any open state", with an arrow to each of its targets.
  function layout(workflow) {
    const states = workflow.states;
    const final = finals(workflow);
    const anyOpen = workflow.transitions.some((t) => t.from === ANY_OPEN);
    const ids = states.map((s) => s.id).concat(anyOpen ? [ANY_OPEN] : []);
    const index = new Map(ids.map((id, i) => [id, i]));
    // `i`: the transition's index in the workflow, so a drawn edge can be
    // matched to an error that names it.
    const edges = workflow.transitions
      .map((t, i) => ({ i, from: t.from, to: t.to, guard: t.guard, any: t.from === ANY_OPEN, back: false }))
      .filter((e) => index.has(e.from) && index.has(e.to) && e.from !== e.to);
    const out = new Map(ids.map((id) => [id, edges.filter((e) => e.from === id)]));

    // Back edges: to a node on the walk's stack.
    const state = new Map();
    const walk = (id) => {
      state.set(id, "open");
      for (const e of out.get(id)) {
        if (state.get(e.to) === "open") e.back = true;
        else if (!state.has(e.to)) walk(e.to);
      }
      state.set(id, "done");
    };
    const start = states.find((s) => s.start);
    if (start) walk(start.id);
    for (const id of ids) if (!state.has(id)) walk(id);

    // Layers: the longest path over forward edges (Kahn, in node order).
    const forward = edges.filter((e) => !e.back);
    const indegree = new Map(ids.map((id) => [id, 0]));
    for (const e of forward) indegree.set(e.to, indegree.get(e.to) + 1);
    const layer = new Map(ids.map((id) => [id, 0]));
    const ready = ids.filter((id) => indegree.get(id) === 0);
    while (ready.length) {
      ready.sort((a, b) => index.get(a) - index.get(b));
      const id = ready.shift();
      for (const e of forward) {
        if (e.from !== id) continue;
        layer.set(e.to, Math.max(layer.get(e.to), layer.get(id) + 1));
        indegree.set(e.to, indegree.get(e.to) - 1);
        if (indegree.get(e.to) === 0) ready.push(e.to);
      }
    }
    // "Any open state" sits one layer before the nearest of its targets.
    if (anyOpen) {
      const targets = edges.filter((e) => e.any).map((e) => layer.get(e.to));
      layer.set(ANY_OPEN, Math.max(0, Math.min(...targets) - 1));
    }

    // Order within layers: barycenter sweeps, ties by node order.
    const layers = [];
    for (const id of ids) {
      const l = layer.get(id);
      (layers[l] ??= []).push(id);
    }
    for (let l = 0; l < layers.length; l++) layers[l] ??= [];
    const position = new Map();
    const place = () => layers.forEach((nodes) => nodes.forEach((id, i) => position.set(id, i)));
    place();
    const neighbours = (id, below) => edges
      .filter((e) => (below ? e.to === id && layer.get(e.from) < layer.get(id) : e.from === id && layer.get(e.to) > layer.get(id)))
      .map((e) => position.get(below ? e.from : e.to));
    for (let sweep = 0; sweep < 4; sweep++) {
      const down = sweep % 2 === 0;
      const order = down ? layers.keys() : [...layers.keys()].reverse();
      for (const l of order) {
        const bary = new Map(layers[l].map((id) => {
          const near = neighbours(id, down);
          return [id, near.length ? near.reduce((a, b) => a + b, 0) / near.length : position.get(id)];
        }));
        layers[l].sort((a, b) => bary.get(a) - bary.get(b) || position.get(a) - position.get(b) || index.get(a) - index.get(b));
        layers[l].forEach((id, i) => position.set(id, i));
      }
    }

    // Sizes: each node fits its label; each column is as wide as its widest
    // node; each gap fits the widest guard label of the moves leaving it.
    const byId = new Map(states.map((s) => [s.id, s]));
    const labelOf = (id) => (id === ANY_OPEN ? "any open state" : String(byId.get(id).label ?? ""));
    const lines = new Map(ids.map((id) => [id, labelLines(labelOf(id))]));
    const tags = new Map(ids.map((id) => [id, id === ANY_OPEN ? "" : tagText(byId.get(id))]));
    const width = new Map(ids.map((id) => [id, round(Math.max(clamp(Math.max(...lines.get(id).map((l) => l.length)) * NODE_CHAR + 24, 110, 220), Math.min(tagWidth(tags.get(id)), TAG_MAX)))]));
    // A tag wider than its node is cut to fit.
    const fitted = (id) => {
      const text = tags.get(id);
      if (tagWidth(text) <= width.get(id)) return text;
      return `${text.slice(0, Math.max(0, Math.floor((width.get(id) - 12) / LABEL_CHAR) - 3))}...`;
    };
    const columnWidth = layers.map((nodes) => Math.max(110, ...nodes.map((id) => width.get(id))));
    const gap = layers.map((_, l) => {
      const widest = Math.max(0, ...edges.filter((e) => !e.back && layer.get(e.from) === l).map((e) => guardWords(e.guard).join(", ").length));
      return round(clamp(widest * LABEL_CHAR + 28, 70, 240));
    });
    const columnX = [];
    layers.forEach((_, l) => columnX.push(l === 0 ? MARGIN : columnX[l - 1] + columnWidth[l - 1] + gap[l - 1]));

    // Coordinates: back edges arc over the top, one lane each.
    const backs = edges.filter((e) => e.back);
    const top = MARGIN + (backs.length ? 20 + backs.length * ARC_STEP : 0);
    const tallest = Math.max(1, ...layers.map((nodes) => nodes.length));
    const columnHeight = (n) => n * NODE_H + Math.max(0, n - 1) * ROW_GAP;
    const box = new Map();
    layers.forEach((nodes, l) => {
      const offset = (columnHeight(tallest) - columnHeight(nodes.length)) / 2;
      nodes.forEach((id, i) => box.set(id, { x: columnX[l], y: top + offset + i * (NODE_H + ROW_GAP), w: width.get(id) }));
    });
    const nodes = ids.filter((id) => box.has(id)).map((id) => {
      const s = byId.get(id);
      const { x, y, w } = box.get(id);
      return id === ANY_OPEN
        ? { id, label: "any open state", lines: lines.get(id), x, y, w, h: NODE_H, start: false, final: false, open: true, pseudo: true }
        : { id, label: s.label, lines: lines.get(id), x, y, w, h: NODE_H, start: !!s.start, final: final.has(id), open: !!s.open, pseudo: false, rules: ruleWords(s.rules), release: !!s.release, tag: fitted(id) };
    });

    // Ports: a node's outgoing and incoming forward edges spread over its
    // right and left sides, in the order of the other end's height.
    const port = new Map();
    const spread = (list, key, side) => {
      list.sort((a, b) => box.get(a[key]).y - box.get(b[key]).y || a.i - b.i);
      list.forEach((e, k) => port.set(`${side}${e.i}`, (k + 1) / (list.length + 1)));
    };
    for (const id of ids) {
      spread(forward.filter((e) => e.from === id), "to", "out");
      spread(forward.filter((e) => e.to === id), "from", "in");
    }
    let arc = 0;
    const drawn = edges.map((e) => {
      const a = box.get(e.from);
      const b = box.get(e.to);
      const words = guardWords(e.guard);
      let d;
      let lx;
      let ly;
      if (e.back) {
        // Over the top: from the source's top to the target's top.
        const lane = top - 20 - arc * ARC_STEP;
        arc += 1;
        const sx = a.x + a.w * 0.6;
        const tx = b.x + b.w * 0.4;
        d = `M${round(sx)},${round(a.y)} C${round(sx)},${round(lane)} ${round(tx)},${round(lane)} ${round(tx)},${round(b.y)}`;
        lx = (sx + tx) / 2;
        ly = lane + 0.75 * (Math.min(a.y, b.y) - lane) - 4;
      } else {
        const sx = a.x + a.w;
        const sy = a.y + NODE_H * port.get(`out${e.i}`);
        const tx = b.x;
        const ty = b.y + NODE_H * port.get(`in${e.i}`);
        const bend = Math.max(30, (tx - sx) / 2);
        d = `M${round(sx)},${round(sy)} C${round(sx + bend)},${round(sy)} ${round(tx - bend)},${round(ty)} ${round(tx)},${round(ty)}`;
        lx = (sx + tx) / 2;
        ly = (sy + ty) / 2 - 6;
      }
      return { index: e.i, from: e.from, to: e.to, any: e.any, back: e.back, d, label: words.join(", "), lx: round(lx), ly: round(ly) };
    });

    const last = layers.length - 1;
    const total = last < 0 ? MARGIN * 2 + 110 : columnX[last] + columnWidth[last] + MARGIN;
    const height = top + columnHeight(tallest) + MARGIN;
    return { width: round(total), height: round(height), nodes, edges: drawn };
  }

  // REQ-059: diagram and delivery fields share one serializable configuration.
  function toConfiguration(draft) {
    const ids = new Map(draft.states.filter((s) => s._key).map((s) => [s._key, s.id]));
    const id = (value) => ids.get(value) ?? value;
    return {
      states: draft.states.map(({ _key, ...state }) => structuredClone(state)),
      transitions: draft.transitions.map((t) => ({ ...structuredClone(t), from: id(t.from), to: id(t.to) })),
      delivery: (draft.delivery ?? []).map((step) => ({ ...structuredClone(step), state: id(step.state) })),
    };
  }

  const api = { toConfiguration, ANY_OPEN, ASSIGNEE_FIELDS, LABEL_CHAR, guardWords, ruleWords, withExampleRules, finals, expand, labelLines, layout };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else root.Workflow = api;
})(globalThis);
