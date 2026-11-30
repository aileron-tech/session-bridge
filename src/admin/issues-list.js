// The Issues tab's List view (REQ-043 A-1, AC-33..AC-40): beside the
// Board, a table of every issue of the project, closed and released ones
// included, from the bridge's issue_rows call (pages of 100). A search box,
// state, owner and requirement filters (combined), and a sort on each
// column; the view, query, filters and sort live in the address (D-A5), so a
// reload or a shared link opens the same list. A row opens the issue's
// panel, as a card does. Built from the shared view module (views.js).
// Loaded after admin.js, whose helpers (call, board, boardStates,
// stateLabel, assigneeChip, viewState, writeView, ...) it uses.
"use strict";

let issuesView = "board"; // "board" | "list"
// The list's own state; the owner filter is the board's (boardOwner), one
// `owner` key for both views.
let listState = { q: null, states: [], requirement: null, sort: null, page: 0 };
let listReply = null;
let listProblem = "";
let listAsked = 0;
let shownListBar = "";
let shownListTable = "";

function listOwner() {
  return boardOwner === NO_OWNER ? "-" : boardOwner || null;
}

/** Board | List, above the view. */
function renderIssuesSwitch() {
  Views.switcher($("issues-switch"), [{ value: "board", label: "Board" }, { value: "list", label: "List" }], issuesView, setIssuesView);
  syncStateNote();
  syncClosedLink();
}

// AC-41: the finished issues are the List's history: a link under the
// board opens the List filtered to the final states, newest first, the
// search empty (Back returns to the board). #33 words it "n older" once the
// Closed lane holds only the previous release.
function syncClosedLink() {
  const finals = boardStates().filter((s) => s.final).map((s) => s.id);
  const count = board?.closed_count ?? 0;
  $("issues-closed-link").hidden = issuesView !== "board" || !count || !finals.length;
  $("issues-closed-open").textContent = `${count} finished ${count === 1 ? "issue" : "issues"} in the List`;
}
function openClosedInList() {
  const finals = boardStates().filter((s) => s.final).map((s) => s.id);
  const state = viewState("issues");
  state.view = "list";
  state.q = null;
  state.sort = null;
  state.filters.state = finals;
  state.filters.requirement = null;
  state.sel = null;
  Views.go(state, { push: true });
}

// The address's state filter is the List's until the Board filters by it
// (#32): on the Board it says so, with a way to the List or to clear it,
// rather than showing every lane as if no filter were set.
function syncStateNote() {
  const states = listState.states ?? [];
  const on = issuesView === "board" && states.length > 0;
  $("issues-state-note").hidden = !on;
  if (on) $("issues-state-note-text").textContent = `State filter (${states.map((id) => stateLabel(id)).join(", ")}) applies to the List view; switch to List or clear it.`;
}

function setIssuesView(view) {
  issuesView = view === "list" ? "list" : "board";
  // The nav follows the view: lanes for the board, the list for the list.
  navSelection.issues = issuesView === "list" ? "list" : null;
  renderIssuesSwitch();
  renderNavFor("issues");
  if (issuesView === "list") {
    renderListBar(true);
    refreshList();
  }
  writeView("issues");
}

