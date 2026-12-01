// The shared view module's pure parts (src/admin/views.js, REQ-054): the
// hash codec, sorting, labels, relative times and who made a change.
//   bun test qa/admin
import { describe, expect, test } from "bun:test";

const V = require("../../src/admin/views.js");

/** A small deterministic generator, so a failure repeats. */
function rng(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}
function pick<T>(r: () => number, xs: T[]): T {
  return xs[Math.floor(r() * xs.length)];
}
function some<T>(r: () => number, xs: T[]): T[] {
  return xs.filter(() => r() < 0.4);
}

/** A random valid state for `tab`: only the filters that apply to it. */
function state(r: () => number, tab: string) {
  const s = V.emptyState(tab);
  const maybe = <T>(v: T) => (r() < 0.5 ? v : null);
  s.project = maybe(pick(r, ["/w/shop", "/Users/a b/c,d/proj", "/w/café & co", "C:\\Users\\dev\\shop", "D:/work/shop", "\\\\nas\\work\\shop"]));
  s.view = maybe(pick(r, ["board", "list"]));
  s.q = maybe(pick(r, ["cart total", "a,b & c=d", "#6 REQ-051", "  spaced  "]));
  if (tab === "issues") s.filters.assigned = maybe(pick(r, ["codex:abc", "-", "ui-ux.2"]));
  if (tab === "requirements") s.filters.owner = maybe(pick(r, ["developer-1", "-", "ui-ux.2"]));
  s.filters.requirement = maybe(pick(r, ["REQ-051", "REQ-1000"]));
  s.filters.issue = r() < 0.2 ? ["-"] : some(r, ["6", "12", "100"]);
  s.filters.release = maybe(pick(r, ["0.7.0", "-", "1.0.0-rc.1"]));
  s.sort = r() < 0.5 ? { col: pick(r, ["number", "state", "next_step"]), dir: pick(r, ["asc", "desc"]) } : null;
  s.sel = maybe(pick(r, ["#6", "REQ-051"]));
  if (tab === "issues") s.filters.state = some(r, ["defined", "in-progress", "qa"]);
  if (tab === "requirements") {
    s.mode = maybe("tree");
    s.filters.lane = some(r, ["specified", "in-progress", "released"]);
    s.filters.status = some(r, ["draft", "approved", "deprecated"]);
    s.filters.level = maybe(pick(r, ["high", "low"]));
    s.filters.gap = maybe(pick(r, ["G-1", "G-9"]));
  }
  return s;
}

describe("the hash codec (C-3, AC-3, AC-8)", () => {
  /* REQ-060: Issue assignee and release filters stay separate from requirement owners. */
  test("keeps issue assignment and release separate from requirement owner", () => {
    const issues = V.parseHash("#issues?assigned=codex%3Aabc&release=0.8.0");
    expect(issues.filters.assigned).toBe("codex:abc");
    expect(issues.filters.release).toBe("0.8.0");
    expect(V.parseHash(V.formatHash(issues))).toEqual(issues);
    expect(V.parseHash("#issues?owner=developer").filters.owner).toBeNull();
    const requirements = V.parseHash("#requirements?owner=developer&assigned=codex%3Aabc");
    expect(requirements.filters.owner).toBe("developer");
    expect(requirements.filters.assigned).toBeNull();
    expect(V.parseHash(V.formatHash(requirements))).toEqual(requirements);
  });
  /* REQ-054: AC-3: for random valid states of both tabs, decode(encode(s)) = s. */
  test("round trips", () => {
    const r = rng(54);
    for (let i = 0; i < 2000; i++) {
      const s = state(r, pick(r, ["issues", "requirements"]));
      expect(V.parseHash(V.formatHash(s))).toEqual(s);
    }
  });

  /* REQ-054: C-3: the shape: `#<tab>?<key>=<value>&...` in key order, lists comma-joined, empty keys left out. */
  test("shape and key order", () => {
    const s = V.emptyState("issues");
    s.sel = "#6";
    s.view = "list";
    s.filters.state = ["defined", "qa"];
    s.q = "cart total";
    expect(V.formatHash(s)).toBe("#issues?view=list&q=cart%20total&state=defined,qa&sel=%236");
    expect(V.formatHash(V.emptyState("requirements"))).toBe("#requirements");
  });

  /* REQ-054: AC-8, C-2: an unknown key, a bad value, markup, token and a filter of the other tab are dropped, never an error. */
  test("drops what it does not know", () => {
    const s = V.parseHash("#issues?token=SECRET&view=grid&q=ok&state=defined,%3Cimg%3E&lane=specified&sel=%3Cb%3Ex&status=draft&owner=a%20b&evil=1&sort=number:sideways");
    expect(s.tab).toBe("issues");
    expect(s.view).toBeNull();
    expect(s.q).toBe("ok");
    expect(s.filters.state).toEqual(["defined"]);
    expect(s.filters.lane).toEqual([]);
    expect(s.filters.status).toEqual([]);
    expect(s.sel).toBeNull();
    expect(s.filters.owner).toBeNull();
    expect(s.sort).toBeNull();
    expect(V.formatHash(s)).not.toContain("token");
    expect(V.parseHash("#<script>?q=1").tab).toBeNull();
    expect(V.parseHash("#issues?q=%E0%A4%A").q).toBeNull(); // a broken escape
    expect(V.parseHash("#token=ABC").tab).toBeNull();
    expect(V.parseHash("#issues?project=relative%2Fpath").project).toBeNull();
    expect(V.parseHash(`#issues?project=${encodeURIComponent("C:\\Users\\dev\\shop")}`).project).toBe("C:\\Users\\dev\\shop");
  });

  /* REQ-054: C-2: "-" (none) stands alone in the issue filter, and a list holds each value once, in both directions. */
  test("none stands alone", () => {
    expect(V.parseHash("#requirements?issue=6,-,12").filters.issue).toEqual(["-"]);
    const s = V.emptyState("requirements");
    s.filters.issue = ["-", "6"];
    expect(V.formatHash(s)).toBe("#requirements?issue=-");
    s.filters.issue = ["6", "6", "12"];
    expect(V.formatHash(s)).toBe("#requirements?issue=6,12");
    expect(V.parseHash(V.formatHash(s)).filters.issue).toEqual(["6", "12"]);
  });

  /* REQ-054: C-3: a project is an absolute folder on macOS, Linux and Windows (drive or UNC); a relative one is dropped. */
  test("project paths", () => {
    for (const path of ["/w/shop", "C:\\Users\\dev\\shop", "D:/work/shop", "\\\\nas\\work\\shop"]) {
      expect(V.parseHash(`#issues?project=${encodeURIComponent(path)}`).project).toBe(path);
    }
    for (const path of ["relative/path", "\\single", "\\\\\\x", "/a\u0001b"]) {
      expect(V.parseHash(`#issues?project=${encodeURIComponent(path)}`).project).toBeNull();
    }
  });
});

