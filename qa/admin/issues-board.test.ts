import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { createContext, runInContext } from "node:vm";

const source = readFileSync(new URL("../../src/admin/admin.js", import.meta.url), "utf8");
const start = source.indexOf("async function refreshIssues(");
const end = source.indexOf("\nfunction blockerText", start);
const refresh = source.slice(start, end);

/* REQ-060: A failed old-project board request cannot show an error in the new project. */
test("suppresses an old project rejection but shows a current error", async () => {
  let reject!: (reason: Error) => void;
  let project = "/a";
  const errors: string[] = [];
  const tab = { hidden: false };
  const ctx = createContext({
    $: () => tab,
    boardBusy: false,
    boardRevision: 0,
    boardFolder: () => project,
    call: () => new Promise((_resolve, fail) => { reject = fail; }),
    showError: (error: Error) => errors.push(error.message),
    closedOpen: false,
  });
  runInContext(refresh, ctx);
  const old = runInContext("refreshIssues()", ctx);
  project = "/b";
  ctx.boardRevision++;
  tab.hidden = true;
  reject(new Error("old project failed"));
  await old;
  expect(errors).toEqual([]);
  tab.hidden = false;
  const current = runInContext("refreshIssues()", ctx);
  reject(new Error("current project failed"));
  await current;
  expect(errors).toEqual(["current project failed"]);
});

/* REQ-060: A project change also suppresses an old error if the revision is unchanged. */
test("checks the request project when suppressing errors", async () => {
  let reject!: (reason: Error) => void;
  let project = "/a";
  const errors: string[] = [];
  const ctx = createContext({
    $: () => ({ hidden: false }), boardBusy: false, boardRevision: 0,
    boardFolder: () => project,
    call: () => new Promise((_resolve, fail) => { reject = fail; }),
    showError: (error: Error) => errors.push(error.message), closedOpen: false,
  });
  runInContext(refresh, ctx);
  const old = runInContext("refreshIssues()", ctx);
  project = "/b";
  reject(new Error("old project failed"));
  await old;
  expect(errors).toEqual([]);
});

/* REQ-060: A move keeps an unchanged assignment, clears with null and sets a stable ID. */
test("encodes only changed move assignments", () => {
  const start = source.indexOf("function moveAssignments()");
  const end = source.indexOf("\nfunction resetMoveForm", start);
  let selections = [{ value: "codex:one", dataset: { current: "codex:one", field: "assigned" } }];
  const ctx = createContext({ $: () => ({ querySelectorAll: () => selections }) });
  runInContext(source.slice(start, end), ctx);
  expect(runInContext("moveAssignments()", ctx)).toEqual({});
  selections = [{ value: "", dataset: { current: "codex:one", field: "assigned" } }];
  expect(runInContext("moveAssignments()", ctx)).toEqual({ assigned: null });
  selections = [{ value: "codex:two", dataset: { current: "codex:one", field: "assigned" } }];
  expect(runInContext("moveAssignments()", ctx)).toEqual({ assigned: "codex:two" });
});