// The filter bar, built when its options or values change and never under
// the user's typing (a rebuild replaces the search box).
function renderListBar(force = false) {
  const node = $("issues-filters");
  const owners = [...new Set([...(board?.cards ?? []).map((c) => c.assigned), ...(listReply?.rows ?? []).map((r) => r.assigned), ...sessions.filter((s) => !s.host && s.cwd === board?.project).map((s) => s.session_id), listOwner()].filter((v) => v && v !== "-"))].sort((a, b) => a.localeCompare(b));
  const releases = [...new Set([...releaseCatalog.map((r) => r.version), ...(listReply?.rows ?? []).map((r) => r.release), boardRelease].filter((v) => v && v !== "-"))].sort();
  const requirements = [...new Set((board?.cards ?? []).flatMap((c) => c.requirements ?? []))].sort();
  if (listState.requirement && !requirements.includes(listState.requirement)) requirements.push(listState.requirement);
  const fields = [
    { key: "q", label: "Search", kind: "search" },
    { key: "state", label: "State", kind: "multi", options: boardStates().map((s) => ({ value: s.id, label: s.label })) },
    { key: "assigned", label: "Assigned", kind: "select", any: "Everyone", options: [...owners.map((o) => ({ value: o, label: assignedLabel(o) })), { value: "-", label: "Unassigned" }] },
    { key: "release", label: "Release", kind: "select", any: "All releases", options: [...releases.map((v) => ({ value: v, label: v })), { value: "-", label: "No release" }] },
    { key: "requirement", label: "Requirement", kind: "select", any: "Any requirement", options: requirements.map((id) => ({ value: id, label: id })) },
  ];
  const values = { q: listState.q, state: listState.states, assigned: listOwner(), release: boardRelease || null, requirement: listState.requirement };
  const key = JSON.stringify([fields, values]);
  const focused = node.contains(document.activeElement) ? document.activeElement : null;
  if (!force && (key === shownListBar || (focused && focused.tagName !== "SELECT"))) return;
  const focusedFilter = focused?.tagName === "SELECT" ? focused.closest("[data-qa]")?.dataset.qa : null;
  shownListBar = key;
  Views.filterBar(node, fields, values, (next) => {
    listState = { ...listState, q: next.q, states: next.state ?? [], requirement: next.requirement, page: 0 };
    boardOwner = next.assigned === "-" ? NO_OWNER : next.assigned ?? "";
    boardRelease = next.release ?? "";
    shownListBar = JSON.stringify([fields, { q: next.q, state: next.state ?? [], assigned: next.assigned, release: next.release, requirement: next.requirement }]);
    writeView("issues");
    refreshList();
    renderBoard(true);
  });
  if (focusedFilter) node.querySelector(`[data-qa="${focusedFilter}"] select`)?.focus({ preventScroll: true });
}

/** Reads the shown page of rows again (the board's 5-second refresh calls it). */
async function refreshList() {
  if (issuesView !== "list" || $("tab-issues").hidden) return;
  const project = board?.project ?? boardFolder();
  if (!project) return;
  const ask = ++listAsked;
  const request = { method: "issue_rows", project, state: listState.states, page: listState.page };
  if (listState.q) request.query = listState.q;
  if (listOwner()) request.assigned = listOwner();
  if (boardRelease) request.release = boardRelease;
  if (listState.requirement) request.requirement = listState.requirement;
  if (listState.sort) request.sort = listState.sort;
  try {
    const reply = await call(request);
    if (ask !== listAsked || project !== boardFolder()) return;
    if (!Array.isArray(reply.rows) || !Number.isInteger(reply.total) || !Number.isInteger(reply.page) || !Number.isInteger(reply.pages)) throw new Error("Invalid issue list response");
    listReply = reply;
    // The bridge clamps a page past the end: Previous starts from that page.
    listState = { ...listState, page: reply.page };
    listProblem = "";
  } catch (error) {
    if (ask !== listAsked || project !== boardFolder()) return;
    // A refused search (REQ-043's limits) says why; the last rows stay.
    listProblem = error.message;
  }
  renderList();
}

// A snippet as the store gives it, matched words in [ ]: text with <mark>s,
// built as nodes, never as markup (D-A4, AC-40).
function snippetNode(text) {
  const node = element("span", "issue-row__snippet");
  text.split(/(\[[^\]]*\])/).forEach((part) => {
    if (/^\[[^\]]*\]$/.test(part)) node.append(element("mark", null, part.slice(1, -1)));
    else if (part) node.append(part);
  });
  return node;
}

function listColumns(project) {
  const chip = (field, role) => (row) => (row[field] ? assigneeChip(role, row[field]) : "");
  return [
    { key: "number", label: "#", sortable: true, cell: (row) => `#${row.number}` },
    {
      key: "title", label: "Title", sortable: true,
      cell: (row) => {
        const box = element("span", "issue-row__title");
        box.append(element("span", "issue-row__name", row.title));
        if (row.snippet) box.append(snippetNode(row.snippet));
        return box;
      },
    },
    { key: "state", label: "State", sortable: true, cell: (row) => element("span", "badge badge--state", stateLabel(row.state)) },
    { key: "assigned", label: "Assigned", sortable: true, cell: chip("assigned", "assigned") },
    {
      key: "requirements", label: "Requirements", sortable: false,
      cell: (row) => {
        const box = element("span", "issue-row__reqs");
        for (const id of row.requirements ?? []) box.append(Views.reqLink(project, id));
        return box;
      },
    },
    { key: "release", label: "Release", sortable: true, cell: (row) => row.release ?? "-" },
    {
      key: "updated", label: "Updated", sortable: true,
      cell: (row) => {
        const when = Views.relative(row.updated);
        const node = element("time", "issue-row__updated", when.text);
        node.title = when.exact;
        node.dateTime = new Date(row.updated * 1000).toISOString();
        return node;
      },
    },
  ];
}