describe("sortRows (C-4)", () => {
  const rows = [
    { n: 3, owner: "b" },
    { n: 1, owner: null },
    { n: 2, owner: "a" },
    { n: 4, owner: "" },
  ];
  const columns = [{ key: "n" }, { key: "owner" }, { key: "state", value: (r: any) => r.n, compare: (a: number, b: number) => b - a }];
  /* REQ-054: C-4: empty values last in both directions; ties keep their order. */
  test("empty last both ways", () => {
    expect(V.sortRows(rows, columns, { col: "owner", dir: "asc" }).map((r: any) => r.n)).toEqual([2, 3, 1, 4]);
    expect(V.sortRows(rows, columns, { col: "owner", dir: "desc" }).map((r: any) => r.n)).toEqual([3, 2, 1, 4]);
  });
  /* REQ-054: C-4: a column's own compare, and no sort keeps the caller's order. */
  test("own compare and default order", () => {
    expect(V.sortRows(rows, columns, { col: "state", dir: "asc" }).map((r: any) => r.n)).toEqual([4, 3, 2, 1]);
    expect(V.sortRows(rows, columns, null).map((r: any) => r.n)).toEqual([3, 1, 2, 4]);
    expect(V.sortRows(rows, columns, { col: "missing", dir: "asc" }).map((r: any) => r.n)).toEqual([3, 1, 2, 4]);
  });
});

describe("labels, times and who", () => {
  /* REQ-060: Only an exact live session identity in the selected project resolves an assignment. */
  test("resolves assigned sessions by project and identity", () => {
    const sessions = [
      { session_id: "codex:old", name: "dev", cwd: "/a", host: null },
      { session_id: "codex:new", name: "dev", cwd: "/b", host: null },
    ];
    expect(V.assignedSession(sessions, "/a", "codex:old")).toEqual(sessions[0]);
    expect(V.assignedSession(sessions, "/a", "codex:new")).toBeNull();
    expect(V.assignedSession(sessions, "/a", "dev")).toBeNull();
    expect(V.assignedSession(sessions, "/a", "codex:gone")).toBeNull();
  });

  /* REQ-060: Board filters combine assigned session and release version. */
  test("filters issues by current assignment and release", () => {
    const issue = { assigned: "codex:one", release: "0.8.0" };
    expect(V.issueMatches(issue, "codex:one", "0.8.0")).toBe(true);
    expect(V.issueMatches(issue, "codex:two", "0.8.0")).toBe(false);
    expect(V.issueMatches(issue, "codex:one", "0.9.0")).toBe(false);
    expect(V.issueMatches({}, "-", null)).toBe(true);
    expect(V.issueMatches(issue, "-", null)).toBe(false);
  });
  /* REQ-054: X-3: a requirement's label: its id, then its issues ascending, "+n" over three. */
  test("label", () => {
    expect(V.label("REQ-051", [])).toEqual({ text: "REQ-051", full: "REQ-051" });
    expect(V.label("REQ-051", [12, 6]).text).toBe("REQ-051 #6 #12");
    expect(V.label("REQ-051", [9, 1, 5, 3, 3])).toEqual({ text: "REQ-051 #1 #3 #5 +1", full: "REQ-051 #1 #3 #5 #9" });
  });
  /* REQ-054: C-4: relative times. */
  test("relative", () => {
    expect(V.relative(1000, 1030).text).toBe("just now");
    expect(V.relative(1000, 1000 + 180).text).toBe("3 min ago");
    expect(V.relative(1000, 1000 + 7200).text).toBe("2 h ago");
    expect(V.relative(1000, 1000 + 86400).text).toBe("1 day ago");
    expect(V.relative(1000, 1000 + 3 * 86400).text).toBe("3 days ago");
  });
  /* REQ-054: C-5: who made a change, one definition for both tabs (user, session, import). */
  test("whoText", () => {
    expect(V.whoText({ kind: "user", name: "user" })).toBe("you");
    expect(V.whoText({ kind: "session", name: "shop-dev-1" })).toBe("shop-dev-1");
    expect(V.whoText({ kind: "import", name: "docs/requirements.md" })).toBe("import (docs/requirements.md)");
    expect(V.whoText(null)).toBe("a session");
  });
});
