import { expect, test } from "bun:test";
const W = require("../../src/admin/workflow.js");

/* REQ-059: Saving a visual edit preserves execution policy and resolves new stage keys without mutating the draft. */
test("serializes delivery and WIP policy with the diagram's state identities", () => {
  const draft = {
    states: [{ _key: "~new1", id: "build", label: "Build", start: true, open: true, wip: false }],
    transitions: [{ from: "~new1", to: "done", guard: { roles: ["reviewer"] } }],
    delivery: [{ id: "check", label: "Check", state: "~new1", roles: ["developer"], depends_on: [], required: true, independent_of_owner: false, assignee: "owner" }],
  };
  const before = JSON.stringify(draft);
  const result = W.toConfiguration(draft);
  expect(result.states[0]).toEqual({ id: "build", label: "Build", start: true, open: true, wip: false });
  expect(result.transitions[0].from).toBe("build");
  expect(result.delivery[0]).toEqual({ ...draft.delivery[0], state: "build" });
  result.delivery[0].roles.push("qa");
  expect(JSON.stringify(draft)).toBe(before);
});

/* REQ-059: Existing workflows without delivery configuration retain an empty plan on visual editing. */
test("defaults an omitted delivery plan to empty", () => {
  expect(W.toConfiguration({ states: [], transitions: [] }).delivery).toEqual([]);
});