function renderList() {
  const reply = listReply;
  const project = board?.project ?? boardFolder();
  $("issues-list-problem").textContent = listProblem;
  if (!reply) {
    $("issues-table").replaceChildren();
    $("issues-list-count").textContent = "";
    $("issues-pager").hidden = true;
    return;
  }
  const total = reply.total;
  $("issues-list-count").textContent = `${total} ${total === 1 ? "issue" : "issues"}${listState.q ? ` matching "${listState.q}"` : ""}${reply.pages > 1 ? `, page ${reply.page + 1} of ${reply.pages}` : ""}`;
  $("issues-prev").disabled = reply.page <= 0;
  $("issues-next").disabled = reply.page >= reply.pages - 1;
  $("issues-pager").hidden = reply.pages <= 1;
  $("issues-list-empty").hidden = total > 0;
  // The 2-s refresh redraws only when what the table shows changed: its
  // rows, sort and page, and what a cell derives (state labels, the chips'
  // session state, the relative times); a redraw would replace the focused
  // control (AC-39).
  const shown = JSON.stringify([
    project, reply.rows, listState.sort, reply.page,
    boardStates().map((s) => [s.id, s.label]),
    reply.rows.map((row) => ["assigned"].map((field) => {
      const session = row[field] ? boardSession(row[field]) : null;
      return row[field] ? [session?.session_id, session?.name, session?.waiting_for, assignedLabel(row[field])] : null;
    })),
    reply.rows.map((row) => Views.relative(row.updated).text),
  ]);
  if (shown === shownListTable && $("issues-table").firstChild) {
    renderNavFor("issues");
    return;
  }
  shownListTable = shown;
  Views.table($("issues-table"), {
    columns: listColumns(project),
    rows: reply.rows,
    key: (row) => row.number,
    sort: listState.sort,
    onSort: (sort) => {
      listState = { ...listState, sort, page: 0 };
      writeView("issues");
      refreshList();
    },
    // As a card opens (openHere): Close then steps back to the List's entry.
    onOpen: (row) => openHere({ ...viewState("issues"), sel: `#${row.number}` }),
  });
  renderNavFor("issues");
}

/** Focus after the issue panel closes on the List: the issue's row (and
 * the table's one tab stop with it), or the search field when the row is
 * gone (filtered out, on another page). */
function focusListRow(number) {
  const rows = [...$("issues-table").querySelectorAll("tbody tr")];
  const row = rows.find((r) => r.dataset.key === String(number));
  if (!row) {
    $("issues-filters").querySelector('[data-qa="filter:q"] input')?.focus();
    return;
  }
  for (const r of rows) r.tabIndex = r === row ? 0 : -1;
  row.focus({ preventScroll: true });
}

/** The list's part of the address state (viewState in admin.js). */
function listViewState(state) {
  // `state` (workflow state ids) is one key for the List and the Board
  // (#32's Lifecycle opens the Board filtered by it): kept in both views.
  state.filters.state = listState.states;
  if (issuesView !== "list") return state;
  state.view = "list";
  state.q = listState.q;
  state.filters.requirement = listState.requirement;
  state.sort = listState.sort;
  return state;
}

/** Applies the list's part of an address (applyView in admin.js). */
function applyListView(state) {
  const view = state.view === "list" ? "list" : "board";
  listState = { q: state.q, states: state.filters.state ?? [], requirement: state.filters.requirement, sort: state.sort, page: 0 };
  if (view !== issuesView) {
    issuesView = view;
    navSelection.issues = view === "list" ? "list" : null;
  }
  renderIssuesSwitch();
  if (view === "list") {
    renderListBar(true);
    refreshList();
  }
}

document.addEventListener("DOMContentLoaded", () => {
  renderIssuesSwitch();
  $("issues-state-list").addEventListener("click", () => setIssuesView("list"));
  $("issues-closed-open").addEventListener("click", openClosedInList);
  $("issues-state-clear").addEventListener("click", () => {
    listState = { ...listState, states: [], page: 0 };
    syncStateNote();
    writeView("issues");
  });
  $("issues-prev").addEventListener("click", () => {
    listState = { ...listState, page: Math.max(0, listState.page - 1) };
    refreshList();
  });
  $("issues-next").addEventListener("click", () => {
    listState = { ...listState, page: listState.page + 1 };
    refreshList();
  });
});
