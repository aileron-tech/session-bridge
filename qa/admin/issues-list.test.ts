import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { createContext, runInContext } from "node:vm";

const source = readFileSync(new URL("../../src/admin/issues-list.js", import.meta.url), "utf8");

function setup(call: (request: unknown) => Promise<unknown>) {
  const context = createContext({
    call,
    document: { addEventListener() {} },
    $: () => ({ hidden: false }),
    board: { project: "/project" },
    boardFolder: () => "/project",
    boardOwner: "codex:one",
    boardRelease: "0.8.0",
    NO_OWNER: ":none",
  });
  runInContext(source, context);
  runInContext('issuesView = "list"; renderList = () => {};', context);
  return context;
}

describe("issue list requests", () => {
  /* REQ-060: The list sends current assignment and release, never legacy role filters. */
  test("sends assigned and release filters", async () => {
    let request: unknown;
    const ctx = setup(async (value) => {
      request = value;
      return { rows: [], total: 0, page: 0, pages: 1 };
    });
    await runInContext("refreshList()", ctx);
    expect(request).toEqual({ method: "issue_rows", project: "/project", state: [], page: 0, assigned: "codex:one", release: "0.8.0" });
  });

  /* REQ-060: An invalid list reply surfaces an error and keeps the last valid rows. */
  test("rejects invalid replies", async () => {
    const ctx = setup(async () => ({ rows: "bad", total: 0, page: 0, pages: 1 }));
    await runInContext("refreshList()", ctx);
    expect(runInContext("listProblem", ctx)).toBe("Invalid issue list response");
    expect(runInContext("listReply", ctx)).toBeNull();
  });

  /* REQ-060: A later project or filter request cannot be overwritten by an older reply. */
  test("discards an older reply", async () => {
    let resolveFirst!: (value: unknown) => void;
    let calls = 0;
    const ctx = setup(() => ++calls === 1
      ? new Promise((resolve) => { resolveFirst = resolve; })
      : Promise.resolve({ rows: [{ number: 2 }], total: 1, page: 0, pages: 1 }));
    const first = runInContext("refreshList()", ctx);
    await runInContext("refreshList()", ctx);
    resolveFirst({ rows: [{ number: 1 }], total: 1, page: 0, pages: 1 });
    await first;
    expect(runInContext("listReply.rows[0].number", ctx)).toBe(2);
  });

  /* REQ-060: A reply for the previous project never populates the selected project's list. */
  test("discards a reply after a project switch", async () => {
    let resolve!: (value: unknown) => void;
    const ctx = setup(() => new Promise((done) => { resolve = done; }));
    const pending = runInContext("refreshList()", ctx);
    ctx.boardFolder = () => "/other";
    resolve({ rows: [{ number: 1 }], total: 1, page: 0, pages: 1 });
    await pending;
    expect(runInContext("listReply", ctx)).toBeNull();
  });
});
