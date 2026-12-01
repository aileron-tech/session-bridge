// The shared view module of the admin page (REQ-054): one address codec,
// one set of view components (switcher, filter bar, table, board, card,
// detail panel) and one way to link an issue and a requirement, so the
// Issues and Requirements tabs look, behave and cross-reference alike.
//
// It never calls the bridge: tabs pass data in and get events out. Every
// text goes through textContent. The admin page loads this file as a classic
// script (`globalThis.Views`); the qa/ tests load it with require() and test
// the pure parts (the codec, sorting, labels) directly.
(function (root) {
  "use strict";

  // --- Address state (the hash), REQ-054 C-3 ---------------------------------
  //
  // `#<tab>?<key>=<value>&...`, keys in KEYS order, values encodeURIComponent,
  // lists comma-joined, empty keys left out. A key that does not apply to the
  // tab (C-2) is left out too. `token` is the page's own and never written.

  const TAB = /^[a-z][a-z0-9-]{0,31}$/;
  const ID = /^[a-z0-9][a-z0-9-]{0,31}$/;
  const NAME = /^[A-Za-z0-9._-]{1,64}$/;
  const REQ = /^REQ-[0-9]{3,9}$/;
  const NUMBER = /^[0-9]{1,9}$/;
  const VERSION = /^[0-9A-Za-z.+-]{1,32}$/;
  const SEL = /^(#[0-9]{1,9}|REQ-[0-9]{3,9})$/;
  const SORT = /^([a-z_]{1,32}):(asc|desc)$/;
  const STATUS = ["draft", "approved", "deprecated"];

  // Which tab each filter applies to (C-2); absent means both.
  const ONLY = { state: "issues", assigned: "issues", owner: "requirements", lane: "requirements", status: "requirements", level: "requirements", gap: "requirements", mode: "requirements" };
  const KEYS = ["project", "view", "mode", "q", "state", "lane", "assigned", "owner", "requirement", "issue", "release", "status", "level", "gap", "sort", "sel"];
  const FILTERS = ["state", "lane", "assigned", "owner", "requirement", "issue", "release", "status", "level", "gap"];
  const LISTS = new Set(["state", "lane", "issue", "status"]);

  /** A state with nothing set, for `tab`. */
  function emptyState(tab) {
    return {
      tab,
      project: null,
      view: null,
      mode: null,
      q: null,
      filters: { state: [], lane: [], assigned: null, owner: null, requirement: null, issue: [], release: null, status: [], level: null, gap: null },
      sort: null,
      sel: null,
    };
  }

  /** Whether one decoded value is valid for `key` (AC-8: anything else is dropped). */
  function validValue(key, value) {
    switch (key) {
      // An absolute folder: `/...`, a Windows drive path (`C:\...`, `C:/...`)
      // or a UNC path (`\\server\share\...`).
      case "project": return /^(\/|[A-Za-z]:[\\/]|\\\\[^\\])/.test(value) && value.length <= 4096 && !/[\u0000-\u001f]/.test(value);
      case "view": return value === "board" || value === "list";
      case "mode": return value === "tree";
      case "q": return value.length <= 200 && !/[\u0000-\u001f]/.test(value);
      case "state": case "lane": return ID.test(value);
      case "owner": return value === "-" || NAME.test(value);
      case "assigned": return value === "-" || /^[A-Za-z0-9._:-]{1,256}$/.test(value);
      case "requirement": return REQ.test(value);
      case "issue": return value === "-" || NUMBER.test(value);
      case "release": return value === "-" || VERSION.test(value);
      case "status": return STATUS.includes(value);
      case "level": return value === "high" || value === "low";
      case "gap": return /^G-[1-9]$/.test(value);
      case "sort": return SORT.test(value);
      case "sel": return SEL.test(value);
      default: return false;
    }
  }

  function applies(key, tab) {
    return !ONLY[key] || ONLY[key] === tab;
  }

  /** A list filter as both directions write it: valid items once each, and
   * "-" (none) alone in the issue filter. */
  function normalList(key, items) {
    let list = [...new Set(items.filter((v) => v && validValue(key, v)))];
    if (key === "issue" && list.includes("-")) list = ["-"];
    return list;
  }

  /** The state a hash names; an unknown key or bad value is dropped, never an error. */
  function parseHash(text) {
    const raw = String(text || "").replace(/^#/, "");
    const at = raw.indexOf("?");
    const tab = at < 0 ? raw : raw.slice(0, at);
    const state = emptyState(TAB.test(tab) ? tab : null);
    if (!state.tab) return state;
    const query = at < 0 ? "" : raw.slice(at + 1);
    for (const pair of query.split("&")) {
      if (!pair) continue;
      const eq = pair.indexOf("=");
      if (eq < 1) continue;
      const key = pair.slice(0, eq);
      if (!KEYS.includes(key) || !applies(key, state.tab)) continue;
      let value;
      try {
        value = decodeURIComponent(pair.slice(eq + 1));
      } catch (_) {
        continue;
      }
      if (LISTS.has(key)) {
        const items = normalList(key, value.split(","));
        if (items.length) state.filters[key] = items;
      } else if (validValue(key, value)) {
        if (key === "sort") {
          const [, col, dir] = SORT.exec(value);
          state.sort = { col, dir };
        } else if (FILTERS.includes(key)) state.filters[key] = value;
        else state[key] = value;
      }
    }
    return state;
  }

  /** The hash of a state (the inverse of parseHash for every valid state). */
  function formatHash(state) {
    if (!state || !TAB.test(state.tab || "")) return "";
    const parts = [];
    for (const key of KEYS) {
      if (!applies(key, state.tab)) continue;
      let value = null;
      if (key === "sort") value = state.sort ? `${state.sort.col}:${state.sort.dir}` : null;
      else if (FILTERS.includes(key)) {
        const v = state.filters ? state.filters[key] : null;
        value = LISTS.has(key) ? (Array.isArray(v) && normalList(key, v).join(",")) || null : v;
      } else value = state[key];
      if (value === null || value === undefined || value === "") continue;
      if (!LISTS.has(key) && !validValue(key, String(value))) continue;
      parts.push(`${key}=${encodeURIComponent(value).replace(/%2C/g, ",")}`);
    }
    return `#${state.tab}${parts.length ? `?${parts.join("&")}` : ""}`;
  }

  // --- Navigation ---------------------------------------------------------------
  //
  // go(state, {push}): pushState for navigation (a cross-link, opening an
  // item, a tab switch), replaceState for typing and filter changes. The
  // scroll offset of the view being left is kept in its history entry and
  // handed back on Back.

  const listeners = [];
  // The scroller of the view on screen: a hidden tab's scroller has no box.
  function scroller() {
    if (!root.document) return null;
    return [...root.document.querySelectorAll("[data-view-scroll]")].find((v) => v.getClientRects().length) || null;
  }
  function scrollOf() {
    const view = scroller();
    return view ? view.scrollTop : root.scrollY || 0;
  }
  /** Whether the entry on screen was opened by a cross-link: its panel then
   * offers Back (X-2). */
  function openedByLink() {
    return Boolean(root.history && root.history.state && root.history.state.panelFromLink);
  }
  /** Puts back the scroll offset a history entry kept (Back, X-2). */
  function restoreScroll(scroll) {
    if (typeof scroll !== "number") return;
    const view = scroller();
    if (view) view.scrollTop = scroll;
    else if (root.scrollTo) root.scrollTo(0, scroll);
  }
  function go(state, options) {
    const push = Boolean(options && options.push);
    const hash = formatHash(state);
    if (!hash || !root.history) return;
    if (push) {
      // Keep the entry Back returns to as it was (no bare "#" on a page without a hash).
      root.history.replaceState({ ...(root.history.state || {}), scroll: scrollOf() }, "", root.location.hash || root.location.pathname + root.location.search);
      root.history.pushState({ scroll: 0, panelFromLink: Boolean(options && options.fromLink) }, "", hash);
    } else {
      root.history.replaceState({ ...(root.history.state || {}) }, "", hash);
    }
    for (const fn of listeners) fn(parseHash(hash), { scroll: push ? 0 : null, push });
  }
  function onState(fn) {
    listeners.push(fn);
    if (listeners.length === 1 && root.addEventListener) {
      root.addEventListener("popstate", (event) => {
        const state = parseHash(root.location.hash);
        const scroll = event.state && typeof event.state.scroll === "number" ? event.state.scroll : null;
        for (const each of listeners) each(state, { scroll, push: false });
      });
    }
    fn(parseHash(root.location ? root.location.hash : ""), { scroll: null, push: false });
  }

  // --- Pure helpers -------------------------------------------------------------

  /** Empty values sort last in both directions; a column may give its own
   * compare; no sort keeps the caller's default order. */
  function sortRows(rows, columns, sort) {
    if (!sort) return rows.slice();
    const column = columns.find((c) => c.key === sort.col);
    if (!column) return rows.slice();
    const value = column.value || ((row) => row[column.key]);
    const empty = (v) => v === null || v === undefined || v === "" || (Array.isArray(v) && !v.length);
    const compare = column.compare || ((a, b) => (typeof a === "number" && typeof b === "number" ? a - b : String(a).localeCompare(String(b), undefined, { numeric: true })));
    const dir = sort.dir === "desc" ? -1 : 1;
    return rows
      .map((row, index) => ({ row, index, v: value(row) }))
      .sort((x, y) => {
        const ex = empty(x.v), ey = empty(y.v);
        if (ex || ey) return ex === ey ? x.index - y.index : ex ? 1 : -1;
        return dir * compare(x.v, y.v) || x.index - y.index;
      })
      .map((x) => x.row);
  }

  /** A requirement's label: its id and its issues ascending, "+n" over max. */
  function label(id, numbers, options) {
    const max = options && options.max !== undefined ? options.max : 3;
    const sorted = [...new Set((numbers || []).map(Number))].filter((n) => Number.isInteger(n) && n > 0).sort((a, b) => a - b);
    const full = [id, ...sorted.map((n) => `#${n}`)].join(" ");
    const shown = sorted.slice(0, max).map((n) => `#${n}`);
    const more = sorted.length - shown.length;
    return { text: [id, ...shown, ...(more > 0 ? [`+${more}`] : [])].join(" "), full };
  }

  /** "3 min ago" and the exact time, for a time in seconds. */
  function relative(at, now) {
    const current = now === undefined ? Date.now() / 1000 : now;
    const seconds = Math.max(0, Math.round(current - at));
    const exact = new Date(at * 1000).toLocaleString();
    if (seconds < 60) return { text: "just now", exact };
    if (seconds < 3600) return { text: `${Math.floor(seconds / 60)} min ago`, exact };
    if (seconds < 86400) return { text: `${Math.floor(seconds / 3600)} h ago`, exact };
    const days = Math.floor(seconds / 86400);
    return { text: `${days} day${days === 1 ? "" : "s"} ago`, exact };
  }

  /** Who made a change: you, a session by name, or an import of a file. */
  function whoText(who) {
    if (!who) return "a session";
    if (who.kind === "user") return "you";
    if (who.kind === "import") return `import (${who.name})`;
    return who.name || "a session";
  }

  // --- DOM builders -------------------------------------------------------------

  function el(tag, className, text) {
    const node = root.document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) node.textContent = String(text);
    return node;
  }

  /** Board | List: a radio group with arrow keys and one tab stop (C-1). */
  function switcher(node, options, current, onChange) {
    // A redraw (onChange, a poll) keeps the focus in the group: on the checked option.
    const hadFocus = node.contains(root.document.activeElement);
    node.replaceChildren();
    node.className = "view-switch";
    node.setAttribute("role", "radiogroup");
    node.setAttribute("aria-label", "View");
    const buttons = options.map((option) => {
      const button = el("button", "view-switch__option", option.label);
      button.type = "button";
      button.setAttribute("role", "radio");
      button.dataset.value = option.value;
      const on = option.value === current;
      button.setAttribute("aria-checked", String(on));
      button.tabIndex = on ? 0 : -1;
      button.addEventListener("click", () => { if (option.value !== current) onChange(option.value); });
      return button;
    });
    if (buttons.length && !buttons.some((b) => b.tabIndex === 0)) buttons[0].tabIndex = 0;
    // One handler however often it is drawn (not stacked per call).
    node.onkeydown = (event) => {
      const at = buttons.indexOf(root.document.activeElement);
      if (at < 0) return;
      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
      const to = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1 : step ? (at + step + buttons.length) % buttons.length : -1;
      if (to < 0) return;
      event.preventDefault();
      buttons[to].focus();
      buttons[to].click();
    };
    node.append(...buttons);
    if (hadFocus) {
      const checked = buttons.find((b) => b.tabIndex === 0);
      if (checked) checked.focus();
    }
    return node;
  }

  /** One filter bar for both tabs (C-2): search (debounced, Esc clears),
   * selects and multi-choices, in the order given; it wraps when narrow.
   * Build it once per state change, never on a poll: a redraw replaces the
   * search input, so its focus and any text not yet sent (250 ms) are lost. */
  function filterBar(node, fields, values, onChange) {
    node.replaceChildren();
    node.className = "view-filters";
    const current = { ...values };
    const changed = () => onChange({ ...current });
    let typing = null;
    for (const field of fields) {
      const id = `view-filter-${field.key}`;
      const wrap = el("div", `view-filters__field view-filters__field--${field.kind}`);
      wrap.dataset.qa = `filter:${field.key}`;
      if (field.kind === "search") {
        const labelNode = el("label", "view-filters__label", field.label);
        labelNode.htmlFor = id;
        const input = el("input");
        input.type = "search";
        input.id = id;
        input.autocomplete = "off";
        input.value = current[field.key] || "";
        input.addEventListener("input", () => {
          clearTimeout(typing);
          typing = setTimeout(() => { current[field.key] = input.value.trim() || null; changed(); }, 250);
        });
        input.addEventListener("keydown", (event) => {
          if (event.key !== "Escape" || !input.value) return;
          input.value = "";
          clearTimeout(typing);
          current[field.key] = null;
          changed();
        });
        wrap.append(labelNode, input);
      } else if (field.kind === "select") {
        const labelNode = el("label", "view-filters__label", field.label);
        labelNode.htmlFor = id;
        const select = el("select");
        select.id = id;
        select.append(el("option", null, field.any || "All"));
        select.firstChild.value = "";
        for (const option of field.options) {
          const item = el("option", null, option.label);
          item.value = option.value;
          select.append(item);
        }
        select.value = current[field.key] || "";
        select.addEventListener("change", () => { current[field.key] = select.value || null; changed(); });
        wrap.append(labelNode, select);
      } else {
        const group = el("fieldset", "view-filters__multi");
        group.append(el("legend", "view-filters__label", field.label));
        const chosen = new Set(current[field.key] || []);
        for (const option of field.options) {
          const item = el("label", "view-filters__choice");
          const box = el("input");
          box.type = "checkbox";
          box.value = option.value;
          box.checked = chosen.has(option.value);
          box.addEventListener("change", () => {
            if (box.checked) chosen.add(option.value);
            else chosen.delete(option.value);
            current[field.key] = field.options.map((o) => o.value).filter((v) => chosen.has(v));
            changed();
          });
          item.append(box, " ", option.label);
          group.append(item);
        }
        wrap.append(group);
      }
      node.append(wrap);
    }
    return node;
  }

  /** A list view (C-4): sortable headers (aria-sort), one tab stop over the
   * rows, Up/Down, Enter opens; a re-render keeps scroll and the focus: the
   * same row, the same control in it (by data-qa), or the same header. */
  function table(node, spec) {
    const scroller = node;
    const scrollTop = scroller.scrollTop;
    const active = root.document.activeElement;
    const inside = active && active !== scroller && scroller.contains(active) ? active : null;
    const focusRow = inside ? inside.closest("tr[data-key]") : null;
    const hadFocus = focusRow ? focusRow.dataset.key : null;
    const focusControl = focusRow && inside !== focusRow && inside.dataset.qa ? inside.dataset.qa : null;
    const focusHead = inside && !focusRow && inside.dataset.col ? inside.dataset.col : null;
    const focusKey = spec.focus !== undefined && spec.focus !== null ? String(spec.focus) : hadFocus;
    const tableNode = el("table", "view-table");
    const head = el("tr");
    for (const column of spec.columns) {
      const th = el("th", "view-table__head");
      th.scope = "col";
      if (column.sortable) {
        const sorted = spec.sort && spec.sort.col === column.key ? spec.sort.dir : null;
        th.setAttribute("aria-sort", sorted === "asc" ? "ascending" : sorted === "desc" ? "descending" : "none");
        const button = el("button", "view-table__sort", column.label);
        button.type = "button";
        button.dataset.col = column.key;
        button.addEventListener("click", () => spec.onSort({ col: column.key, dir: sorted === "asc" ? "desc" : "asc" }));
        th.append(button);
      } else {
        th.textContent = column.label;
      }
      head.append(th);
    }
    const thead = el("thead");
    thead.append(head);
    const body = el("tbody");
    const rows = spec.rows.map((row) => {
      const tr = el("tr", "view-table__row");
      const key = String(spec.key(row));
      tr.dataset.key = key;
      tr.dataset.qa = `row:${key}`;
      tr.tabIndex = -1;
      for (const column of spec.columns) {
        const td = el("td", "view-table__cell");
        const content = column.cell ? column.cell(row) : row[column.key];
        if (content instanceof root.Node) td.append(content);
        else td.textContent = content === null || content === undefined ? "" : String(content);
        tr.append(td);
      }
      tr.addEventListener("click", (event) => { if (!event.target.closest("button, a")) spec.onOpen(row); });
      tr.addEventListener("keydown", (event) => {
        const at = rows.indexOf(tr);
        const to = event.key === "ArrowDown" ? at + 1 : event.key === "ArrowUp" ? at - 1 : event.key === "Home" ? 0 : event.key === "End" ? rows.length - 1 : null;
        if (event.key === "Enter" && event.target === tr) { event.preventDefault(); spec.onOpen(row); return; }
        if (to === null || to < 0 || to >= rows.length) return;
        event.preventDefault();
        tr.tabIndex = -1;
        rows[to].tabIndex = 0;
        rows[to].focus();
      });
      body.append(tr);
      return tr;
    });
    const focused = rows.find((r) => r.dataset.key === focusKey) || rows[0];
    if (focused) focused.tabIndex = 0;
    tableNode.append(thead, body);
    scroller.replaceChildren(tableNode);
    scroller.scrollTop = scrollTop;
    const sortButton = focusHead ? [...thead.querySelectorAll("button[data-col]")].find((b) => b.dataset.col === focusHead) : null;
    // A control that is gone (an ended session's chip is no button) leaves the row.
    const control = focusControl && focused && focused.dataset.key === hadFocus
      ? [...focused.querySelectorAll("[data-qa]")].find((c) => c.dataset.qa === focusControl && c.tabIndex >= 0)
      : null;
    if (sortButton) sortButton.focus({ preventScroll: true });
    else if (control) control.focus({ preventScroll: true });
    else if (hadFocus && focused) focused.focus({ preventScroll: true });
    return tableNode;
  }

  /** A board (C-4): lanes in order with their count and cards; a foldable
   * lane is a <details> whose cards are built only while it is open. Same
   * classes and data-qa names as the Issues board had. */
  function board(node, spec) {
    const lanes = spec.lanes.map((lane) => {
      const list = () => {
        if (!lane.items.length) return el("p", "lane__empty", spec.empty || "No issues");
        const ol = el("ol", "lane__cards");
        ol.append(...lane.items.map(spec.card));
        return ol;
      };
      if (lane.foldable) {
        const details = el("details", "lane lane--closed");
        details.dataset.qa = lane.qa || `lane:${lane.id}`;
        details.id = lane.domId || `lane-${lane.id}`;
        details.open = Boolean(lane.open);
        const summary = el("summary", "lane__title");
        summary.append(`${lane.label} `, el("span", "lane__count", String(lane.count !== undefined ? lane.count : lane.items.length)));
        details.append(summary);
        if (lane.open) details.append(list());
        details.addEventListener("toggle", () => { if (details.open !== Boolean(lane.open) && lane.onToggle) lane.onToggle(details.open); });
        return details;
      }
      const section = el("section", "lane");
      section.dataset.qa = lane.qa || `lane:${lane.id}`;
      section.id = lane.domId || `lane-${lane.id}`;
      const title = el("h3", "lane__title");
      title.id = `lane-title-${lane.id}`;
      title.tabIndex = -1;
      title.append(lane.label, " ", el("span", "lane__count", String(lane.count !== undefined ? lane.count : lane.items.length)));
      section.setAttribute("aria-labelledby", title.id);
      section.append(title, list());
      return section;
    });
    node.replaceChildren(...lanes);
    return node;
  }

  /** One card design for both tabs (C-4): label first, then the title (a
   * button that opens it), then its chips. `kind` keeps each tab's class
   * names beside the shared `card` ones. */
  function card(spec) {
    const kind = spec.kind;
    const item = el("li");
    const mods = (spec.modifiers || []).map((m) => ` ${kind}--${m}`).join("");
    const article = el("article", `card ${kind}${mods}`);
    article.dataset.qa = spec.qa;
    article.id = `${kind}-${spec.key}`;
    const head = el("h4", `card__head ${kind}__head`);
    const open = el("button", `card__open ${kind}__open`, spec.title);
    open.type = "button";
    open.id = `${kind}-open-${spec.key}`;
    open.addEventListener("click", spec.onOpen);
    head.append(el("span", `card__id ${kind}__id`, spec.label), " ", open);
    article.setAttribute("aria-labelledby", open.id);
    const meta = el("ul", `card__meta ${kind}__meta`);
    meta.setAttribute("aria-label", "Details");
    // Each chip in its own item; a ready <li> (a group of chips) as it is.
    for (const node of spec.meta || []) {
      if (node.tagName === "LI") {
        meta.append(node);
        continue;
      }
      const li = el("li");
      li.append(node);
      meta.append(li);
    }
    article.append(head, meta);
    item.append(article);
    return item;
  }

  /** One non-modal detail panel for both tabs (C-5): header, sections,
   * actions, Close and Esc; focus moves in on open and back on close. */
  function detail(panel, spec) {
    const opener = panel.hidden ? root.document.activeElement : panel.__opener;
    panel.__opener = opener;
    // A re-render (new data) keeps the focus on a node it puts back, such as
    // a form passed in `actions`, with the caret where it was.
    const had = !panel.hidden && panel.contains(root.document.activeElement) ? root.document.activeElement : null;
    const caret = had && typeof had.selectionStart === "number" ? [had.selectionStart, had.selectionEnd] : null;
    panel.replaceChildren();
    panel.classList.add("view-detail");
    panel.setAttribute("role", "region");
    const titleId = `${panel.id || "view-detail"}-title`;
    panel.setAttribute("aria-labelledby", titleId);
    const header = el("div", "view-detail__head");
    const title = el("h2", "view-detail__title", spec.title);
    title.id = titleId;
    title.tabIndex = -1;
    const badges = el("span", "view-detail__badges");
    badges.append(...(spec.badges || []));
    const tools = el("div", "view-detail__tools");
    if (spec.onBack) {
      const back = el("button", "button button--quiet view-detail__back", "Back");
      back.type = "button";
      back.addEventListener("click", spec.onBack);
      tools.append(back);
    }
    const close = el("button", "button button--quiet view-detail__close", "Close");
    close.type = "button";
    // The panel's own qa hook names its Close too (`issue-detail-close`).
    if (panel.dataset.qa) close.dataset.qa = `${panel.dataset.qa}-close`;
    const closePanel = () => {
      panel.hidden = true;
      if (spec.onClose) spec.onClose();
      if (panel.__opener && panel.__opener.isConnected) panel.__opener.focus();
    };
    close.addEventListener("click", closePanel);
    tools.append(close);
    header.append(title, badges, tools);
    panel.append(header);
    for (const section of spec.sections || []) {
      const box = el("section", "view-detail__section");
      if (section.heading) box.append(el("h3", "view-detail__heading", section.heading));
      box.append(...section.nodes);
      panel.append(box);
    }
    if (spec.actions && spec.actions.length) {
      const actions = el("div", "view-detail__actions");
      actions.append(...spec.actions);
      panel.append(actions);
    }
    panel.onkeydown = (event) => { if (event.key === "Escape") { event.stopPropagation(); closePanel(); } };
    const wasHidden = panel.hidden;
    panel.hidden = false;
    if (wasHidden) title.focus();
    else if (had && had.isConnected && root.document.activeElement !== had) {
      had.focus({ preventScroll: true });
      if (caret) had.setSelectionRange(caret[0], caret[1]);
    }
    return { close: closePanel };
  }

  /** "#6": opens the issue on the Issues tab (X-1); never writes (X-5). */
  function issueLink(project, number) {
    const button = el("button", "link-button view-link view-link--issue", `#${number}`);
    button.type = "button";
    button.dataset.qa = `issue-link:${number}`;
    button.addEventListener("click", () => go({ ...emptyState("issues"), project, sel: `#${number}` }, { push: true, fromLink: true }));
    return button;
  }

  /** A requirement's label: opens it on the Requirements tab (X-1). */
  function reqLink(project, id, numbers) {
    const text = label(id, numbers);
    const button = el("button", "link-button view-link view-link--req", text.text);
    button.type = "button";
    button.title = text.full;
    button.dataset.qa = `req-link:${id}`;
    button.addEventListener("click", () => go({ ...emptyState("requirements"), project, sel: id }, { push: true, fromLink: true }));
    return button;
  }

  /** A current assignment resolves only by exact identity in this project. */
  function assignedSession(sessions, project, assigned) {
    return sessions.find((s) => s.session_id === assigned && !s.host && s.cwd === project) ?? null;
  }

  function issueMatches(issue, assigned, release) {
    return (!assigned || (assigned === "-" ? !issue.assigned : issue.assigned === assigned))
      && (!release || (release === "-" ? !issue.release : issue.release === release));
  }

  const api = {
    KEYS, emptyState, parseHash, formatHash, go, onState, restoreScroll, openedByLink,
    sortRows, label, relative, whoText, assignedSession, issueMatches,
    switcher, filterBar, table, board, card, detail, issueLink, reqLink,
  };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else root.Views = api;
})(globalThis);
