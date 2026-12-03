// session-bridge admin page. All data is written with textContent.
"use strict";

const token = (() => {
  const match = location.hash.match(/token=([A-Z2-7]+)/);
  if (match) {
    sessionStorage.setItem("session-bridge-token", match[1]);
    history.replaceState(null, "", location.pathname);
  }
  return sessionStorage.getItem("session-bridge-token") || "";
})();

const $ = (id) => document.getElementById(id);
let pairing = null; // { id, host }
let editing = false;

async function call(body) {
  const response = await fetch("/api/call", {
    method: "POST",
    headers: { "Content-Type": "application/json", Authorization: `Bearer ${token}` },
    body: JSON.stringify(body),
  });
  if (response.status === 401) {
    throw new Error("Open this page with the link from: session-bridge admin");
  }
  if (response.status === 409) {
    // A role file changed on disk (REQ-037) says so; a repeated send does not.
    const reply = await response.json().catch(() => null);
    const conflict = new Error(reply?.message ?? "Still sending the same message; wait a moment");
    conflict.status = 409; // a stale edit (REQ-044) reloads and keeps the form
    throw conflict;
  }
  if (!response.ok) {
    throw new Error(`Request refused (${response.status})`);
  }
  const reply = await response.json();
  if (reply.result === "error") {
    throw new Error(reply.message);
  }
  return reply;
}

function showError(error) {
  $("error").textContent = error ? error.message : "";
  $("error").hidden = !error;
}

function cell(text, className) {
  const td = document.createElement("td");
  td.textContent = text;
  if (className) td.className = className;
  return td;
}

function stateCell(text, tone) {
  const td = document.createElement("td");
  const span = document.createElement("span");
  span.className = `state state--${tone}`;
  span.textContent = text;
  td.append(span);
  return td;
}

let selfName = "this laptop";
let shownHosts = [];

// Usage (REQ-029), shown on the Peers tab only: host name -> summary and this
// laptop's session usage; refreshed every 5 s while that tab is visible.
let usage = { loaded: false, hosts: new Map(), sessions: [] };
let usageBusy = false;

function hostUsage(name) {
  if (!usage.loaded) return "";
  return usage.hosts.get(name) ?? "usage unavailable";
}

function renderSessionUsage() {
  const rows = usage.sessions;
  $("usage-sessions").hidden = !usage.loaded || rows.length === 0;
  $("usage-sessions-empty").hidden = !usage.loaded || rows.length > 0;
  const live = new Map(sessions.map((s) => [s.session_id, s]));
  $("usage-sessions-body").replaceChildren(...rows.map((row) => {
    const session = live.get(row.session_id);
    const tr = document.createElement("tr");
    tr.dataset.qa = `usage-session:${row.session_id}`;
    const name = cell(session?.name ?? row.session_id);
    const asking = askingBadge(session);
    if (asking) name.append(" ", asking);
    tr.append(name, cell(session?.project ?? "-"), cell(session?.agent ?? "-"));
    // A shared process (Codex app server) is marked; its numbers are the whole process's.
    tr.append(row.usage.kind === "shared" ? stateCell(row.summary, "warn") : cell(row.summary, "usage-cell"));
    return tr;
  }));
}

async function refreshUsage() {
  if (usageBusy || $("tab-peers").hidden) return;
  usageBusy = true;
  try {
    const reply = await call({ method: "usage" });
    usage = {
      loaded: true,
      hosts: new Map(reply.hosts.map((h) => [h.host, h.summary])),
      sessions: reply.sessions,
    };
    const own = reply.hosts.find((h) => h.local);
    $("self-usage").textContent = own ? own.summary : "";
    renderHosts(shownHosts);
    renderSessionUsage();
  } catch (error) {
    showError(error);
  } finally {
    usageBusy = false;
  }
}

function renderSelf(network) {
  selfName = network.host;
  const state = network.port ? `networking on, port ${network.port}` : network.enabled ? "networking on, not listening" : "networking off";
  $("self").textContent = `${network.host} - key ${network.key} - ${state}`;
  if (!editing) {
    $("network-name").value = network.host;
    $("network-port").value = network.port ?? "";
  }
  $("network-toggle").textContent = network.enabled ? "Turn networking off" : "Turn networking on";
  $("network-toggle").dataset.enabled = String(network.enabled);
  // Turning off is the secondary action: a quiet button, with the state beside it.
  $("network-toggle").classList.toggle("button--quiet", network.enabled);
  $("network-state").textContent = network.port ? `On, port ${network.port}` : network.enabled ? "On, not listening" : "Networking off";
  $("network-state").className = `network__state state ${network.port ? "state--ok" : network.enabled ? "state--warn" : "state--muted"}`;
}

function renderIncoming(incoming) {
  $("incoming").hidden = !incoming;
  if (!incoming) return;
  $("incoming-host").textContent = `${incoming.host} (${incoming.address})`;
  $("incoming-code").textContent = incoming.code;
  $("incoming-expires").textContent = incoming.expires_in;
}

function renderHosts(hosts) {
  shownHosts = hosts;
  renderPeersNav();
  const body = $("hosts-body");
  body.replaceChildren();
  $("hosts").hidden = hosts.length === 0;
  $("hosts-empty").hidden = hosts.length > 0;
  for (const host of hosts) {
    const row = document.createElement("tr");
    row.dataset.qa = `host:${host.host}`;
    row.append(cell(host.host), cell(host.key, "mono"), cell(host.addresses[0] ?? "-", "mono"));
    if (host.paired) {
      row.append(stateCell(host.online ? "paired, online" : "paired, offline", host.online ? "ok" : "muted"));
    } else {
      row.append(stateCell("not paired", "warn"));
    }
    row.append(cell(host.paired ? hostUsage(host.host) : "-", "usage-cell"));
    const action = document.createElement("td");
    const button = document.createElement("button");
    button.type = "button";
    if (host.paired) {
      button.className = "button button--danger";
      button.textContent = "Unpair";
      button.dataset.qa = "host-unpair";
      button.addEventListener("click", () => unpair(host.host));
    } else {
      button.className = "button";
      button.textContent = "Pair";
      button.dataset.qa = "host-pair";
      button.addEventListener("click", () => startPairing(host.host));
    }
    action.append(button);
    row.append(action);
    body.append(row);
  }
}

const tones = { queued: "ok", delivered: "ok", forwarded: "ok", pending: "warn", dispatching: "warn", held: "warn", paused: "warn", refused: "bad", uncertain: "bad" };

// Message text arrives as typed Markdown blocks; elements are built here and
// every piece of text goes through textContent or a text node.
function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function inlineNodes(items, parent) {
  for (const item of items) parent.append(inlineNode(item));
  return parent;
}

function inlineNode(item) {
  switch (item.type) {
    case "text": return document.createTextNode(item.text);
    case "code": return element("code", "md__code", item.text);
    case "strong": return inlineNodes(item.content, element("strong"));
    case "emphasis": return inlineNodes(item.content, element("em"));
    case "strike": return inlineNodes(item.content, element("del"));
    case "break": return element("br");
    case "link": {
      if (item.href && /^(https?:|mailto:)/i.test(item.href)) {
        const link = inlineNodes(item.content, element("a", "md__link"));
        link.href = item.href;
        link.target = "_blank";
        link.rel = "noopener noreferrer";
        return link;
      }
      return inlineNodes(item.content, element("span"));
    }
    default: return document.createTextNode("");
  }
}

function blockNodes(blocks, parent) {
  for (const block of blocks) parent.append(blockNode(block));
  return parent;
}

function blockNode(block) {
  switch (block.type) {
    case "paragraph": return inlineNodes(block.content, element("p", "md__p"));
    case "heading": return inlineNodes(block.content, element(`h${Math.min(6, block.level + 2)}`, "md__h"));
    case "code": {
      const pre = element("pre", "md__pre");
      if (block.language) pre.dataset.language = block.language;
      pre.append(element("code", null, block.text));
      return pre;
    }
    case "list": {
      const list = element(block.start === null ? "ul" : "ol", "md__list");
      if (block.start !== null && block.start !== 1) list.start = block.start;
      for (const item of block.items) list.append(blockNodes(item, element("li")));
      return list;
    }
    case "quote": return blockNodes(block.blocks, element("blockquote", "md__quote"));
    case "table": {
      // Long cells wrap inside the bubble; a column whose every cell is
      // short (a "#", a state) stays on one line at its content's width.
      const wrap = element("div", "md__table");
      // A tab stop only for a table that still scrolls sideways once laid out.
      requestAnimationFrame(() => {
        if (wrap.isConnected && wrap.scrollWidth > wrap.clientWidth) wrap.tabIndex = 0;
      });
      const table = element("table");
      const head = element("tr");
      const columns = block.head.map(() => []);
      for (const [i, cell] of block.head.entries()) {
        const th = inlineNodes(cell, element("th"));
        columns[i].push(th);
        head.append(th);
      }
      table.append(element("thead"));
      table.tHead.append(head);
      const body = element("tbody");
      for (const row of block.rows) {
        const tr = element("tr");
        for (const [i, cell] of row.entries()) {
          const td = inlineNodes(cell, element("td"));
          (columns[i] ??= []).push(td);
          tr.append(td);
        }
        body.append(tr);
      }
      for (const cells of columns) {
        if (cells.every((c) => c.textContent.length <= 16)) for (const c of cells) c.classList.add("md__cell--short");
      }
      table.append(body);
      wrap.append(table);
      return wrap;
    }
    case "rule": return element("hr", "md__rule");
    default: return document.createTextNode("");
  }
}

// Chat: one conversation per pair of parties, like direct messages. The
// user's conversations are listed per session; conversations between agents
// are read-only. A session that is no longer live has ended (REQ-038): its
// conversations leave the sidebar once the page knows the live sessions, and
// a channel is listed only while its project has a live session.
let sessions = [];
let sessionsLoaded = false;
let unavailable = [];
let mail = { user: null, messages: [] };
let selected = null; // { kind: "dm", address } | { kind: "pair", key } | { kind: "channel", project }
let shownSidebar = "";
let shownThread = "";
let shownSelection = "";
let sessionsBusy = false;
let channelSettings = {};
let roleBook = { roles: [], assignments: {}, folder: "", files: {}, not_loaded: [] };

function address(id) {
  return `${id.provider}:${id.id}`;
}

function pairKey(a, b) {
  return [a, b].sort().join("|");
}

function initials(label) {
  const words = label.replace(/\(.*\)/, "").trim().split(/[\s_-]+/).filter(Boolean);
  return (words.length > 1 ? words[0][0] + words[1][0] : (words[0] ?? "?").slice(0, 2)).toUpperCase();
}

function avatarTone(text) {
  let hash = 0;
  for (const c of text) hash = (hash * 31 + c.charCodeAt(0)) >>> 0;
  return hash % 6;
}

function avatar(label, key) {
  const mark = element("span", `avatar avatar--${key === "you" ? "you" : avatarTone(key)}`, key === "you" ? "You" : initials(label));
  // Decorative: the name is printed next to it.
  mark.setAttribute("aria-hidden", "true");
  return mark;
}

// Everyone the page can name: live sessions, then parties seen in messages.
function parties() {
  const known = new Map();
  for (const m of mail.messages) {
    known.set(address(m.sender), { label: m.sender_label, live: false });
    known.set(address(m.recipient), { label: m.recipient_label, live: false });
  }
  for (const session of sessions) {
    known.set(session.session_id, { label: session.name, live: true, session });
  }
  return known;
}

function isEnded(party) {
  return sessionsLoaded && /^(claude|codex):/.test(party) && !sessions.some((s) => s.session_id === party);
}

function conversations() {
  const user = mail.user && address(mail.user);
  const byKey = new Map();
  const channels = new Map();
  for (const m of mail.messages) {
    if (m.channel) {
      const entry = channels.get(m.channel) ?? { project: m.channel, messages: [], last: 0 };
      entry.messages.push(m);
      entry.last = Math.max(entry.last, m.created_at);
      channels.set(m.channel, entry);
      continue;
    }
    const from = address(m.sender);
    const to = address(m.recipient);
    const key = pairKey(from, to);
    const entry = byKey.get(key) ?? { key, members: [from, to], messages: [], last: 0 };
    entry.messages.push(m);
    entry.last = Math.max(entry.last, m.created_at);
    byKey.set(key, entry);
  }
  const dms = new Map();
  const agents = [];
  for (const entry of byKey.values()) {
    if (entry.members.some(isEnded)) continue;
    if (user && entry.members.includes(user)) {
      const other = entry.members.find((a) => a !== user) ?? user;
      dms.set(other, entry);
    } else {
      agents.push(entry);
    }
  }
  agents.sort((a, b) => b.last - a.last);
  for (const session of sessions) {
    if (!channels.has(session.project)) channels.set(session.project, { project: session.project, messages: [], last: 0 });
  }
  const channelList = [...channels.values()]
    .filter((c) => !sessionsLoaded || channelMembers(c.project).length > 0)
    .sort((a, b) => b.last - a.last || a.project.localeCompare(b.project));
  return { user, dms, agents, channels: channelList };
}

function sessionLine(session) {
  return [session.project, session.host ?? "this laptop", session.agent, session.status].join(" - ");
}

function badge(text, kind) {
  return element("span", `badge badge--${kind}`, text);
}

// `qa`: a stable hook for the qa/ tests (data-qa), never shown.
function sidebarItem(label, sub, tone, active, onClick, time, mark, badges = [], qa = "") {
  const item = element("li");
  const button = element("button", `chat__item${active ? " chat__item--active" : ""}`);
  button.type = "button";
  if (active) button.setAttribute("aria-current", "true");
  if (qa) button.dataset.qa = qa;
  const channelMark = mark ? element("span", "avatar avatar--channel", mark) : null;
  if (channelMark) channelMark.setAttribute("aria-hidden", "true");
  button.append(channelMark ?? avatar(label, tone));
  // Two lines: the name (and time), then the badges and the meta line.
  // Each stays on one line with an ellipsis; the full text is the tooltip
  // and stays in the DOM for screen readers and find-in-page.
  const text = element("span", "chat__item-text");
  const top = element("span", "chat__item-top");
  const name = element("span", "chat__item-name", label);
  name.title = label;
  top.append(name);
  if (time) top.append(element("time", "chat__item-time", shortTime(time)));
  const line = element("span", "chat__item-line");
  if (badges.length) {
    const marks = element("span", "chat__item-badges");
    for (const extra of badges) {
      extra.title ||= extra.textContent;
      marks.append(extra);
    }
    line.append(marks);
  }
  const meta = element("span", "chat__item-sub", sub);
  meta.title = sub;
  line.append(meta);
  text.append(top, line);
  button.append(text);
  button.addEventListener("click", onClick);
  item.append(button);
  return item;
}

function shortTime(seconds) {
  const when = new Date(seconds * 1000);
  return when.toDateString() === new Date().toDateString()
    ? when.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })
    : when.toLocaleDateString([], { month: "short", day: "numeric" });
}

function channelMembers(project) {
  return sessions.filter((s) => s.project === project);
}

// A party's project: a live session's own, else the one in its label "name (project)".
function projectOf(address, known) {
  const party = known.get(address);
  if (party?.session) return party.session.project;
  const match = party?.label.match(/\(([^)]+)\)( on .+)?$/);
  return match ? match[1] : "other";
}

function list(items) {
  const ul = element("ul", "chat__list");
  for (const item of items) ul.append(item);
  return ul;
}

// The laptop (peer) a party is on: a live session's host or this laptop,
// else the "on <host>" of its label.
function peerOf(address, known) {
  const party = known.get(address);
  if (party?.session) return party.session.host ?? selfName;
  const match = party?.label.match(/ on (.+)$/);
  return match ? match[1] : selfName;
}

// A session waiting for its user in its own terminal (REQ-042). The label is
// the bridge's short text, shown as text only; this page never answers it.
function askingBadge(session, long = false) {
  const label = session?.waiting_for;
  if (!label) return null;
  const mark = badge(long ? `Waiting for your answer: ${label}` : `Needs you: ${label}`, "asking");
  mark.dataset.qa = "asking";
  return mark;
}

function sessionBadges(address, known, { localPeer = true, long = false } = {}) {
  const party = known.get(address);
  const peer = peerOf(address, known);
  const out = localPeer || peer !== selfName ? [badge(peer, "peer")] : [];
  const asking = askingBadge(party?.session, long);
  if (asking) out.unshift(asking);
  // REQ-049 P-2: away for a restart, not ended.
  if (party?.session?.status === "restarting") out.unshift(badge("restarting", "restarting"));
  else if (party?.session?.status === "did not come back") out.unshift(badge("did not come back", "lost"));
  const name = party?.session?.name;
  const role = name && roleBook.assignments[name];
  if (role) out.push(badge(role, "role"));
  const waiting = waitingBy[address]?.count;
  if (waiting) out.push(badge(`${waiting} waiting`, "waiting"));
  return out;
}

// Sessions in the open conversation that wait for their user (REQ-042): the
// header badge says what for, this line says where to answer.
function renderAsking(known) {
  const box = $("thread-asking");
  const waiting = selected?.kind === "dm" ? [known.get(selected.address)?.session].filter((s) => s?.waiting_for)
    : selected?.kind === "channel" ? channelMembers(selected.project).filter((s) => s.waiting_for)
    : [];
  const key = JSON.stringify([selected?.kind, waiting.map((s) => [s.session_id, s.waiting_for, s.host])]);
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  // A live region (role="status"): emptied, never hidden, so a session that
  // starts waiting is announced, with its name and label.
  const where = (s) => (s.host ? ` on ${s.host}` : "");
  const marks = selected?.kind === "channel"
    ? waiting.map((s) => {
      const mark = badge(`${s.name} is waiting for your answer: ${s.waiting_for}`, "asking");
      mark.dataset.qa = `asking:${s.name}`;
      return mark;
    })
    : [];
  const hint = !waiting.length ? ""
    : selected?.kind === "channel"
    ? `Answer each in its own terminal${waiting.some((s) => s.host) ? ` (${waiting.filter((s) => s.host).map((s) => `${s.name}${where(s)}`).join(", ")})` : ""}. This page cannot answer them; posts are read after you answer.`
    : `${waiting[0].name} is waiting for your answer: ${waiting[0].waiting_for}. Answer it in the session's own terminal${where(waiting[0])}. This page cannot answer it; messages you send are read after you answer.`;
  box.replaceChildren(...marks, ...(hint ? [element("p", "asking__hint", hint)] : []));
}

// What waits for each session (REQ-032): unsent in the bridge, or unread in Codex's queue.
let waitingBy = {};
let waitingBusy = false;

async function refreshWaiting() {
  if (waitingBusy || $("tab-chats").hidden) return;
  waitingBusy = true;
  try {
    const next = (await call({ method: "waiting" })).waiting;
    if (JSON.stringify(next) !== JSON.stringify(waitingBy)) {
      waitingBy = next;
      shownSidebar = "";
      shownThread = "";
      renderChat();
    }
  } catch (error) {
    showError(error);
  } finally {
    waitingBusy = false;
  }
}

async function removeWaiting(sessionId, item) {
  if (!confirm("Remove this message? It will not be delivered.")) return;
  try {
    const request = { method: "remove_waiting", session_id: sessionId, message_id: item.message_id };
    if (item.queued_id) request.queued_id = item.queued_id;
    waitingBy = (await call(request)).waiting;
    $("thread-waiting").dataset.key = "";
    shownSidebar = "";
    shownThread = "";
    renderChat();
    showError(null);
  } catch (error) {
    showError(error);
  }
}

function waitingLine(name, view) {
  const oldest = new Date(view.items[0].created_at * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const inCodex = view.items.some((i) => i.place === "codex");
  return `${name} has ${view.count} message${view.count === 1 ? "" : "s"} waiting unread (oldest ${oldest}${inCodex ? ", in Codex's queue" : ", not handed over yet"})`;
}

function renderWaiting(known) {
  const address = selected?.kind === "dm" ? selected.address : null;
  const view = address ? waitingBy[address] : null;
  const box = $("thread-waiting");
  box.hidden = !view;
  const warning = $("composer-warning");
  if (view) {
    const name = known.get(address)?.session?.name ?? "This session";
    const key = JSON.stringify(view);
    if (box.dataset.key !== key) {
      box.dataset.key = key;
      $("thread-waiting-summary").textContent = waitingLine(name, view);
      $("thread-waiting-items").replaceChildren(...view.items.map((item) => {
        const li = element("li", "waiting__item");
        if (item.message_id) li.dataset.qa = `waiting:${item.message_id}`;
        const when = new Date(item.created_at * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
        li.append(element("time", "waiting__time", when), element("span", "waiting__place", item.place === "codex" ? "Codex queue" : "bridge"), element("span", "waiting__text", item.preview));
        // A bridge message can be taken back before it is read.
        if (item.message_id) {
          const remove = element("button", "button button--danger waiting__remove", "Remove");
          remove.type = "button";
          remove.dataset.qa = "waiting-remove";
          remove.addEventListener("click", () => removeWaiting(address, item));
          li.append(remove);
        }
        return li;
      }));
    }
    warning.textContent = `${waitingLine(name, view)}. Your message queues behind them.`;
    warning.hidden = false;
    return;
  }
  if (selected?.kind === "channel") {
    const busy = channelMembers(selected.project)
      .map((m) => [m.name, waitingBy[m.session_id]])
      .filter(([, v]) => v);
    warning.hidden = busy.length === 0;
    warning.textContent = busy.length ? `Waiting unread: ${busy.map(([n, v]) => `${n} ${v.count}`).join(", ")}. New posts queue behind them.` : "";
    return;
  }
  warning.hidden = true;
}

function renderPeerFilter(peers) {
  const select = $("peer-filter");
  const key = peers.join("|");
  if (select.dataset.key === key) return;
  select.dataset.key = key;
  const current = select.value;
  select.replaceChildren(new Option("All", ""), ...peers.map((p) => new Option(p === selfName ? `${p} (this laptop)` : p, p)));
  select.value = peers.includes(current) ? current : "";
}

function renderSidebar() {
  const { dms, agents, channels } = conversations();
  const known = parties();
  const groupBy = $("group-by").value;
  const peerFilter = $("peer-filter").value;
  const sortBy = $("sort-by").value;
  const key = JSON.stringify([[...dms].map(([a, e]) => [a, e.last]), agents.map((a) => [a.key, a.last]), channels.map((c) => [c.project, c.last]), sessions.map((s) => [s.session_id, s.status, s.waiting_for]), unavailable, selected, groupBy, peerFilter, sortBy, roleBook.assignments, selfName]);
  if (key === shownSidebar) return;
  shownSidebar = key;
  $("sessions-note").hidden = unavailable.length === 0;
  $("sessions-note").textContent = `Not answering: ${unavailable.join(", ")}`;

  // Sessions you can write to: live ones and past conversations.
  const people = new Map();
  for (const session of sessions) people.set(session.session_id, dms.get(session.session_id)?.last ?? 0);
  for (const [other, entry] of dms) people.set(other, Math.max(people.get(other) ?? 0, entry.last));
  const peers = [...new Set([selfName, ...[...people.keys()].map((a) => peerOf(a, known))])].sort((a, b) => (a === selfName ? -1 : b === selfName ? 1 : a.localeCompare(b)));
  renderPeerFilter(peers);
  const rows = [...people].map(([address, last]) => ({ address, last, peer: peerOf(address, known), project: projectOf(address, known) }))
    .filter((row) => !peerFilter || row.peer === peerFilter);
  const label = (address) => known.get(address)?.label ?? address;
  const order = (a, b) => (sortBy === "name" ? label(a.address).localeCompare(label(b.address)) : b.last - a.last || label(a.address).localeCompare(label(b.address)));
  const personItem = (row) => {
    const party = known.get(row.address) ?? { label: row.address, live: false };
    const sub = party.session ? [party.session.project, party.session.agent, party.session.status].join(" - ") : "not live";
    const active = selected?.kind === "dm" && selected.address === row.address;
    return sidebarItem(party.label, sub, row.address, active, () => select({ kind: "dm", address: row.address }), row.last || null, null, sessionBadges(row.address, known, { localPeer: false }), `chat:${row.address}`);
  };
  const channelItem = (channel) => {
    const live = channelMembers(channel.project).length;
    const active = selected?.kind === "channel" && selected.project === channel.project;
    const def = channelSettings[channel.project]?.default_recipient;
    const sub = `${live} live session${live === 1 ? "" : "s"}${def ? `, default @${def}` : ""}`;
    return sidebarItem(`#${channel.project}`, sub, `#${channel.project}`, active, () => select({ kind: "channel", project: channel.project }), channel.last || null, "#", [], `channel:${channel.project}`);
  };

  const container = $("projects");
  container.replaceChildren();
  $("dm-empty").hidden = rows.length > 0 || channels.length > 0;
  if (groupBy === "peer") {
    // Channels span laptops; then each laptop's sessions.
    const sortedChannels = channels.slice().sort((a, b) => (sortBy === "name" ? a.project.localeCompare(b.project) : b.last - a.last || a.project.localeCompare(b.project)));
    if (sortedChannels.length) {
      container.append(element("h2", "chat__heading", "Channels"), list(sortedChannels.map(channelItem)));
    }
    for (const peer of peers.filter((p) => !peerFilter || p === peerFilter)) {
      const members = rows.filter((row) => row.peer === peer).sort(order);
      if (!members.length) continue;
      container.append(element("h2", "chat__heading", peer === selfName ? `${peer} (this laptop)` : peer), list(members.map(personItem)));
    }
  } else {
    const projects = new Map();
    for (const channel of channels) projects.set(channel.project, { name: channel.project, channel, people: [], last: channel.last });
    for (const row of rows) {
      if (!projects.has(row.project)) projects.set(row.project, { name: row.project, channel: null, people: [], last: 0 });
      const entry = projects.get(row.project);
      entry.people.push(row);
      entry.last = Math.max(entry.last, row.last);
    }
    const ordered = [...projects.values()].sort((a, b) => (sortBy === "name" ? a.name.localeCompare(b.name) : b.last - a.last || a.name.localeCompare(b.name)));
    for (const entry of ordered) {
      const items = [];
      if (entry.channel) items.push(channelItem(entry.channel));
      items.push(...entry.people.sort(order).map(personItem));
      container.append(element("h2", "chat__heading", entry.name), list(items));
    }
  }

  // Conversations between agents, grouped by the agent that started each.
  const groups = new Map();
  for (const entry of agents) {
    const first = entry.messages.slice().sort((a, b) => a.created_at - b.created_at)[0];
    const source = address(first.sender);
    if (peerFilter && !entry.members.some((m) => peerOf(m, known) === peerFilter)) continue;
    if (!groups.has(source)) groups.set(source, { source, label: first.sender_label, entries: [], last: 0 });
    const group = groups.get(source);
    group.entries.push(entry);
    group.last = Math.max(group.last, entry.last);
  }
  const agentGroups = $("agent-groups");
  agentGroups.replaceChildren();
  $("agents-heading").hidden = groups.size === 0;
  for (const group of [...groups.values()].sort((a, b) => b.last - a.last)) {
    agentGroups.append(element("h3", "chat__group", `from ${group.label}`));
    const items = group.entries.map((entry) => {
      const other = entry.members.find((m) => m !== group.source) ?? group.source;
      const active = selected?.kind === "pair" && selected.key === entry.key;
      return sidebarItem(`to ${label(other)}`, `${entry.messages.length} message${entry.messages.length === 1 ? "" : "s"}`, other, active, () => select({ kind: "pair", key: entry.key }), entry.last, null, [], `pair:${entry.key}`);
    });
    agentGroups.append(list(items));
  }
}

function select(next) {
  kickoffNext = false;
  selected = next;
  shownThread = "";
  renderSidebar();
  renderThread();
  if (next.kind !== "pair") $("composer-text").focus();
}

function dayLabel(when) {
  const today = new Date();
  const yesterday = new Date(today.getTime() - 86400000);
  if (when.toDateString() === today.toDateString()) return "Today";
  if (when.toDateString() === yesterday.toDateString()) return "Yesterday";
  return when.toLocaleDateString([], { weekday: "long", month: "long", day: "numeric" });
}

function renderThread() {
  const { user, dms, agents, channels } = conversations();
  const known = parties();
  let entry = null;
  let title = "Pick a session to start a conversation";
  let subtitle = "";
  if (selected?.kind === "dm") {
    entry = dms.get(selected.address) ?? null;
    const party = known.get(selected.address);
    title = party?.label ?? selected.address;
    subtitle = party?.session ? sessionLine(party.session) : "Not live: messages wait until it returns";
  } else if (selected?.kind === "channel") {
    entry = channels.find((c) => c.project === selected.project) ?? null;
    title = `#${selected.project}`;
    const members = channelMembers(selected.project);
    subtitle = members.length
      ? members.map((m) => (m.host ? `${m.name} on ${m.host}` : m.name)).join(", ")
      : "No live sessions; posts need someone to mention";
  } else if (selected?.kind === "pair") {
    entry = agents.find((a) => a.key === selected.key) ?? null;
    title = entry ? entry.members.map((m) => known.get(m)?.label ?? m).join(" / ") : "Conversation";
    subtitle = "Between agents; read only";
  }
  const messages = groupPosts((entry?.messages ?? []).slice().sort(chronological));
  const asking = selected?.kind === "dm" ? known.get(selected.address)?.session?.waiting_for : null;
  const key = JSON.stringify([selected, title, subtitle, asking, messages.map((m) => [m.message_id, m.message, m.attachments, m.deliveries.map((d) => [d.delivery, d.version, d.edited, d.change])]), msgEdit && [msgEdit.key, msgEdit.problem], confirmingDelete, changeNote]);
  $("composer").hidden = !selected || selected.kind === "pair";
  const def = selected?.kind === "channel" ? channelSettings[selected.project]?.default_recipient : null;
  $("composer-text").placeholder = selected?.kind === "channel"
    ? (def ? `Message ${title}: goes to @${def} unless you mention someone` : `Message ${title}: mention @channel or @name`)
    : selected?.kind === "dm" ? `Message ${title}` : "";
  renderDefault();
  renderMentions();
  renderSessionActions(known);
  // REQ-051: the Image button follows the conversation (attach.js).
  syncAttachControls();
  renderWaiting(known);
  renderAsking(known);
  if (key === shownThread) return;
  shownThread = key;
  const switched = JSON.stringify(selected) !== shownSelection;
  shownSelection = JSON.stringify(selected);

  $("thread-title").textContent = title;
  $("thread-subtitle").textContent = subtitle;
  $("thread-badges").replaceChildren(...(selected?.kind === "dm" ? sessionBadges(selected.address, known, { localPeer: false, long: true }) : []));
  const thread = $("thread");
  const atBottom = thread.scrollHeight - thread.scrollTop - thread.clientHeight < 40;
  thread.replaceChildren();
  if (selected && messages.length === 0) {
    const start = { dm: `This is the start of your conversation with ${title}.`, channel: `This is the start of ${title}. Mention @channel to reach every session, or @name for one.`, pair: "No messages." };
    thread.append(element("li", "thread__empty", start[selected.kind]));
  }
  let previous = null;
  let day = "";
  for (const message of messages) {
    const when = new Date(message.created_at * 1000);
    const label = dayLabel(when);
    if (label !== day) {
      day = label;
      thread.append(element("li", "thread__day", label));
      previous = null;
    }
    const from = address(message.sender);
    const fromYou = from === user || mine(message);
    const continued = previous && previous.from === from && message.created_at - previous.at < 300;
    const item = element("li", `msg${continued ? " msg--continued" : ""}`);
    item.append(continued ? element("span", "msg__gutter", when.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })) : avatar(message.sender_label, fromYou ? "you" : from));
    const content = element("div", "msg__content");
    const head = element("div", "msg__head");
    if (!continued) {
      head.append(element("span", "msg__name", fromYou ? "you" : message.sender_label));
      if (!fromYou && message.sender.provider !== "user") head.append(...sessionBadges(from, known));
      head.append(element("time", "msg__time", when.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })));
    }
    if (message.scheduled) head.append(element("span", "msg__tag", "scheduled"));
    const multiple = message.deliveries.length > 1 || selected?.kind !== "dm";
    if (selected?.kind === "pair" && !continued) head.append(element("span", "msg__to", `to ${message.recipient_label}`));
    for (const delivery of message.deliveries) {
      const name = delivery.delivery.state === "paused" ? "paused while you edit" : delivery.delivery.state;
      const state = name + (delivery.delivery.host ? ` to ${delivery.delivery.host}` : "");
      const text = multiple && fromYou ? `${delivery.label}: ${state}` : state;
      const badge = element("span", `state state--${tones[delivery.delivery.state] ?? "muted"} msg__state`, text);
      if (delivery.delivery.reason) badge.title = delivery.delivery.reason;
      // REQ-032 A-1 C-3: for Codex, delivered means taken from its queue.
      else if (delivery.codex && delivery.delivery.state === "delivered") badge.title = "taken from the session's queue, not proof of reading";
      head.append(badge);
    }
    // REQ-046: the user's own messages can be edited or deleted while
    // waiting; "edited" and "removed by you" say what became of them.
    const removed = fromYou && message.deliveries.every((d) => isRemoved(d.delivery));
    if (fromYou && message.deliveries.some((d) => d.edited)) head.append(element("span", "msg__tag", "edited"));
    if (removed) head.append(element("span", "msg__tag msg__tag--removed", "removed by you"));
    const key = messageKey(message);
    item.dataset.message = key;
    if (fromYou && msgEdit?.key === key) {
      content.append(head, editorFor(message));
    } else {
      const body = blockNodes(message.blocks, element("div", `msg__body md${removed ? " msg__body--removed" : ""}`));
      content.append(head, body);
      // REQ-019: failure details must also be readable without hovering a badge.
      for (const { delivery, label } of message.deliveries) {
        if ((delivery.state === "refused" || delivery.state === "uncertain") && delivery.reason) {
          const reason = multiple ? `${label}: ${delivery.reason}` : delivery.reason;
          content.append(element("p", "msg__delivery-reason", reason));
        }
      }
      // REQ-051: the images, after the text (attach.js).
      if (message.attachments?.length) content.append(messageImages(message.attachments));
      if (fromYou && !removed) {
        const actions = messageActions(message, key);
        if (actions) content.append(actions);
      }
    }
    if (changeNote?.key === key) content.append(element("p", "msg__change-note", changeNote.text));
    item.append(content);
    thread.append(item);
    previous = { from, at: message.created_at };
  }
  if (atBottom || switched) thread.scrollTop = thread.scrollHeight;
}

// Edit and delete the user's own waiting messages (REQ-046). A message on
// the page is one or more copies (a channel post reaches several sessions);
// a change is sent for every copy that allows it, and the reply says what
// became of each.
let msgEdit = null; // { key, text, items: [{ message_id, version }] }
let confirmingDelete = null; // a message key
let changeNote = null; // { key, text }

function messageKey(message) {
  return message.deliveries.map((d) => d.message_id).sort().join(",");
}
function isRemoved(delivery) {
  return delivery.state === "refused" && /removed by the user/i.test(delivery.reason ?? "");
}
function changeItems(message, what) {
  return message.deliveries.filter((d) => d.change?.[what]).map((d) => ({ message_id: d.message_id, version: d.version }));
}

// Edit and Delete where a copy allows them; otherwise why not, as text.
function messageActions(message, key) {
  const copies = message.deliveries.filter((d) => d.change);
  if (!copies.length) return null;
  const bar = element("div", "msg__actions-bar");
  bar.dataset.qa = "msg-actions";
  const canEdit = copies.some((d) => d.change.edit);
  const canDelete = copies.some((d) => d.change.delete);
  if (confirmingDelete === key) {
    const ask = element("span", "msg__confirm", "Delete this message? Sessions that have not read it will not get it.");
    ask.setAttribute("role", "alert");
    const yes = element("button", "button button--danger button--small", "Delete");
    yes.type = "button";
    yes.dataset.qa = "msg-delete-confirm";
    yes.addEventListener("click", () => changeMessage(message, "delete"));
    const no = element("button", "button button--quiet button--small", "Keep it");
    no.type = "button";
    no.addEventListener("click", () => {
      confirmingDelete = null;
      shownThread = "";
      renderChat();
    });
    bar.append(ask, yes, no);
    queueMicrotask(() => yes.focus());
    return bar;
  }
  if (canEdit) {
    const edit = element("button", "button button--quiet button--small", "Edit");
    edit.type = "button";
    edit.dataset.qa = "msg-edit";
    edit.addEventListener("click", () => openEdit(message, key));
    bar.append(edit);
  }
  if (canDelete) {
    const del = element("button", "button button--quiet button--small", "Delete");
    del.type = "button";
    del.dataset.qa = "msg-delete";
    del.addEventListener("click", () => {
      confirmingDelete = key;
      shownThread = "";
      renderChat();
    });
    bar.append(del);
  }
  // Copies that cannot change say why (the table in REQ-046).
  const reasons = [...new Set(copies.filter((d) => !d.change.edit && !d.change.delete).map((d) => (message.deliveries.length > 1 ? `${d.label}: ` : "") + (d.change.reason ?? "cannot change")))];
  if (reasons.length) {
    const why = element("span", "msg__why", (canEdit || canDelete ? "Not changeable: " : "") + reasons.join("; "));
    why.dataset.qa = "msg-why";
    bar.append(why);
  }
  return bar;
}

function editorFor(message) {
  const form = element("form", "msg__editor");
  form.dataset.qa = "msg-editor";
  const label = element("label", "visually-hidden", "Edit your message");
  const area = document.createElement("textarea");
  area.id = "msg-edit-text";
  label.htmlFor = area.id;
  area.rows = Math.min(10, Math.max(2, msgEdit.text.split("\n").length));
  area.value = msgEdit.text;
  area.dataset.qa = "msg-edit-text";
  area.addEventListener("input", () => { msgEdit.text = area.value; });
  area.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      event.preventDefault();
      cancelEdit(message);
    } else if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      form.requestSubmit();
    }
  });
  const note = element("p", "msg__edit-note", "Paused while you edit: it is not delivered until you save or cancel.");
  note.dataset.qa = "msg-edit-paused";
  const problem = element("p", "field__problem", msgEdit.problem ?? "");
  problem.setAttribute("role", "status");
  problem.dataset.qa = "msg-edit-problem";
  const save = element("button", "button button--small", "Save");
  save.type = "submit";
  save.dataset.qa = "msg-edit-save";
  const cancel = element("button", "button button--quiet button--small", "Cancel");
  cancel.type = "button";
  cancel.dataset.qa = "msg-edit-cancel";
  cancel.addEventListener("click", () => cancelEdit(message));
  const actions = element("div", "msg__editor-actions");
  actions.append(save, cancel);
  form.append(label, area, note, problem, actions);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    saveEdit(message);
  });
  // A redraw while typing keeps the focus and the caret (the old area is
  // still in the page here).
  const old = document.getElementById("msg-edit-text");
  const caret = old && document.activeElement === old ? [old.selectionStart, old.selectionEnd] : null;
  queueMicrotask(() => {
    if (caret) {
      area.focus();
      area.setSelectionRange(...caret);
    } else if (msgEdit?.focus) {
      area.focus();
      area.setSelectionRange(area.value.length, area.value.length);
      msgEdit.focus = false;
    }
  });
  return form;
}

// What the reply says about each copy: the ones that did not change, and why.
function unchangedCopies(message, copies) {
  const label = (id) => message.deliveries.find((d) => d.message_id === id)?.label ?? id;
  return copies.filter((c) => !c.view).map((c) => `${label(c.message_id)}: ${c.reason ?? "not changed"}`);
}

async function changeCall(op, items, text) {
  const body = { method: "edit_messages", op, items };
  if (text !== undefined) body.text = text;
  return (await call(body)).copies ?? [];
}

async function openEdit(message, key) {
  const items = changeItems(message, "edit");
  try {
    const copies = await changeCall("open", items);
    const opened = copies.filter((c) => c.view);
    if (!opened.length) {
      changeNote = { key, text: `Not editable: ${unchangedCopies(message, copies).join("; ")}` };
    } else {
      msgEdit = { key, text: message.message, items: opened.map((c) => ({ message_id: c.message_id, version: c.view.version })), focus: true };
      const left = unchangedCopies(message, copies);
      changeNote = left.length ? { key, text: `Only some copies are paused. ${left.join("; ")}` } : null;
    }
  } catch (error) {
    changeNote = { key, text: error.message };
  }
  shownThread = "";
  await refresh();
}

// Versions as the latest messages show them (after a 409 or a refresh).
function currentItems(items) {
  const byId = new Map((mail?.messages ?? []).map((m) => [m.message_id, m]));
  return items.map((i) => ({ message_id: i.message_id, version: byId.get(i.message_id)?.version ?? i.version }));
}

async function saveEdit(message) {
  if (!msgEdit) return;
  const text = msgEdit.text;
  if (!text.trim()) {
    msgEdit.problem = "A message needs some text; to remove it, cancel and delete it.";
    shownThread = "";
    renderChat();
    return;
  }
  try {
    const copies = await changeCall("save", msgEdit.items, text);
    const left = unchangedCopies(message, copies);
    changeNote = left.length ? { key: msgEdit.key, text: `Saved, except: ${left.join("; ")}` } : null;
    msgEdit = null;
  } catch (error) {
    if (error.status === 409) {
      // Changed meanwhile (AC-12): keep the text, read the message again.
      msgEdit.problem = "This message changed since you opened it; it was read again. Check it and save again.";
      await refresh();
      if (msgEdit) msgEdit.items = currentItems(msgEdit.items);
    } else {
      msgEdit.problem = error.message;
    }
  }
  shownThread = "";
  await refresh();
}

async function cancelEdit(message) {
  if (!msgEdit) return;
  const { key, items } = msgEdit;
  try {
    await changeCall("cancel", currentItems(items));
    msgEdit = null;
    changeNote = null;
  } catch (error) {
    msgEdit.problem = error.message;
  }
  shownThread = "";
  await refresh();
  document.querySelector(`[data-message="${CSS.escape(key)}"] [data-qa="msg-edit"]`)?.focus();
}

async function changeMessage(message, op) {
  const key = messageKey(message);
  confirmingDelete = null;
  try {
    const copies = await changeCall(op, changeItems(message, "delete"));
    const left = unchangedCopies(message, copies);
    changeNote = left.length ? { key, text: `Removed, except: ${left.join("; ")}` } : null;
  } catch (error) {
    changeNote = { key, text: error.status === 409 ? "This message changed since it was shown; it was read again. Try again." : error.message };
  }
  shownThread = "";
  await refresh();
}

// The bridge labels every address of this laptop's user (direct and channel) "you".
function mine(message) {
  return message.sender_label === "you";
}

// Oldest first (REQ-019). Timestamps are whole seconds: within one, the
// user's own messages (a user address as sender) come first, then the
// bridge's first-seen order `seq`.
function chronological(a, b) {
  const user = (m) => Number(m.sender.provider === "user");
  return a.created_at - b.created_at || user(b) - user(a) || (a.seq ?? 0) - (b.seq ?? 0);
}

// One channel post reaches several sessions as several messages; show it once.
function groupPosts(messages) {
  const out = [];
  const posts = new Map();
  for (const m of messages) {
    // Each copy keeps what a change needs (REQ-046): its id, version and
    // whether it can change.
    const delivery = { label: m.recipient_label, delivery: m.delivery, codex: m.recipient.provider === "codex", message_id: m.message_id, version: m.version, change: m.change, edited: !!m.edited };
    const key = m.channel ? `${address(m.sender)}|${m.message}` : null;
    const post = key ? posts.get(key) : null;
    if (post && m.created_at - post.created_at <= 5) {
      post.deliveries.push(delivery);
      continue;
    }
    const item = { ...m, deliveries: [delivery] };
    out.push(item);
    if (key) posts.set(key, item);
  }
  return out;
}

// Starting and closing sessions (REQ-028), and the kickoff template.
const KICKOFF = "Kick off: report the status of your issues, then a table of your queued work in priority order.";
const REBALANCE = "Rebalance: using the team table below, rebalance the work across the team (owner, scope and dependencies of each task), send each session its updated assignment, and report the new assignment table (session, role, task, status).";
let spawnSettings = { short_names: {}, terminal: "terminal", claude: { approvals: "ask", flags: "" }, codex: { approvals: "ask", flags: "", remote: true }, preview: {} };

function renderSessionActions(known) {
  const project = selected?.kind === "channel" ? selected.project : null;
  const party = selected?.kind === "dm" ? known.get(selected.address) : null;
  const local = party?.session && !party.session.host && party.session.agent !== "user";
  $("spawn-open").hidden = !project;
  if (!project) $("spawn-form").hidden = true;
  // REQ-057: nothing closes the session that holds root. holdsRoot, like
  // setRestartButton, comes from restart.js, loaded after this file: both
  // are deferred, and renders start on DOMContentLoaded, after both ran.
  $("close-session").hidden = !local || holdsRoot(party.session);
  // REQ-049: offered from the session's view (restart.js).
  setRestartButton($("restart-session"), local ? party.session : null, () => $("composer-hint"));
  const chat = selected?.kind === "dm" || selected?.kind === "channel";
  $("composer-kickoff").hidden = !chat;
  $("composer-rebalance").hidden = !chat;
  // A live session with a role can be sent its instructions again.
  $("send-role").hidden = !(party?.session && roleBook.assignments[party.session.name]);
  if (!$("spawn-form").hidden) renderSpawnPreview();
}

// Each agent's effort values, as the bridge checks them (REQ-045,
// src/spawn/choice.rs); a refused one comes back with the list.
const EFFORTS = {
  claude: ["low", "medium", "high", "xhigh", "max"],
  codex: ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra", "persistent"],
};
const AGENT_NAMES = { claude: "Claude", codex: "Codex" };

// An effort select for `agent`: the default (labelled) first, then the
// agent's values; a pick the agent also has is kept.
function effortOptions(select, agent, defaultLabel) {
  const pick = select.value;
  select.replaceChildren(new Option(defaultLabel, ""), ...EFFORTS[agent].map((e) => new Option(e, e)));
  select.value = EFFORTS[agent].includes(pick) ? pick : "";
}

// A start form's agent, model and effort (REQ-045): the role's defaults are
// preselected and named "role default", else "agent default", in the option
// text and placeholder; `command` shows what the bridge would run. Returns
// `sync(roleChanged)`, which refills them for the current role.
function describeHeadroom(reading) {
  if (!reading) return "Resources unavailable.";
  if (reading.unknown) return `Headroom unknown: ${reading.unknown}`;
  const cpu = reading.load == null ? `CPU ${reading.cpu_percent}% over ${reading.window_secs}s` : `Load ${reading.load.toFixed(2)} on ${reading.cores} cores`;
  const values = `${cpu}; memory ${(reading.memory_available / 1024 ** 3).toFixed(2)} GiB available; disk ${(reading.disk_free / 1024 ** 3).toFixed(2)} GiB free (${reading.disk_path}).`;
  return reading.passes ? values : `${values} Observation only; a future check would refuse: ${reading.shortfalls.join("; ")}`;
}

function startChoice({ role, agent, model, effort, command, observation, hint, problem, project }) {
  let timer = null;
  let asked = 0;
  const preview = () => {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      const ask = ++asked;
      if (!role.value) {
        command.textContent = "";
        observation.textContent = "";
        return;
      }
      try {
        const reply = await call({ method: "spawn_preview", role: role.value, project: project(), agent: agent.value, model: model.value.trim() || null, effort: effort.value || null });
        if (ask !== asked) return;
        command.textContent = reply.command;
        observation.textContent = describeHeadroom(reply.headroom);
        problem.textContent = "";
        model.removeAttribute("aria-invalid");
      } catch (error) {
        if (ask !== asked) return;
        // The reason, said once (role=status); the command line stays quiet.
        command.textContent = "";
        observation.textContent = "";
        problem.textContent = error.message;
        if (/model/i.test(error.message)) model.setAttribute("aria-invalid", "true");
      }
    }, 250);
  };
  const sync = (roleChanged) => {
    const defaults = roleBook.defaults?.[role.value] ?? {};
    if (roleChanged && defaults.agent) agent.value = defaults.agent;
    for (const option of agent.options) {
      option.textContent = `${AGENT_NAMES[option.value]}${option.value === defaults.agent ? " (role default)" : ""}`;
    }
    const own = defaults[agent.value] ?? {};
    model.placeholder = own.model ? `${own.model} (role default)` : "agent default";
    // Kept in view while typing, unlike the placeholder.
    hint.textContent = own.model ? `Role default: ${own.model}` : "Agent default";
    effortOptions(effort, agent.value, own.effort ? `${own.effort} (role default)` : "agent default");
    preview();
  };
  role.addEventListener("change", () => {
    model.value = "";
    effort.value = "";
    sync(true);
  });
  agent.addEventListener("change", () => {
    // A model name means nothing to the other agent.
    model.value = "";
    sync(false);
  });
  model.addEventListener("input", preview);
  effort.addEventListener("change", preview);
  return { sync, preview };
}
let channelChoice = null;

function shortName(project) {
  const own = spawnSettings.short_names[project];
  if (own) return own;
  const cleaned = project.replace(/[^A-Za-z0-9._-]/g, "-").replace(/^[-._]+|[-._]+$/g, "").slice(0, 32);
  return cleaned || "project";
}

function renderSpawnPreview() {
  const project = selected?.project;
  const role = $("spawn-role").value;
  if (!project || !role) {
    $("spawn-preview").textContent = "Add a role on the Roles tab first.";
    return;
  }
  const short = $("spawn-short").value.trim() || shortName(project);
  const taken = new Set(sessions.filter((s) => s.project === project).map((s) => s.name.toLowerCase()));
  let n = 1;
  while (taken.has(`${short}-${role}-${n}`.toLowerCase())) n += 1;
  $("spawn-preview").textContent = `Opens ${short}-${role}-${n} in a terminal on this laptop, in the directory of #${project}, with the ${role} instructions (and yours, if any) as its first prompt. It runs as set on the Run tab.`;
}

async function openSpawnForm() {
  try {
    spawnSettings = await call({ method: "spawn_settings" });
  } catch (error) {
    showError(error);
  }
  const roleSelect = $("spawn-role");
  const pick = roleSelect.value;
  roleSelect.replaceChildren(...roleBook.roles.map((r) => new Option(r.name, r.name)));
  const kept = [...roleSelect.options].some((o) => o.value === pick);
  if (kept) roleSelect.value = pick;
  $("spawn-short").value = shortName(selected.project);
  $("spawn-form").hidden = false;
  channelChoice.sync(!kept);
  renderSpawnPreview();
}

async function startSession(event) {
  event.preventDefault();
  const project = selected?.project;
  if (!project) return;
  try {
    const short = $("spawn-short").value.trim();
    if (short !== shortName(project)) {
      spawnSettings = await call({ method: "save_spawn_settings", project, short_name: short || null });
    }
    const note = $("spawn-note").value.trim();
    const reply = await call({ method: "spawn", project, agent: $("spawn-agent").value, role: $("spawn-role").value, model: $("spawn-model").value.trim() || null, effort: $("spawn-effort").value || null, note: note || null });
    $("spawn-form").hidden = true;
    $("spawn-note").value = "";
    $("spawn-model").value = "";
    $("composer-hint").textContent = `Starting ${reply.name} (${startedWith(reply)}); it appears here once it is running.`;
    showError(null);
    refreshRoles();
  } catch (error) {
    showError(error);
  }
}

async function closeSession() {
  const party = parties().get(selected?.address);
  const session = party?.session;
  if (!session) return;
  if (!confirm(session.status === "did not come back" && session.restart?.ok
    ? `Close ${session.name}? Its pending messages will be refused.`
    : `Close ${session.name}? Its process ends; work it has not saved is lost.`)) return;
  try {
    const reply = await call({ method: "close", session_id: session.session_id });
    $("composer-hint").textContent = `Closed ${reply.name}.`;
    showError(null);
    await refreshSessions();
  } catch (error) {
    showError(error);
  }
}

// The Kickoff and Rebalance buttons mark the next send (direct or channel) to
// carry the team table (REQ-031).
let kickoffNext = false;

function insertShortcut(text) {
  kickoffNext = true;
  const input = $("composer-text");
  input.value = input.value.trim() ? `${input.value.trimEnd()}\n\n${text}` : text;
  input.focus();
  input.setSelectionRange(input.value.length, input.value.length);
}

// Sends a session its role's instructions again, after asking (REQ-026).
async function sendRole() {
  const party = parties().get(selected?.address);
  const name = party?.session?.name;
  const role = name && roleBook.assignments[name];
  if (!role) return;
  if (!confirm(`Send the ${role} instructions to ${name} again? They arrive as your message.`)) return;
  try {
    const reply = await call({ method: "assign_role", session_id: party.session.session_id, role });
    afterRoles(reply);
    $("composer-hint").textContent = `Sent the ${role} instructions to ${name}. Your words, never an approval. Cmd+Enter sends.`;
    showError(null);
    shownThread = "";
    await refresh();
  } catch (error) {
    showError(error);
  }
}

// The channel's default recipient: posts without a mention go to it.
function renderDefault() {
  const box = $("default-box");
  const project = selected?.kind === "channel" ? selected.project : null;
  box.hidden = !project;
  if (!project) return;
  const names = channelMembers(project).map((m) => m.name);
  const current = channelSettings[project]?.default_recipient ?? "";
  if (current && !names.includes(current)) names.push(current);
  const key = JSON.stringify([project, names, current]);
  const select = $("default-select");
  if (select.dataset.key === key) return;
  select.dataset.key = key;
  select.replaceChildren(new Option("Automatic: the root session, else mention someone", ""));
  for (const name of names) {
    const live = channelMembers(project).some((m) => m.name === name);
    select.append(new Option(live ? `@${name}` : `@${name} (not live)`, name));
  }
  select.value = current;
}

async function changeDefault() {
  if (selected?.kind !== "channel") return;
  const name = $("default-select").value || null;
  try {
    const reply = await call({ method: "channel_default", project: selected.project, name });
    channelSettings = reply.channels;
    shownSidebar = "";
    shownThread = "";
    renderChat();
    showError(null);
  } catch (error) {
    showError(error);
    $("default-select").dataset.key = "";
    renderDefault();
  }
}

// The channel composer's mention chips, in three labelled groups: everyone,
// roles (REQ-026: @role reaches every live holder) and sessions. Only roles a
// live member holds are offered, and not one a session's own name shadows
// (a session's name wins over a role of the same name).
function mentionGroups(project) {
  const members = channelMembers(project);
  const names = new Set(members.map((m) => m.name.toLowerCase()));
  const holders = new Map();
  for (const member of members) {
    const role = roleBook.assignments[member.name];
    if (!role || names.has(role.toLowerCase())) continue;
    holders.set(role, [...(holders.get(role) ?? []), member.name]);
  }
  const roles = [...holders.keys()].sort();
  return [
    { label: "Everyone", chips: [{ name: "channel", kind: "channel", title: `Reaches every session in #${project} (${members.length})` }] },
    { label: "Roles", chips: roles.map((role) => ({ name: role, kind: "role", title: `Reaches every session with the role ${role}: ${holders.get(role).join(", ")}` })) },
    { label: "Sessions", chips: [...new Set(members.map((m) => m.name))].map((name) => {
      const role = roleBook.assignments[name];
      return { name, kind: "session", title: `Reaches ${name} only${role ? ` (role ${role})` : ""}` };
    }) },
  ].filter((group) => group.chips.length > 0);
}

function renderMentions() {
  const box = $("composer-mentions");
  const project = selected?.kind === "channel" ? selected.project : null;
  const groups = project ? mentionGroups(project) : [];
  const key = JSON.stringify(groups);
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  box.replaceChildren();
  box.hidden = groups.length === 0;
  for (const group of groups) {
    // The visible label names the group (aria-labelledby), so it is read once.
    const wrap = element("span", "mentions__group");
    const label = element("span", "mentions__label", group.label);
    label.id = `mentions-${group.label.toLowerCase()}`;
    wrap.setAttribute("role", "group");
    wrap.setAttribute("aria-labelledby", label.id);
    wrap.append(label);
    for (const { name, kind, title } of group.chips) {
      const chip = element("button", `chip chip--${kind}`, `@${name}`);
      chip.type = "button";
      chip.title = title;
      chip.dataset.qa = `mention:${kind}:${name}`;
      chip.addEventListener("click", () => insertMention(name));
      wrap.append(chip);
    }
    box.append(wrap);
  }
}

function insertMention(name) {
  const input = $("composer-text");
  const at = input.selectionStart ?? input.value.length;
  const before = input.value.slice(0, at);
  // A mention being typed ("@", "@le") is completed, not followed: an "@" the
  // bridge reads as a mention start (not after a letter, digit or "_", as in
  // an address) with name characters after it (REQ-020). A name with spaces
  // is completed from what begins it ("@My Se" for "My Session"); other
  // names keep that word rule.
  const starts = [...before.matchAll(/(?<![\p{L}\p{N}_])@/gu)];
  const last = starts.length ? starts[starts.length - 1].index : -1;
  const typed = last < 0 ? null : before.slice(last + 1).toLowerCase();
  const begins = typed !== null && /\s/.test(typed + name) && name.toLowerCase().startsWith(typed);
  const partial = begins ? { index: last } : /(?<![\p{L}\p{N}_])@[\p{L}\p{N}._-]*$/u.exec(before);
  const from = partial ? partial.index : at;
  // With the caret inside that mention ("@le|ad", "@My Se|ssion"), its rest
  // is replaced too.
  const end = input.selectionEnd ?? at;
  const after = input.value.slice(end);
  let rest = /^[\p{L}\p{N}._-]*/u.exec(after)[0].length;
  if (begins) {
    rest = 0;
    while (rest < after.length && name.toLowerCase().startsWith(typed + after.slice(0, rest + 1).toLowerCase())) rest += 1;
  }
  const to = partial ? end + rest : end;
  const space = /^\s/.test(input.value.slice(to)) ? "" : " ";
  const text = `${!partial && before && !/\s$/.test(before) ? " " : ""}@${name}${space}`;
  input.setRangeText(text, from, to, "end");
  input.focus();
}

function renderChat() {
  // A conversation whose session ended is no longer shown or selected.
  const idle = selected?.kind === "channel" && sessionsLoaded && channelMembers(selected.project).length === 0;
  if (idle || (selected?.kind === "dm" && isEnded(selected.address)) || (selected?.kind === "pair" && selected.key.split("|").some(isEnded))) {
    selected = null;
  }
  if (!selected && sessionsLoaded) {
    // Open your latest conversation, else the most active channel.
    const { dms, channels } = conversations();
    const latest = [...dms.entries()].sort((a, b) => b[1].last - a[1].last)[0];
    if (latest) selected = { kind: "dm", address: latest[0] };
    else if (channels.length) selected = { kind: "channel", project: channels[0].project };
  }
  renderSidebar();
  renderThread();
}

async function refresh() {
  try {
    const [lan, messages, channels] = await Promise.all([call({ method: "lan" }), call({ method: "messages" }), call({ method: "channels" })]);
    channelSettings = channels.channels;
    renderSelf(lan.lan.network);
    renderIncoming(lan.lan.pairing.incoming);
    renderHosts(lan.lan.hosts);
    mail = messages;
    renderChat();
    showError(null);
  } catch (error) {
    showError(error);
  }
}

async function refreshSessions() {
  if (sessionsBusy) return;
  sessionsBusy = true;
  try {
    const reply = await call({ method: "list", sender: null, project: null });
    sessions = reply.sessions;
    sessionsLoaded = true;
    unavailable = reply.unavailable_hosts ?? [];
    renderChat();
    renderSchedules();
    renderRoles();
  } catch (error) {
    showError(error);
  } finally {
    sessionsBusy = false;
  }
}

// A send keeps its client_id until it succeeds, so pressing Send again after
// a lost answer cannot post the same message twice (the bridge answers a
// repeat with the first reply).
let pendingSend = null;
// The key covers everything the request carries, since the bridge refuses a
// reused id with a different body (HTTP 409).
function sendId(text, attachments = []) {
  const key = JSON.stringify([selected, text, kickoffNext, attachments]);
  if (pendingSend?.key !== key) pendingSend = { key, id: crypto.randomUUID() };
  return pendingSend.id;
}

async function sendMessage(event) {
  event.preventDefault();
  if (selected?.kind !== "dm" && selected?.kind !== "channel") return;
  const text = $("composer-text").value;
  // REQ-051: images may go without text; a send waits for their upload.
  const attachments = readyAttachments();
  if (imagesUploading()) {
    $("attach-state").textContent = "Wait until the images are uploaded, then send.";
    return;
  }
  const imageProblem = imagesProblem();
  if (imageProblem) {
    $("attach-state").textContent = imageProblem;
    return;
  }
  if (!text.trim() && !attachments.length) return;
  const images = attachments.length ? { attachments } : {};
  try {
    let sent;
    if (selected.kind === "channel") {
      const reply = await call({ method: "channel_send", project: selected.project, message: text, team_report: kickoffNext, client_id: sendId(text, attachments), ...images });
      sent = `Posted${kickoffNext ? " with the team table" : ""} to ${reply.receipts.length} session${reply.receipts.length === 1 ? "" : "s"}`
        + (reply.failed.length ? `; not reached: ${reply.failed.join("; ")}` : "");
      kickoffNext = false;
    } else {
      const reply = await call({ method: "user_send", session_id: selected.address, message: text, team_report: kickoffNext, client_id: sendId(text, attachments), ...images });
      sent = `Sent${kickoffNext ? " with the team table" : ""}: ${reply.receipt.delivery.state}`;
      kickoffNext = false;
    }
    $("composer-text").value = "";
    pendingSend = null;
    if (attachments.length) clearPendingImages();
    $("composer-hint").textContent = `${sent}. Your words, never an approval. Cmd+Enter sends.`;
    showError(null);
    shownThread = "";
    await refresh();
    $("thread").scrollTop = $("thread").scrollHeight;
  } catch (error) {
    showError(error);
  }
}

// Scheduled messages: the bridge's own crontab lines (REQ-025).
let schedules = { schedules: [], other_lines: [], available: true };
let editingSchedule = null;
let shownSchedules = "";

function describeCron(cron) {
  const every = cron.match(/^\*\/(\d+) \* \* \* \*$/);
  if (every) return `every ${every[1]} minutes`;
  const daily = cron.match(/^(\d+) (\d+) \* \* \*$/);
  if (daily) return `daily at ${daily[2].padStart(2, "0")}:${daily[1].padStart(2, "0")}`;
  const weekdays = cron.match(/^(\d+) (\d+) \* \* 1-5$/);
  if (weekdays) return `weekdays at ${weekdays[2].padStart(2, "0")}:${weekdays[1].padStart(2, "0")}`;
  return { "@hourly": "every hour", "@daily": "every day", "@midnight": "every day", "@weekly": "every week", "@monthly": "every month", "@yearly": "every year", "@annually": "every year", "@reboot": "at login" }[cron] ?? cron;
}

function scheduleTarget(to) {
  if (!to) return "channel default";
  return to.toLowerCase() === "channel" ? "@channel" : `@${to}`;
}

function projectNames() {
  const names = new Set(sessions.map((s) => s.project));
  for (const name of Object.keys(channelSettings)) names.add(name);
  for (const entry of schedules.schedules) names.add(entry.project);
  return [...names].sort();
}

function fillScheduleForm() {
  const project = $("schedule-project");
  const chosen = project.value || editingSchedule?.project || projectNames()[0] || "";
  project.replaceChildren(...projectNames().map((name) => new Option(`#${name}`, name)));
  project.value = chosen;
  const to = $("schedule-to");
  const current = to.value;
  const def = channelSettings[chosen]?.default_recipient;
  to.replaceChildren(new Option(def ? `channel default (@${def})` : "channel default / mentions", ""), new Option("@channel (everyone)", "channel"));
  for (const member of channelMembers(chosen)) to.append(new Option(`@${member.name}`, member.name));
  if ([...to.options].some((o) => o.value === current)) to.value = current;
}

function renderSchedules() {
  const key = JSON.stringify([schedules, sessions.map((s) => [s.project, s.name])]);
  if (key === shownSchedules) return;
  shownSchedules = key;
  $("schedule-form").hidden = !schedules.available;
  $("schedules-note").textContent = !schedules.available
    ? "Scheduling uses crontab, which this system does not have."
    : schedules.problem ? `${schedules.problem}. Schedules are shown read-only.` : "";
  const body = $("schedules-body");
  body.replaceChildren();
  $("schedules").hidden = schedules.schedules.length === 0;
  $("schedules-empty").hidden = schedules.schedules.length > 0;
  for (const entry of schedules.schedules) {
    const row = document.createElement("tr");
    const when = cell(describeCron(entry.cron));
    when.title = entry.cron;
    if (!entry.installed) when.append(element("span", "state state--warn schedule__missing", " not in crontab"));
    const plain = entry.message.replace(/(\*\*|__|`|~~)/g, "").replace(/\s+/g, " ").trim();
    const preview = cell(plain.length > 90 ? `${plain.slice(0, 90)}...` : plain);
    preview.title = entry.message;
    row.append(when, cell(`#${entry.project}`), cell(scheduleTarget(entry.to)), preview);
    // What the last run did (REQ-025): posted, or skipped because the previous post is unread.
    const run = entry.last_run;
    const runText = run ? `${new Date(run.at * 1000).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })}: ${run.summary}` : "not run yet";
    const runCell = run && /skipped|failed/.test(run.summary) ? stateCell(runText, "warn") : cell(runText);
    runCell.classList.add("schedule__run");
    row.append(runCell);
    const actions = document.createElement("td");
    row.dataset.qa = `schedule:${entry.id}`;
    for (const [label, handler, tone, qa] of [["Run now", () => runSchedule(entry), "quiet", "schedule-run"], ["Edit", () => openNavItem("cron", `schedule:${entry.id}`, () => editSchedule(entry)), "quiet", "schedule-edit"], ["Delete", () => deleteSchedule(entry), "danger", "schedule-delete"]]) {
      const button = element("button", `button button--${tone} schedule__action`, label);
      button.type = "button";
      button.dataset.qa = qa;
      button.addEventListener("click", handler);
      actions.append(button);
    }
    row.append(actions);
    body.append(row);
  }
  $("crontab-other").textContent = schedules.other_lines.length ? schedules.other_lines.join("\n") : "(none)";
  fillScheduleForm();
  renderCronNav();
}

async function refreshSchedules() {
  try {
    schedules = await call({ method: "schedules" });
    renderSchedules();
  } catch (error) {
    showError(error);
  }
}

function resetScheduleForm() {
  editingSchedule = null;
  $("schedule-cron").value = "";
  $("schedule-message").value = "";
  $("schedule-team").checked = false;
  $("schedule-save").textContent = "Add schedule";
  $("schedule-cancel").hidden = true;
  $("schedule-form-title").textContent = "New schedule";
  renderScheduleMeans();
}

// The When field's plain reading, under it while typing; a cron line it does
// not know is left to the hint.
function renderScheduleMeans() {
  const cron = $("schedule-cron").value.trim().replace(/\s+/g, " ");
  const means = cron ? describeCron(cron) : "";
  $("schedule-means").textContent = means && means !== cron ? `Means: ${means}` : "";
}

// After a save or cancel hides a form pane, focus goes to the sidebar item now shown.
function focusNav(tab) {
  $(`${tab}-nav`)?.querySelector(".split__item--active")?.focus();
}

function editSchedule(entry) {
  editingSchedule = entry;
  $("schedule-cron").value = entry.cron;
  $("schedule-project").value = entry.project;
  fillScheduleForm();
  $("schedule-to").value = entry.to ?? "";
  $("schedule-message").value = entry.message;
  $("schedule-team").checked = Boolean(entry.team_report);
  $("schedule-save").textContent = "Save schedule";
  $("schedule-cancel").hidden = false;
  $("schedule-form-title").textContent = `Edit schedule - ${describeCron(entry.cron)}`;
  renderScheduleMeans();
  $("schedule-cron").focus();
}

async function saveSchedule(event) {
  event.preventDefault();
  try {
    schedules = await call({
      method: "save_schedule",
      id: editingSchedule?.id ?? null,
      cron: $("schedule-cron").value.trim(),
      project: $("schedule-project").value,
      to: $("schedule-to").value || null,
      message: $("schedule-message").value,
      team_report: $("schedule-team").checked,
    });
    resetScheduleForm();
    navSelection.cron = "all";
    shownSchedules = "";
    renderSchedules();
    focusNav("cron");
    showError(null);
  } catch (error) {
    showError(error);
  }
}

async function deleteSchedule(entry) {
  if (!confirm(`Delete the schedule "${describeCron(entry.cron)}" to ${scheduleTarget(entry.to)} in #${entry.project}? Its crontab line is removed.`)) return;
  try {
    schedules = await call({ method: "delete_schedule", id: entry.id });
    if (editingSchedule?.id === entry.id) resetScheduleForm();
    shownSchedules = "";
    renderSchedules();
  } catch (error) {
    showError(error);
  }
}

async function runSchedule(entry) {
  try {
    const reply = await call({ method: "run_schedule", id: entry.id });
    $("schedules-note").textContent = `Posted to ${reply.receipts.length} session${reply.receipts.length === 1 ? "" : "s"} in #${entry.project}.`;
    await refresh();
  } catch (error) {
    showError(error);
  }
}

// Tabs: Chats, Cron, Peers, Roles; the choice survives a reload. `how`
// writes the address: "push" (a click), "replace" (the start), "none" (the
// address itself chose the tab).
function showTab(name, how = "push") {
  for (const button of document.querySelectorAll(".tabs__tab")) {
    const active = button.dataset.tab === name;
    button.classList.toggle("tabs__tab--active", active);
    button.setAttribute("aria-selected", String(active));
    // One Tab stop for the tab list: the selected tab; arrows move between tabs.
    button.tabIndex = active ? 0 : -1;
    if (active) button.scrollIntoView({ block: "nearest", inline: "nearest", container: "nearest" });
  }
  for (const panel of document.querySelectorAll(".tab")) panel.hidden = panel.id !== `tab-${name}`;
  // Every tab uses the whole window: a sidebar of the tab's items and a main pane.
  document.body.classList.add("app-full");
  renderNavFor(name);
  sessionStorage.setItem("session-bridge-tab", name);
  if (!VIEW_TABS.includes(name)) plainTab = name;
  if (how !== "none") writeTabAddress(name, how === "push");
  if (name === "peers") {
    refreshUsage();
    refreshPhones();
  }
  if (name === "projects") refreshProjects();
  if (name === "issues") refreshIssues(true);
  if (name === "run") refreshRun();
  if (name === "requirements") {
    refreshRequirements(true);
    refreshReqTrace();
  }
}

// The Issues and Requirements tabs keep their view in the address (REQ-054
// C-3): `#issues?project=...&owner=...&sel=%236`. Back and Forward step
// through them; a reload or a shared link opens the same view. Other tabs
// keep no address.
const VIEW_TABS = ["issues", "requirements"];
let plainTab = "chats"; // the last other tab, for Back to it
let appliedHash = null; // the address the page shows, written or applied
let appliedView = null; // that address without `sel`: the list under the panel
let viewsStarted = false;

/** The address state of a view tab, read from what it shows. */
function viewState(tab) {
  const state = Views.emptyState(tab);
  if (tab === "issues") {
    state.project = boardFolder();
    state.filters.assigned = boardOwner === NO_OWNER ? "-" : boardOwner || null;
    state.filters.release = boardRelease || null;
    state.sel = openCard ? `#${openCard.number}` : issueMissing;
    // A-1: the List's view, query, filters and sort (issues-list.js).
    listViewState(state);
  } else {
    state.project = reqProject ?? boardFolder();
    state.q = $("req-query").value.trim() || null;
    state.filters.level = $("req-level").value || null;
    state.filters.status = $("req-status").value ? [$("req-status").value] : [];
    state.filters.gap = reqGap;
    state.sel = navSelection.requirements === "detail" ? reqDetail?.id ?? reqMissingId : null;
  }
  return state;
}
// Whether the entry on screen was pushed by opening an item from the view
// below it (a card or a row): Close then steps back to that entry instead
// of leaving two identical ones. Any other write or Back clears it.
let openedHere = false;
/** Opens an item of the view on screen (a card, a row): a navigation. Only
 * an open made from the list itself (no item open) marks the entry, so
 * Close never steps back onto another item; the item already open stays. */
function openHere(state) {
  if (Views.formatHash(state) === location.hash) return;
  const fromList = !Views.parseHash(location.hash).sel;
  Views.go(state, { push: true });
  openedHere = fromList;
}
/** The address after Close: back to the view the item was opened from,
 * else that view without `sel`. */
function closeAddress(tab) {
  if (openedHere) {
    openedHere = false;
    history.back();
  } else writeView(tab);
}
/** Writes a view tab's state: push for a navigation (opening an item),
 * replace for a filter or a close. */
function writeView(tab, push = false) {
  if (!VIEW_TABS.includes(tab) || $(`tab-${tab}`).hidden) return;
  const state = viewState(tab);
  const hash = Views.formatHash(state);
  appliedHash = hash;
  appliedView = Views.formatHash({ ...state, sel: null });
  openedHere = false;
  Views.go(state, { push: push && hash !== location.hash });
}
function writeTabAddress(name, push) {
  if (VIEW_TABS.includes(name)) return writeView(name, push);
  if (!location.hash) return;
  appliedHash = null;
  const plain = location.pathname + location.search;
  if (push) history.pushState(null, "", plain);
  else history.replaceState(null, "", plain);
}
/** Shows what the address names (a reload, a link, Back): the tab, its
 * project and filters, and the item's detail from its own call (X-1). */
function applyView(state, how) {
  openedHere = false;
  if (!VIEW_TABS.includes(state.tab)) {
    appliedHash = null;
    // Back to another tab's entry.
    if (viewsStarted && VIEW_TABS.some((tab) => !$(`tab-${tab}`).hidden)) showTab(plainTab, "none");
    return;
  }
  const hash = Views.formatHash(state);
  if (hash === appliedHash) return;
  appliedHash = hash;
  const view = Views.formatHash({ ...state, sel: null });
  // Only the open item differs (Close, Back to the list, an item opened from
  // it): the list on screen stays as it is, no refresh redraws it, so focus
  // stays where Close put it.
  const sameList = view === appliedView && !$(`tab-${state.tab}`).hidden;
  appliedView = view;
  if (sameList) {
    if (state.tab === "issues") {
      const number = state.sel?.startsWith("#") ? Number(state.sel.slice(1)) : null;
      if (number) openIssueDialog(state.project ?? boardFolder(), number);
      else closeIssuePanel();
    } else if (state.sel) openReqDetail(state.sel);
    else closeReqPanel();
    requestAnimationFrame(() => Views.restoreScroll(how.scroll));
    return;
  }
  const project = state.project ?? boardFolder();
  if (state.tab === "issues") {
    if (project && project !== boardFolder()) chooseBoardFolder(project);
    boardOwner = state.filters.assigned === "-" ? NO_OWNER : state.filters.assigned ?? "";
    boardRelease = state.filters.release ?? "";
    $("issues-owner").dataset.key = "";
    applyListView(state);
    if ($("tab-issues").hidden) showTab("issues", "none");
    else refreshIssues(true);
    const number = state.sel?.startsWith("#") ? Number(state.sel.slice(1)) : null;
    if (number) openIssueDialog(project, number);
    else closeIssuePanel();
  } else {
    closeIssuePanel();
    if (project && project !== reqProject) {
      chooseBoardFolder(project);
      reqProject = project;
      reqDetail = null;
      reqEditing = null;
    }
    $("req-query").value = state.q ?? "";
    $("req-level").value = state.filters.level ?? "";
    $("req-status").value = state.filters.status[0] ?? "";
    reqGap = state.filters.gap;
    renderGapChip();
    if ($("tab-requirements").hidden) showTab("requirements", "none");
    else {
      refreshRequirements(true);
      refreshReqTrace();
    }
    if (state.sel) openReqDetail(state.sel);
    else closeReqPanel();
  }
  requestAnimationFrame(() => Views.restoreScroll(how.scroll));
  // Again once the tab's refresh has drawn its list (a long list would clamp it now).
  pendingScroll = typeof how.scroll === "number" ? { scroll: how.scroll, until: Date.now() + 3000 } : null;
}
let pendingScroll = null; // { scroll, until }: the offset Back handed over
function restorePendingScroll() {
  if (pendingScroll && Date.now() < pendingScroll.until) Views.restoreScroll(pendingScroll.scroll);
  pendingScroll = null;
}

// Arrow keys, Home and End move focus along the tab list; Enter or Space
// selects (each tab loads its data, so focus alone does not switch).
function moveTabFocus(event) {
  const tabs = [...document.querySelectorAll(".tabs__tab")];
  const at = tabs.indexOf(document.activeElement);
  if (at < 0) return;
  const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[event.key];
  if (to === undefined) return;
  event.preventDefault();
  const next = tabs[(to + tabs.length) % tabs.length];
  for (const tab of tabs) tab.tabIndex = tab === next ? 0 : -1;
  next.focus();
  next.scrollIntoView({ block: "nearest", inline: "nearest", container: "nearest" });
}

// Projects on this laptop (REQ-030): sessions by directory, the master, start and close.
let projectViews = [];
let shownProjects = "";
let projectsBusy = false;

async function refreshProjects() {
  if (projectsBusy || $("tab-projects").hidden) return;
  projectsBusy = true;
  try {
    projectViews = (await call({ method: "projects" })).projects;
    renderProjects();
  } catch (error) {
    showError(error);
  } finally {
    projectsBusy = false;
  }
}

function renderProjects() {
  const byId = new Map(sessions.map((s) => [s.session_id, s]));
  const key = JSON.stringify([projectViews, roleBook, sessions.map((s) => [s.session_id, s.waiting_for, s.status, s.restart])]);
  if (key === shownProjects) return;
  // Not in the middle of an input-method composition: it ends first, then
  // the tab is rebuilt (compositionend calls back here).
  if (projectComposing) return;
  shownProjects = key;
  // Re-render even while the user is choosing in a project's form (a select
  // keeps focus after a choice, which used to freeze this tab), carrying the
  // choices and the focused field over to the new form.
  const drafts = new Map();
  for (const form of document.querySelectorAll("#project-cards form.project__spawn")) {
    // Only what the user changed: a preselection (the role's defaults) is
    // made again by the new form, from the newest role book (REQ-045).
    const fields = Object.fromEntries([...form.querySelectorAll("[data-field]")].filter((f) => "touched" in f.dataset).map((f) => [f.dataset.field, f.value]));
    const active = form.contains(document.activeElement) ? document.activeElement : null;
    const caret = active && "selectionStart" in active
      ? { start: active.selectionStart, end: active.selectionEnd, direction: active.selectionDirection, scroll: active.scrollTop }
      : null;
    drafts.set(form.dataset.dir, { fields, focused: active?.dataset.field ?? null, caret });
  }
  const cards = $("project-cards");
  cards.replaceChildren();
  $("projects-empty").hidden = projectViews.length > 0;
  for (const project of projectViews) {
    const card = element("article", "project");
    // Names repeat across folders: the folder identifies a card.
    card.dataset.project = project.project;
    card.dataset.dir = project.dir;
    const head = element("div", "project__head");
    // The star shows once the bridge reports it (ProjectView.starred).
    if ("starred" in project) head.append(starButton(project));
    head.append(element("h3", "project__title", projectLabel(project)), element("code", "project__dir", project.dir));
    // The default recipient: "Root session" when it holds root, else "Coordinator" (#28 R-5).
    const masterWord = project.master_root ? "Root session" : "Coordinator";
    const masterBox = element("label", "project__master", `${masterWord} `);
    const masterSelect = document.createElement("select");
    const members = project.sessions.map((id) => byId.get(id)).filter(Boolean);
    masterSelect.append(new Option(project.master && !project.master_chosen ? `Automatic: ${project.master}` : "Automatic", ""));
    for (const s of members) masterSelect.append(new Option(s.name, s.name));
    masterSelect.value = project.master_chosen ? project.master : "";
    masterSelect.addEventListener("change", () => setMaster(project.project, masterSelect.value || null));
    masterBox.append(masterSelect);
    head.append(masterBox);
    const configure = element("button", "button button--quiet button--small", "Configure workflow");
    configure.type = "button";
    configure.dataset.qa = "project-workflow";
    configure.addEventListener("click", () => { openProjectWorkflow(project.dir).catch(showError); });
    head.append(configure);
    // Twin folders share the channel of their name, and so one master.
    const twins = projectViews.filter((p) => p.project === project.project && p.dir !== project.dir);
    if (twins.length) {
      const shared = element("p", "project__shared", `Shared with ${twins.map(projectLabel).join(", ")}: one ${masterWord.toLowerCase()} per channel.`);
      shared.id = `project-shared-${projectViews.indexOf(project)}`;
      masterSelect.setAttribute("aria-describedby", shared.id);
      head.append(shared);
    }
    card.append(head);

    const table = element("table", "project__sessions");
    const body = document.createElement("tbody");
    for (const s of members) {
      const row = document.createElement("tr");
      row.dataset.qa = `project-session:${s.session_id}`;
      const name = cell("");
      name.append(element("span", "project__name", s.name));
      const asking = askingBadge(s);
      if (asking) name.append(asking);
      const role = roleBook.assignments[s.name];
      if (role) name.append(badge(role, "role"));
      if (s.name === project.master) name.append(badge(masterWord.toLowerCase(), "master"));
      row.append(name, cell(s.agent), cell(s.status));
      const actions = document.createElement("td");
      if (holdsRoot(s)) {
        // REQ-057: no Close or Restart for the session that holds root.
        const held = element("span", "project__held", "Holds root: the bridge does not close or restart it");
        held.dataset.qa = "project-holds-root";
        actions.append(held);
      } else {
        const close = element("button", "button button--danger schedule__action", "Close");
        close.type = "button";
        close.dataset.qa = "project-close";
        close.addEventListener("click", () => closeFromProjects(s));
        actions.append(restartRowButton(s), close);
      }
      row.append(actions);
      body.append(row);
    }
    table.append(body);
    card.append(table);

    const form = element("form", "project__spawn");
    form.dataset.project = project.project;
    form.dataset.dir = project.dir;
    const agent = document.createElement("select");
    agent.dataset.field = "agent";
    agent.append(new Option("Claude", "claude"), new Option("Codex", "codex"));
    const roleSelect = document.createElement("select");
    roleSelect.dataset.field = "role";
    for (const r of roleBook.roles) roleSelect.append(new Option(r.name, r.name));
    const start = element("button", "button", "Start session");
    start.dataset.qa = "project-start";
    start.type = "submit";
    const agentLabel = element("label", "schedule-form__field", "Agent ");
    agentLabel.append(agent);
    const roleLabel = element("label", "schedule-form__field", "Role ");
    roleLabel.append(roleSelect);
    const note = document.createElement("textarea");
    note.dataset.field = "note";
    note.rows = 1;
    note.placeholder = "Your instructions (optional)";
    const noteLabel = element("label", "schedule-form__field project__note", "Instructions ");
    noteLabel.append(note);
    // REQ-045: the model and effort, preselected from the role's defaults.
    const model = document.createElement("input");
    model.dataset.field = "model";
    model.dataset.qa = "project-model";
    Object.assign(model, { autocomplete: "off", spellcheck: false, maxLength: 100, pattern: "[A-Za-z0-9][A-Za-z0-9._:/@\\-]{0,99}", title: "Letters, digits, . _ : / @ or -, starting with a letter or digit" });
    const modelHint = element("small", "field__hint");
    modelHint.id = `project-model-hint-${projectViews.indexOf(project)}`;
    model.setAttribute("aria-describedby", modelHint.id);
    const modelLabel = element("label", "schedule-form__field", "Model ");
    modelLabel.append(model, modelHint);
    const effort = document.createElement("select");
    effort.dataset.field = "effort";
    effort.dataset.qa = "project-effort";
    const effortLabel = element("label", "schedule-form__field", "Effort ");
    effortLabel.append(effort);
    const command = element("p", "run-agent__preview project__command");
    command.dataset.qa = "project-command";
    const observation = element("p", "schedule-form__hint project__command");
    observation.dataset.qa = "project-headroom";
    observation.setAttribute("role", "status");
    const problem = element("p", "field__problem project__command");
    problem.dataset.qa = "project-problem";
    problem.setAttribute("role", "status");
    // What will run, read before Start.
    form.append(agentLabel, roleLabel, modelLabel, effortLabel, noteLabel, command, observation, problem, start);
    const choice = startChoice({ role: roleSelect, agent, model, effort, command, observation, hint: modelHint, problem, project: () => project.dir });
    choice.sync(true);
    // The command is asked for once the user turns to this form.
    form.addEventListener("focusin", () => { if (!command.textContent) choice.preview(); });
    for (const kind of ["input", "change"]) form.addEventListener(kind, (event) => { if (event.target.dataset.field) event.target.dataset.touched = ""; });
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      const started = await startInProject(project, { agent: agent.value, role: roleSelect.value, model: model.value.trim(), effort: effort.value, note: note.value.trim() });
      if (started) {
        note.value = "";
        model.value = "";
      }
    });
    card.append(form);
    cards.append(card);
    const draft = drafts.get(project.dir);
    if (draft) {
      // Agent and role first: the effort's options follow them.
      for (const field of [agent, roleSelect, note, model, effort]) {
        // A restored role brings its default agent unless the user chose one.
        if (field === effort) choice.sync(!("agent" in draft.fields));
        const value = draft.fields[field.dataset.field];
        // A role that no longer exists is not restored.
        if (value !== undefined && (field.tagName !== "SELECT" || [...field.options].some((o) => o.value === value))) {
          field.value = value;
          field.dataset.touched = "";
        }
      }
      const focused = draft.focused ? form.querySelector(`[data-field="${draft.focused}"]`) : null;
      if (focused) {
        focused.focus();
        // The caret and scroll stay where the user was typing.
        if (draft.caret && "setSelectionRange" in focused) {
          focused.setSelectionRange(draft.caret.start, draft.caret.end, draft.caret.direction ?? "none");
          focused.scrollTop = draft.caret.scroll;
        }
      }
    }
  }
  renderProjectsNav();
}

// An input-method composition in a project's form holds the tab's rebuild.
// It ends with compositionend, or, should a browser never send that, when
// focus leaves the form or after 30 s, so the tab cannot stay frozen.
let projectComposing = false;
let composingTimer = null;
function endProjectComposing() {
  if (!projectComposing) return;
  projectComposing = false;
  clearTimeout(composingTimer);
  renderProjects();
}
document.addEventListener("compositionstart", (event) => {
  if (!event.target.closest?.("#project-cards form")) return;
  projectComposing = true;
  clearTimeout(composingTimer);
  composingTimer = setTimeout(endProjectComposing, 30000);
}, true);
document.addEventListener("compositionend", endProjectComposing, true);
document.addEventListener("focusout", (event) => {
  // After focus has moved, so the rebuild does not pull it back.
  if (projectComposing && event.target.closest?.("#project-cards form")) setTimeout(endProjectComposing, 0);
}, true);

async function setMaster(project, name) {
  try {
    projectViews = (await call({ method: "project_master", project, name })).projects;
    shownProjects = "";
    renderProjects();
    // Named as the label beside it names it (#28 R-5).
    const rooted = projectViews.find((p) => p.project === project && p.master === name)?.master_root;
    $("projects-note").textContent = name ? `${name} is the ${rooted ? "root session" : "coordinator"} of #${project}.` : `#${project} chooses its coordinator automatically: the root session, else a master or lead, else the first by name.`;
    showError(null);
  } catch (error) {
    showError(error);
  }
}

// What a start reply says it runs with (REQ-045).
function startedWith(reply) {
  const part = (chosen, what) => (chosen ? `${what} ${chosen.value}${chosen.source === "role" ? " (role default)" : ""}` : null);
  return [reply.agent, reply.role, part(reply.model, "model"), part(reply.effort, "effort")].filter(Boolean).join(", ");
}

async function startInProject(project, { agent, role, model, effort, note }) {
  if (!role) {
    showError(new Error("Add a role on the Roles tab first."));
    return false;
  }
  try {
    const reply = await call({ method: "spawn", project: project.dir, agent, role, model: model || null, effort: effort || null, note: note || null });
    $("projects-note").textContent = `Starting ${reply.name} (${startedWith(reply)}) in #${reply.project}.`;
    showError(null);
    document.activeElement?.blur?.();
    await refreshRoles();
    shownProjects = "";
    await refreshSessions();
    await refreshProjects();
    return true;
  } catch (error) {
    showError(error);
    return false;
  }
}

async function closeFromProjects(session) {
  if (!confirm(session.status === "did not come back" && session.restart?.ok
    ? `Close ${session.name}? Its pending messages will be refused.`
    : `Close ${session.name}? Its process ends; work it has not saved is lost.`)) return;
  try {
    const reply = await call({ method: "close", session_id: session.session_id });
    $("projects-note").textContent = `Closed ${reply.name}.`;
    showError(null);
    await refreshSessions();
    shownProjects = "";
    await refreshProjects();
  } catch (error) {
    showError(error);
  }
}

// Roles (REQ-026): names and instructions; assigning sends them to a session.
let editingRole = null;
let shownRoles = "";

function renderRoles() {
  const key = JSON.stringify([roleBook, sessions.map((s) => [s.session_id, s.name, s.project, s.host])]);
  if (key === shownRoles) return;
  shownRoles = key;
  const body = $("roles-body");
  body.replaceChildren();
  $("roles").hidden = roleBook.roles.length === 0;
  $("roles-empty").hidden = roleBook.roles.length > 0;
  for (const role of roleBook.roles) {
    const holders = Object.entries(roleBook.assignments).filter(([, r]) => r === role.name).map(([name]) => name);
    const row = document.createElement("tr");
    const name = cell("");
    name.append(badge(role.name, "role"));
    // Where the role lives (REQ-037): its Markdown file, editable anywhere.
    const path = roleBook.files?.[role.name]?.path;
    if (path) {
      const file = element("span", "roles__path", path.split("/").pop());
      file.title = path;
      name.append(file);
    }
    const plain = role.prompt.replace(/(\*\*|__|`|~~)/g, "").replace(/\s+/g, " ").trim();
    const prompt = cell(plain.length > 110 ? `${plain.slice(0, 110)}...` : plain);
    prompt.title = role.prompt;
    row.append(name, prompt, holders.length ? cell(holders.join(", ")) : cell("nobody yet", "state--muted"));
    const actions = document.createElement("td");
    row.dataset.qa = `role:${role.name}`;
    for (const [label, handler, tone, qa] of [["Edit", () => openNavItem("roles", `role:${role.name}`, () => editRole(role)), "quiet", "role-edit"], ["Delete", () => deleteRole(role), "danger", "role-delete"]]) {
      const button = element("button", `button button--${tone} schedule__action`, label);
      button.type = "button";
      button.dataset.qa = qa;
      button.addEventListener("click", handler);
      actions.append(button);
    }
    row.append(actions);
    body.append(row);
  }
  $("roles-folder").textContent = roleBook.folder ? `Each role is a Markdown file in ${roleBook.folder}. Edit one in any editor and the bridge picks up the change within a few seconds; sessions holding the role get the new text only when you send it again.` : "";
  $("roles-open-folder").hidden = !roleBook.folder;
  const skipped = roleBook.not_loaded ?? [];
  $("roles-not-loaded").hidden = skipped.length === 0;
  $("roles-not-loaded-list").replaceChildren(...skipped.map((n) => element("li", "", `${n.file}: ${n.reason}`)));
  renderRolesNav();
  const sessionSelect = $("assign-session");
  const chosen = sessionSelect.value;
  sessionSelect.replaceChildren(...sessions.map((session) => {
    const role = roleBook.assignments[session.name];
    const text = `${session.name} (${session.project}) - ${session.host ?? selfName}${role ? ` - now ${role}` : ""}`;
    return new Option(text, session.session_id);
  }));
  if ([...sessionSelect.options].some((o) => o.value === chosen)) sessionSelect.value = chosen;
  const roleSelect = $("assign-role");
  const pick = roleSelect.value;
  roleSelect.replaceChildren(new Option("No role", ""), ...roleBook.roles.map((r) => new Option(r.name, r.name)));
  if ([...roleSelect.options].some((o) => o.value === pick)) roleSelect.value = pick;
}

async function refreshRoles() {
  try {
    roleBook = await call({ method: "roles" });
    renderRoles();
  } catch (error) {
    showError(error);
  }
}

function resetRoleForm() {
  editingRole = null;
  $("role-name").value = "";
  $("role-prompt").value = "";
  $("role-save").textContent = "Add role";
  $("role-cancel").hidden = true;
  $("role-file").textContent = "";
  $("roles-note").textContent = "";
  $("role-form-title").textContent = "New role";
  showRoleDefaults(null);
}

// A saved role's start defaults (REQ-045), in their own form: a new role
// has none until it is saved.
function showRoleDefaults(role) {
  $("role-defaults").hidden = !role;
  $("role-defaults-status").textContent = "";
  if (!role) return;
  const defaults = roleBook.defaults?.[role.name] ?? {};
  $("role-defaults-agent").value = defaults.agent ?? "";
  for (const agent of ["claude", "codex"]) {
    $(`role-defaults-${agent}-model`).value = defaults[agent]?.model ?? "";
    const effort = $(`role-defaults-${agent}-effort`);
    effortOptions(effort, agent, "agent default");
    effort.value = defaults[agent]?.effort ?? "";
  }
}

async function saveRoleDefaults(event) {
  event.preventDefault();
  if (!editingRole) return;
  const value = (id) => $(id).value.trim() || null;
  try {
    afterRoles(await call({
      method: "save_role_defaults",
      role: editingRole.name,
      agent: value("role-defaults-agent"),
      claude_model: value("role-defaults-claude-model"),
      claude_effort: value("role-defaults-claude-effort"),
      codex_model: value("role-defaults-codex-model"),
      codex_effort: value("role-defaults-codex-effort"),
    }));
    $("role-defaults-status").textContent = `Start defaults of ${editingRole.name} saved.`;
  } catch (error) {
    $("role-defaults-status").textContent = `Start defaults not saved: ${error.message}`;
  }
}

function editRole(role) {
  // The file's version as read: a save after an edit elsewhere is refused.
  editingRole = { ...role, version: roleBook.files?.[role.name]?.version ?? null };
  $("role-name").value = role.name;
  $("role-prompt").value = role.prompt;
  $("role-save").textContent = "Save role";
  $("role-cancel").hidden = false;
  $("role-file").textContent = roleBook.files?.[role.name]?.path ?? "";
  $("roles-note").textContent = "";
  $("role-form-title").textContent = `Edit role ${role.name}`;
  showRoleDefaults(role);
  $("role-name").focus();
}

function afterRoles(reply) {
  roleBook = reply;
  shownRoles = "";
  shownSidebar = "";
  shownThread = "";
  renderRoles();
  renderChat();
  showError(null);
}

async function saveRole(event) {
  event.preventDefault();
  try {
    afterRoles(await call({ method: "save_role", name: $("role-name").value.trim(), prompt: $("role-prompt").value, previous: editingRole?.name ?? null, version: editingRole?.version ?? null }));
    resetRoleForm();
    openNavItem("roles", "all");
    focusNav("roles");
  } catch (error) {
    // Kept in the tab, with the text typed: the periodic refresh clears the banner.
    $("roles-note").textContent = `Not saved: ${error.message}`;
    showError(error);
  }
}

async function deleteRole(role) {
  if (!confirm(`Delete the role ${role.name}? Sessions that hold it lose it; nothing is sent to them.`)) return;
  try {
    afterRoles(await call({ method: "delete_role", name: role.name }));
    if (editingRole?.name === role.name) resetRoleForm();
  } catch (error) {
    showError(error);
  }
}

async function assignRole(event) {
  event.preventDefault();
  const sessionId = $("assign-session").value;
  const role = $("assign-role").value || null;
  if (!sessionId) return;
  try {
    afterRoles(await call({ method: "assign_role", session_id: sessionId, role }));
    const name = sessions.find((s) => s.session_id === sessionId)?.name ?? "the session";
    $("roles-note").textContent = role ? `Sent the ${role} instructions to ${name}.` : `${name} has no role now.`;
  } catch (error) {
    showError(error);
  }
}

// Remote hosts over SSH (REQ-027).
let shownRemotes = "";
let shownRemoteList = [];

async function refreshRemotes() {
  try {
    const reply = await call({ method: "remotes" });
    const key = JSON.stringify(reply.remotes);
    if (key === shownRemotes) return;
    shownRemotes = key;
    shownRemoteList = reply.remotes;
    renderPeersNav();
    const body = $("remotes-body");
    body.replaceChildren();
    $("remotes").hidden = reply.remotes.length === 0;
    $("remotes-empty").hidden = reply.remotes.length > 0;
    for (const remote of reply.remotes) {
      const row = document.createElement("tr");
      row.dataset.qa = `remote:${remote.host}`;
      const tone = remote.state === "connected" ? "ok" : remote.state.startsWith("down") ? "bad" : "warn";
      row.append(cell(remote.host, "mono"), stateCell(remote.state, tone), cell(`here ${remote.local_port}, there ${remote.remote_port}, back ${remote.back_port}`, "mono"));
      const actions = document.createElement("td");
      for (const [label, handler, style, qa] of [["Pair", () => startPairing(remote.host), "quiet", "remote-pair"], ["Remove", () => removeRemote(remote.host), "danger", "remote-remove"]]) {
        const button = element("button", `button button--${style} schedule__action`, label);
        button.type = "button";
        button.dataset.qa = qa;
        button.addEventListener("click", handler);
        actions.append(button);
      }
      row.append(actions);
      body.append(row);
    }
  } catch (error) {
    showError(error);
  }
}

async function addRemote(event) {
  event.preventDefault();
  const host = $("remote-host").value.trim();
  const port = $("remote-port").value.trim();
  if (!host) return;
  try {
    await call({ method: "add_remote", host, port: port ? Number(port) : null });
    $("remote-host").value = "";
    $("remote-port").value = "";
    $("remotes-note").textContent = `Connecting to ${host}; pair it once the tunnel shows connected.`;
    shownRemotes = "";
    await refreshRemotes();
    showError(null);
  } catch (error) {
    showError(error);
  }
}

async function removeRemote(host) {
  if (!confirm(`Remove ${host}? Its ssh connection closes; a pairing with its bridge stays until you unpair it.`)) return;
  try {
    await call({ method: "remove_remote", host });
    shownRemotes = "";
    await refreshRemotes();
  } catch (error) {
    showError(error);
  }
}

async function startPairing(host) {
  try {
    const reply = await call({ method: "pair", host });
    pairing = { id: reply.id, host };
    $("code-host").textContent = host;
    $("code-status").textContent = `${host} now shows a code (valid ${reply.expires_in} s).`;
    $("code-panel").hidden = false;
    $("code-input").value = "";
    $("code-input").focus();
    showError(null);
  } catch (error) {
    showError(error);
  }
}

async function submitCode(event) {
  event.preventDefault();
  if (!pairing) return;
  try {
    const reply = await call({ method: "pair_code", id: pairing.id, code: $("code-input").value });
    if (reply.result === "wrong_code") {
      $("code-status").textContent = `Wrong code; ${reply.attempts_left} attempts left.`;
      $("code-input").select();
      return;
    }
    $("code-status").textContent = "";
    $("code-panel").hidden = true;
    pairing = null;
    showError(null);
    await Promise.all([refresh(), refreshSessions()]);
  } catch (error) {
    $("code-panel").hidden = true;
    pairing = null;
    showError(error);
  }
}

async function unpair(host) {
  if (!confirm(`Unpair ${host}? Its sessions will no longer reach this laptop.`)) return;
  try {
    await call({ method: "unpair", host });
    await Promise.all([refresh(), refreshSessions()]);
  } catch (error) {
    showError(error);
  }
}

async function toggleNetwork(event) {
  event.preventDefault();
  const enabled = $("network-toggle").dataset.enabled !== "true";
  const port = $("network-port").value.trim();
  try {
    await call({ method: "network", enabled, name: $("network-name").value.trim() || null, port: port ? Number(port) : null });
    editing = false;
    await refresh();
  } catch (error) {
    showError(error);
  }
}

document.addEventListener("DOMContentLoaded", () => {
  $("network").addEventListener("submit", toggleNetwork);
  for (const id of ["network-name", "network-port"]) {
    $(id).addEventListener("input", () => { editing = true; });
  }
  $("pair").addEventListener("submit", (event) => {
    event.preventDefault();
    const address = $("pair-address").value.trim();
    if (address) startPairing(address);
  });
  $("code").addEventListener("submit", submitCode);
  $("code-cancel").addEventListener("click", () => { pairing = null; $("code-panel").hidden = true; });
  $("composer").addEventListener("submit", sendMessage);
  $("default-select").addEventListener("change", changeDefault);
  $("spawn-open").addEventListener("click", openSpawnForm);
  $("spawn-cancel").addEventListener("click", () => { $("spawn-form").hidden = true; });
  $("spawn-form").addEventListener("submit", startSession);
  channelChoice = startChoice({ role: $("spawn-role"), agent: $("spawn-agent"), model: $("spawn-model"), effort: $("spawn-effort"), command: $("spawn-command"), observation: $("spawn-headroom"), hint: $("spawn-model-hint"), problem: $("spawn-problem"), project: () => selected?.project ?? null });
  for (const id of ["spawn-role", "spawn-short"]) $(id).addEventListener("input", renderSpawnPreview);
  $("close-session").addEventListener("click", closeSession);
  $("composer-kickoff").addEventListener("click", () => insertShortcut(KICKOFF));
  $("composer-rebalance").addEventListener("click", () => insertShortcut(REBALANCE));
  $("send-role").addEventListener("click", sendRole);
  for (const button of document.querySelectorAll(".tabs__tab")) button.addEventListener("click", () => showTab(button.dataset.tab));
  document.querySelector(".tabs").addEventListener("keydown", moveTabFocus);
  // Leaving the tab list without choosing: Tab comes back to the selected tab.
  document.querySelector(".tabs").addEventListener("focusout", (event) => {
    if (event.currentTarget.contains(event.relatedTarget)) return;
    for (const tab of document.querySelectorAll(".tabs__tab")) tab.tabIndex = tab.getAttribute("aria-selected") === "true" ? 0 : -1;
  });
  $("projects-search").addEventListener("input", renderProjectsNav);
  // A view address (a reload, a shared link) chooses the tab itself: Views.onState applies it.
  if (!VIEW_TABS.includes(Views.parseHash(location.hash).tab)) showTab(sessionStorage.getItem("session-bridge-tab") || "chats", "replace");
  for (const id of ["group-by", "peer-filter", "sort-by"]) {
    $(id).addEventListener("change", () => { shownSidebar = ""; renderSidebar(); });
  }
  $("role-form").addEventListener("submit", saveRole);
  $("role-defaults").addEventListener("submit", saveRoleDefaults);
  $("role-cancel").addEventListener("click", () => { openNavItem("roles", "all", resetRoleForm); focusNav("roles"); });
  $("roles-open-folder").addEventListener("click", async () => {
    try {
      afterRoles(await call({ method: "open_roles_folder" }));
    } catch (error) {
      showError(error);
    }
  });
  $("assign-form").addEventListener("submit", assignRole);
  $("remote-form").addEventListener("submit", addRemote);
  refreshRemotes();
  setInterval(refreshRemotes, 5000);
  refreshRoles();
  // Role files can change in another editor (REQ-037).
  setInterval(refreshRoles, 5000);
  $("schedule-form").addEventListener("submit", saveSchedule);
  $("schedule-cancel").addEventListener("click", () => { openNavItem("cron", "all", resetScheduleForm); focusNav("cron"); });
  $("schedule-cron").addEventListener("input", renderScheduleMeans);
  $("schedule-project").addEventListener("change", fillScheduleForm);
  $("composer-text").addEventListener("keydown", (event) => {
    if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) sendMessage(event);
  });
  refresh();
  refreshSessions();
  setInterval(refreshUsage, 5000);
  setInterval(refreshProjects, 5000);
  refreshWaiting();
  setInterval(refreshWaiting, 5000);
  setInterval(refresh, 2000);
  setInterval(refreshSessions, 5000);
  refreshSchedules();
  setInterval(refreshSchedules, 15000);
});

// Run tab (REQ-034): how sessions the user starts run.
let runEditing = false;
// The form takes input only once the saved settings are in it: a field
// typed in before would keep a default, and Save would write it.
let runLoaded = false;
let runHeadroom = null;

function setRunEnabled(enabled) {
  for (const control of $("run-form").elements) control.disabled = !enabled;
  if (enabled) renderRunRemote();
}

// The Codex app server option: kept as saved, but not changeable while the
// app server is not running (sessions then start without --remote).
function renderRunRemote() {
  const down = spawnSettings.app_server === false;
  if (runLoaded) $("run-codex-remote").disabled = down;
  $("run-codex-remote-reason").hidden = !down;
}

function renderRunWarnings() {
  for (const agent of ["claude", "codex"]) {
    const bypass = $(`run-${agent}-approvals`).value === "bypass";
    $(`run-${agent}-approvals`).classList.toggle("run-agent__danger", bypass);
    $(`run-${agent}-warning`).hidden = !bypass;
  }
}

function renderRun() {
  renderRunNav();
  if (!runEditing || !runLoaded) {
    $("run-terminal").value = spawnSettings.terminal ?? "terminal";
    for (const agent of ["claude", "codex"]) {
      $(`run-${agent}-approvals`).value = spawnSettings[agent]?.approvals ?? (agent === "codex" ? "never" : "ask");
      $(`run-${agent}-flags`).value = spawnSettings[agent]?.flags ?? "";
    }
    $("run-codex-remote").checked = spawnSettings.codex?.remote ?? true;
    const limits = spawnSettings.headroom;
    if (limits) {
      $("run-headroom-load").value = limits.load_percent / 100;
      $("run-headroom-cpu").value = limits.cpu_percent;
      $("run-headroom-memory").value = limits.memory_available / 1024 ** 3;
      $("run-headroom-disk").value = limits.disk_free / 1024 ** 3;
    }
  }
  $("run-headroom-current").textContent = runHeadroom ? describeHeadroom(runHeadroom) : "Checking resources...";
  renderRunRemote();
  for (const agent of ["claude", "codex"]) {
    $(`run-${agent}-preview`).textContent = spawnSettings.preview?.[agent] ?? "";
  }
  renderRunWarnings();
}

// The first time the tab opens with settings never imported, they are
// filled from the user's shell aliases once.
let autoImportTried = false;

async function refreshRun() {
  try {
    spawnSettings = await call({ method: "spawn_settings" });
    runHeadroom = (await call({ method: "status" })).headroom;
    renderRun();
    if (!runLoaded) {
      runLoaded = true;
      setRunEnabled(true);
    }
    showError(null);
    if (spawnSettings.imported === false && !autoImportTried) {
      autoImportTried = true;
      await importAliases(true);
    }
  } catch (error) {
    showError(error);
  }
}

async function importAliases(automatic = false) {
  try {
    spawnSettings = await call({ method: "import_aliases" });
    runEditing = false;
    renderRun();
    runNote(automatic ? "Filled in from your shell aliases. Change and save as you like." : "Imported from your shell aliases and saved.", false);
    showError(null);
  } catch (error) {
    runNote(`Not imported: ${error.message}`, true);
    showError(error);
  }
}

async function saveRun(event) {
  event.preventDefault();
  try {
    spawnSettings = await call({
      method: "save_spawn_settings",
      terminal: $("run-terminal").value,
      claude: { approvals: $("run-claude-approvals").value, flags: $("run-claude-flags").value.trim() },
      codex: { approvals: $("run-codex-approvals").value, flags: $("run-codex-flags").value.trim(), remote: $("run-codex-remote").checked },
      headroom: { load_percent: Math.round(Number($("run-headroom-load").value) * 100), cpu_percent: Number($("run-headroom-cpu").value), memory_available: Math.round(Number($("run-headroom-memory").value) * 1024 ** 3), disk_free: Math.round(Number($("run-headroom-disk").value) * 1024 ** 3) },
    });
    runHeadroom = (await call({ method: "status" })).headroom;
    runEditing = false;
    renderRun();
    runNote("Saved. Sessions you start from now on run this way.", false);
    showError(null);
  } catch (error) {
    // Kept in the tab: the page's periodic refresh clears the error banner.
    runNote(`Not saved: ${error.message}`, true);
    showError(error);
  }
}

function runNote(text, bad) {
  $("run-note").textContent = text;
  $("run-note").classList.toggle("run-note--bad", bad);
}

document.addEventListener("DOMContentLoaded", () => {
  setRunEnabled(false);
  $("run-form").addEventListener("submit", saveRun);
  $("run-import").addEventListener("click", () => importAliases(false));
  $("run-form").addEventListener("input", () => { runEditing = true; runNote("Not saved yet.", false); });
  for (const agent of ["claude", "codex"]) $(`run-${agent}-approvals`).addEventListener("change", renderRunWarnings);
});

// Every non-chat tab: a sidebar of the tab's items (`#<tab>-nav`) and a main
// pane showing the selected one. Panes are the elements with `data-pane`
// inside the tab; choosing an item shows its pane and may open it for editing.
const navSelection = { cron: "all", peers: "self", projects: "all", run: "all", roles: "all", requirements: "all" };

function showPane(tab, pane) {
  for (const el of document.querySelectorAll(`#tab-${tab} [data-pane]`)) {
    // A pane element may belong to several panes ("all form").
    el.classList.toggle("pane--off", pane !== "all-panes" && !el.dataset.pane.split(" ").includes(pane));
  }
}

// groups: [{ heading, items: [{ key, label, sub, pane, open }] }]
function renderNav(tab, groups) {
  const nav = $(`${tab}-nav`);
  if (!nav) return;
  const keys = groups.flatMap((g) => g.items.map((i) => i.key));
  if (!keys.includes(navSelection[tab])) navSelection[tab] = keys[0];
  nav.replaceChildren();
  for (const group of groups) {
    if (group.heading && group.items.length) nav.append(element("h2", "chat__heading", group.heading));
    const ul = element("ul", "split__list");
    for (const item of group.items) {
      const li = element("li");
      const button = element("button", `split__item${item.key === navSelection[tab] ? " split__item--active" : ""}`);
      button.type = "button";
      if (item.key === navSelection[tab]) button.setAttribute("aria-current", "true");
      button.dataset.qa = `nav:${tab}:${item.key}`;
      button.append(element("span", "split__item-name", item.label));
      if (item.title) button.title = item.title;
      if (item.sub) button.append(element("span", "split__item-sub", item.sub));
      button.addEventListener("click", () => {
        navSelection[tab] = item.key;
        item.open?.();
        renderNavFor(tab);
      });
      li.append(button);
      ul.append(li);
    }
    nav.append(ul);
  }
  const chosen = groups.flatMap((g) => g.items).find((i) => i.key === navSelection[tab]);
  if (chosen) showPane(tab, chosen.pane);
}

// What a click on the sidebar item `key` does: select it, open it, show its
// pane. A table row's Edit goes through here, since its form is another pane.
function openNavItem(tab, key, open) {
  navSelection[tab] = key;
  open?.();
  renderNavFor(tab);
}

function renderNavFor(tab) {
  ({ cron: renderCronNav, peers: renderPeersNav, projects: renderProjectsNav, run: renderRunNav, roles: renderRolesNav, requirements: renderRequirementsNav, issues: renderIssuesNav })[tab]?.();
}

function renderCronNav() {
  const items = schedules.schedules.map((entry) => ({
    key: `schedule:${entry.id}`,
    label: describeCron(entry.cron),
    sub: `#${entry.project}, ${scheduleTarget(entry.to)}`,
    pane: "form",
    open: () => editSchedule(entry),
  }));
  renderNav("cron", [
    { items: [{ key: "all", label: "All schedules", sub: `${items.length} scheduled`, pane: "all" }] },
    { heading: "Schedules", items },
    { items: [
      { key: "new", label: "New schedule", pane: "form", open: resetScheduleForm },
      { key: "crontab", label: "Your other crontab lines", sub: "read-only", pane: "crontab" },
    ] },
  ]);
}

function renderPeersNav() {
  renderNav("peers", [
    { items: [
      { key: "self", label: "This bridge", sub: selfName, pane: "self" },
      // REQ-051 R-2: the space images take, and Delete all (attach.js).
      { key: "images", label: "Images", sub: imagesUsageText(), pane: "images", open: refreshImagesUsage },
    ] },
    { heading: "Laptops", items: [
      { key: "hosts", label: "Laptops on this network", sub: `${shownHosts.length} found`, pane: "hosts" },
      ...shownHosts.map((h) => ({ key: `host:${h.host}`, label: h.host, sub: h.paired ? (h.online ? "paired, online" : "paired, offline") : "not paired", pane: "hosts" })),
    ] },
    { heading: "Remote hosts", items: [
      { key: "remotes", label: "Remote hosts over SSH", sub: `${shownRemoteList.length} configured`, pane: "remotes" },
      ...shownRemoteList.map((r) => ({ key: `remote:${r.host}`, label: r.host, sub: r.state, pane: "remotes" })),
    ] },
    { heading: "Phones", items: [
      { key: "phones", label: "Phone access", sub: phones ? (phones.enabled ? (phones.listening ? "on" : "on, not listening") : "off") : "", pane: "phones" },
      ...(phones?.devices ?? []).map((d) => ({ key: `phone:${d.id}`, label: d.name, sub: phones.mode === "no_certificate" && d.phone_id ? `fingerprint ${d.phone_id.slice(0, 9)}...` : `key ${d.key}`, pane: "phones" })),
    ] },
  ]);
}

// Project names repeat across folders, so a project is keyed by its folder.
// Its sidebar key stays `project:<name>` while the name is unique (the qa/
// hooks use it) and becomes `project:<dir>` for a repeated name.
function projectKey(project) {
  const twins = projectViews.filter((p) => p.project === project.project).length;
  return `project:${twins > 1 ? project.dir : project.project}`;
}

// A repeated name carries the shortest end of its folder that tells it
// apart: "#ccbox (src/ccbox)" and "#ccbox (work/ccbox)".
function projectLabel(project) {
  const twins = projectViews.filter((p) => p.project === project.project && p.dir !== project.dir);
  if (twins.length === 0) return `#${project.project}`;
  const parts = project.dir.split("/").filter(Boolean);
  for (let n = 1; n <= parts.length; n++) {
    const tail = parts.slice(-n).join("/");
    if (twins.every((t) => t.dir !== `/${tail}` && !t.dir.endsWith(`/${tail}`))) return `#${project.project} (${tail})`;
  }
  return `#${project.project} (${project.dir})`;
}

// The search box filters the sidebar and the cards by project name or folder.
function projectMatches(project, query) {
  return !query || project.project.toLowerCase().includes(query) || project.dir.toLowerCase().includes(query);
}

function renderProjectsNav() {
  const query = $("projects-search").value.trim().toLowerCase();
  const shown = projectViews.filter((p) => projectMatches(p, query));
  const count = query ? `${shown.length} of ${projectViews.length} shown` : `${projectViews.length} here`;
  renderNav("projects", [
    { items: [{ key: "all", label: "All projects", sub: count, pane: "all-panes" }] },
    { heading: "Projects", items: shown.map((p) => ({ key: projectKey(p), label: `${p.starred ? "\u2605 " : ""}${projectLabel(p)}`, sub: p.dir, title: p.dir, pane: "all-panes" })) },
  ]);
  // A chosen project shows only its card.
  const chosen = navSelection.projects.startsWith("project:") ? navSelection.projects : null;
  const byDir = new Map(projectViews.map((p) => [p.dir, p]));
  for (const card of document.querySelectorAll("#project-cards .project")) {
    const project = byDir.get(card.dataset.dir);
    card.classList.toggle("pane--off", chosen !== null && (!project || projectKey(project) !== chosen));
    card.classList.toggle("project--filtered", !project || !projectMatches(project, query));
  }
  const none = query !== "" && shown.length === 0 && projectViews.length > 0;
  $("projects-no-match").hidden = !none;
  $("projects-no-match").textContent = none ? `No project matches "${$("projects-search").value.trim()}".` : "";
}

function starButton(project) {
  const star = element("button", "project__star", project.starred ? "\u2605" : "\u2606");
  star.type = "button";
  star.dataset.qa = "project-star";
  star.setAttribute("aria-pressed", String(project.starred === true));
  star.setAttribute("aria-label", `Star ${projectLabel(project)}`);
  star.title = project.starred ? "Starred: kept at the top. Click to unstar." : "Star to keep it at the top";
  star.addEventListener("click", () => setStar(project, !project.starred));
  return star;
}

async function setStar(project, starred) {
  try {
    projectViews = (await call({ method: "project_star", dir: project.dir, starred })).projects;
    shownProjects = "";
    renderProjects();
    showError(null);
  } catch (error) {
    showError(error);
  }
}

// The label an approvals value has in its select ("accept-edits" -> "Accept edits").
function approvalsLabel(agent) {
  const value = spawnSettings[agent]?.approvals ?? "ask";
  return [...$(`run-${agent}-approvals`).options].find((o) => o.value === value)?.text ?? value;
}

function renderRunNav() {
  const terminal = [...$("run-terminal").options].find((o) => o.value === spawnSettings.terminal)?.text ?? spawnSettings.terminal;
  renderNav("run", [
    { items: [{ key: "all", label: "All settings", pane: "all-panes" }] },
    { heading: "Settings", items: [
      { key: "terminal", label: "Terminal app", sub: terminal, pane: "terminal" },
      { key: "resources", label: "Resources", pane: "resources" },
      { key: "claude", label: "Claude", sub: approvalsLabel("claude"), pane: "claude" },
      { key: "codex", label: "Codex", sub: approvalsLabel("codex"), pane: "codex" },
    ] },
  ]);
}

function renderRolesNav() {
  renderNav("roles", [
    { items: [{ key: "all", label: "All roles", sub: `${roleBook.roles.length} roles`, pane: "all" }] },
    { heading: "Roles", items: roleBook.roles.map((role) => {
      const holders = Object.values(roleBook.assignments).filter((r) => r === role.name).length;
      return { key: `role:${role.name}`, label: role.name, sub: holders ? `held by ${holders}` : "nobody yet", pane: "form", open: () => editRole(role) };
    }) },
    { items: [
      { key: "new", label: "New role", pane: "form", open: resetRoleForm },
      { key: "assign", label: "Assign a role", pane: "assign" },
    ] },
  ]);
}

// --- Requirements (REQ-044) ------------------------------------------------
// A project's requirements as a tree (high level with its low-level
// children), the trace summary, the detail, and create and edit (never
// delete). Every text is shown as text only.
let reqProject = null; // the folder the shown rows belong to
let reqProjects = [];
let reqRows = [];
let reqRowsTraced = null;
let reqDetail = null; // the requirement open in the detail pane
let reqDetailTrace = null;
let reqEditing = null; // { id, version, base } while editing; null for a new one
let reqGap = null; // the trace summary's gap filter (AC-22)
let reqTrace = null;
let reqBusy = false;
let shownReq = "";

const GAP_NAMES = {
  "G-1": "approved and verified by test, but no test",
  "G-2": "a test without a requirement",
  "G-3": "a reference to an unknown id",
  "G-4": "a reference to a deprecated id",
  "G-5": "low level without a high-level parent",
  "G-6": "approved, but no issue names it",
  "G-7": "a released issue's requirement has no test",
  "G-8": "docs/requirements.md differs from the store",
  "G-9": "code that no test reaches",
};
const REQ_FIELDS = ["text", "level", "parent", "derived", "status", "verification"];

// The project: the one last chosen here or on Issues (ui-ux-1's shared
// picker when it is there), else the first project on this laptop.
// The project is the one the Issues tab shows (boardFolder), so both tabs
// stay on the same project.
function chooseReqFolder(folder) {
  chooseBoardFolder(folder);
  reqProject = folder;
  reqDetail = null;
  reqMissingId = null;
  reqEditing = null;
  navSelection.requirements = "all";
  refreshRequirements(true);
  refreshReqTrace();
  writeView("requirements");
}
function reqMissing() {
  return reqProjects.find((p) => p.folder === reqProject)?.missing === true;
}
function renderReqPicker() {
  renderProjectPicker($("requirements-project"), reqProjects, chooseReqFolder);
}

function reqRequest(folder) {
  const body = { method: "requirements", project: folder };
  const query = $("req-query").value.trim();
  if ($("req-level").value) body.level = $("req-level").value;
  if ($("req-status").value) body.status = $("req-status").value;
  if (reqGap) body.gap = reqGap;
  else if ($("req-gaps").checked) body.gaps = true;
  if (query) body.query = query;
  return body;
}
async function refreshRequirements(force = false) {
  if ($("tab-requirements").hidden || (reqBusy && !force)) return;
  reqBusy = true;
  try {
    if (!boardFolder()) projectViews = (await call({ method: "projects" })).projects;
    const folder = boardFolder();
    if (!folder) {
      $("requirements-note").textContent = "No project on this laptop yet: start a session in a folder first.";
      return;
    }
    const request = reqRequest(folder);
    const reply = await call(request);
    reqProjects = reply.projects ?? [];
    reqProject = reply.project;
    $("req-tree").dataset.project = reqProject ?? "";
    reqRows = reply.rows ?? [];
    reqRowsTraced = reply.trace ?? null;
    renderReqPicker();
    // Labels too: a link made on the board changes no requirement (AC-31).
    const key = JSON.stringify([reply.project, reply.revision, request, reqRowsTraced, reqMissing(), reqRows.map((r) => r.label)]);
    if (force || key !== shownReq) {
      shownReq = key;
      renderReqTree();
      renderRequirementsNav();
    }
    restorePendingScroll();
    $("requirements-note").textContent = reqMissing() ? `This project's folder no longer exists; its requirements are read-only.` : "";
    // The open requirement follows a change made elsewhere, by an agent too (AC-24).
    const row = reqDetail && reqRows.find((r) => r.id === reqDetail.id);
    if (row && (row.version !== reqDetail.version || row.label !== reqDetail.label) && navSelection.requirements === "detail") await openReqDetail(reqDetail.id, true);
  } catch (error) {
    $("requirements-note").textContent = error.message;
  } finally {
    reqBusy = false;
  }
}

async function refreshReqTrace() {
  const folder = boardFolder();
  if ($("tab-requirements").hidden || !folder) return;
  const before = reqTrace?.as_of ?? null;
  try {
    reqTrace = (await call({ method: "trace_summary", project: folder })).trace;
  } catch (error) {
    reqTrace = { state: "failed", error: error.message, counts: {} };
  }
  renderReqTrace();
  // A new trace: the rows' gaps and the detail's tests change with it, so
  // the list follows at once rather than on its next poll.
  if ((reqTrace?.as_of ?? null) !== before && reqTrace?.as_of) {
    refreshRequirements(true);
    // An open requirement's tests, code and gaps come from the trace too.
    if (reqDetail && navSelection.requirements === "detail") openReqDetail(reqDetail.id, true);
  }
}
function traceAsOf(trace) {
  return trace?.as_of ? `as of ${since(trace.as_of)}` : "";
}
function renderReqTrace() {
  const trace = reqTrace;
  const state = $("req-trace-state");
  const mode = trace?.mode ? ` (${trace.mode} mode${trace.reason ? `: ${trace.reason}` : ""})` : "";
  state.textContent = !trace || trace.state === "none" ? "No trace yet."
    : trace.state === "failed" ? `The trace failed: ${trace.error ?? "unknown error"}.`
    : trace.state === "building" ? `Updating the trace...${trace.as_of ? ` Showing the trace ${traceAsOf(trace)}.` : ""}`
    : `Trace ${traceAsOf(trace)}${mode}.`;
  const counts = Object.entries(trace?.counts ?? {}).filter(([, n]) => n > 0);
  const buttons = counts.map(([gap, n]) => {
    const button = element("button", `button button--small ${reqGap === gap ? "" : "button--quiet"}`.trim(), `${gap}: ${n}`);
    button.type = "button";
    button.title = GAP_NAMES[gap] ?? gap;
    button.setAttribute("aria-label", `${gap}, ${GAP_NAMES[gap] ?? ""}: ${n}`);
    button.setAttribute("aria-pressed", String(reqGap === gap));
    button.dataset.qa = `req-gap:${gap}`;
    button.addEventListener("click", () => setReqGap(reqGap === gap ? null : gap));
    return button;
  });
  if (trace && trace.state === "ready" && counts.length === 0) buttons.push(element("span", "req-trace__none", "No gaps."));
  $("req-trace-gaps").replaceChildren(...buttons);
  // Gaps need the trace: until one exists the filter is off and says why.
  const traced = trace?.state === "ready" || (trace?.state === "building" && !!trace.as_of);
  const box = $("req-gaps");
  box.disabled = !traced;
  box.closest("label").title = traced ? "" : "Gaps need the trace; none is built yet.";
  if (!traced && box.checked) box.checked = false;
}
function renderGapChip() {
  const chip = $("req-gap-chip");
  chip.hidden = !reqGap;
  chip.textContent = reqGap ? `${reqGap}: ${GAP_NAMES[reqGap] ?? ""} (clear)` : "";
}
function setReqGap(gap) {
  reqGap = gap;
  renderGapChip();
  navSelection.requirements = "all";
  renderReqTrace();
  refreshRequirements(true);
  writeView("requirements");
}

// Search snippets mark matches as [word]: shown as <mark>, built from text.
function snippetNodes(snippet) {
  const out = [];
  for (const [i, part] of snippet.split(/\[([^\]]*)\]/).entries()) {
    if (i % 2) out.push(element("mark", null, part));
    else if (part) out.push(document.createTextNode(part));
  }
  return out;
}
function reqItem(row, children, orphan) {
  const li = element("li", "req-tree__item");
  const button = element("button", "req-row");
  button.type = "button";
  button.dataset.qa = `req:${row.id}`;
  const text = element("span", "req-row__text");
  if (row.snippet) text.append(...snippetNodes(row.snippet));
  else text.textContent = row.text;
  // The label (A-1): the id and its issues, "+n" over three; all of them on hover.
  const label = Views.label(row.id, row.issues ?? []);
  const id = element("span", "req-row__id", label.text);
  id.title = label.full;
  button.append(id, badge(row.status, `req-${row.status}`), text);
  for (const gap of row.gaps ?? []) {
    const mark = badge(gap, "req-gap");
    mark.title = GAP_NAMES[gap] ?? gap;
    button.append(mark);
  }
  if (orphan) button.append(element("span", "req-row__note", row.parent ? `parent ${row.parent} not shown` : "no parent"));
  button.addEventListener("click", () => openHere({ ...viewState("requirements"), sel: row.id }));
  li.append(button);
  if (children.length) {
    const list = element("ul", "req-tree req-tree--children");
    list.append(...children.map((child) => reqItem(child, [], false)));
    li.append(list);
  }
  return li;
}
function renderReqTree() {
  $("req-empty").hidden = reqRows.length > 0;
  const tree = $("req-tree");
  // A redraw (a poll, a new trace) keeps the focus on the same row or
  // control, as Views.table does for the List (#24).
  const had = tree.contains(document.activeElement) ? document.activeElement.dataset.qa : null;
  tree.replaceChildren(...reqTreeItems());
  if (had) tree.querySelector(`[data-qa="${CSS.escape(had)}"]`)?.focus({ preventScroll: true });
}
// A search lists matches in rank order; otherwise high level with its
// low-level children, and a low-level row whose parent is not shown on top.
function reqTreeItems() {
  if ($("req-query").value.trim()) return reqRows.map((row) => reqItem(row, [], false));
  const shown = new Set(reqRows.map((r) => r.id));
  const children = new Map();
  const top = [];
  for (const row of reqRows) {
    if (row.level === "low" && row.parent && shown.has(row.parent)) children.set(row.parent, [...(children.get(row.parent) ?? []), row]);
    else top.push(row);
  }
  return top.map((row) => reqItem(row, children.get(row.id) ?? [], row.level === "low" && !row.derived));
}

function renderRequirementsNav() {
  const items = [{ key: "all", label: "All requirements", sub: `${reqRows.length} shown`, pane: "all", open: () => writeView("requirements") }];
  if (reqDetail) items.push({ key: "detail", label: reqDetail.id, sub: reqDetail.status, pane: "detail", open: () => writeView("requirements") });
  else if (reqMissingId) items.push({ key: "detail", label: reqMissingId, sub: "not found", pane: "detail" });
  if (reqEditing) items.push({ key: "edit", label: `Edit ${reqEditing.id}`, pane: "form" });
  const actions = reqMissing() ? [] : [{ key: "new", label: "New requirement", pane: "form", open: () => startReqForm(null) }];
  renderNav("requirements", [{ items }, { items: actions }]);
}

// The requirement the address named that its call did not find, or null.
let reqMissingId = null;
// The detail's parts, kept as nodes: Views.detail moves them into its
// sections, so they are filled even while out of the page.
const reqParts = {};
const reqPart = (name) => (reqParts[name] ??= $(name === "edit" ? "req-edit" : `req-detail-${name}`));
// All of them at start, while still in the page: Views.detail replaces the
// panel's children, so a part first asked for after a "not found" panel
// would be gone.
const REQ_PARTS = ["text", "attrs", "issues", "tests", "code", "trace", "history", "edit"];
document.addEventListener("DOMContentLoaded", () => REQ_PARTS.forEach(reqPart));

// From the requirement's own call, so one the filters hide opens too and
// one that does not exist says so (X-1, AC-6). `quiet`: a refresh of the
// open one, which keeps the focus where it is.
let reqAsk = 0;
async function openReqDetail(id, quiet = false) {
  // A refresh of the open one does not count as an open.
  const asked = quiet ? reqAsk : ++reqAsk;
  try {
    const reply = await call({ method: "requirement", project: reqProject ?? boardFolder(), id });
    if (asked !== reqAsk) return;
    reqDetail = reply.requirement;
    reqDetailTrace = reply.trace;
    reqMissingId = null;
    // The pane is on screen before focus moves into it.
    if (quiet) {
      renderReqDetail();
      renderRequirementsNav();
    } else {
      openNavItem("requirements", "detail");
      renderReqDetail(true);
    }
  } catch (error) {
    if (asked !== reqAsk) return;
    if (quiet) {
      $("requirements-note").textContent = error.message;
      return;
    }
    reqDetail = null;
    reqMissingId = id;
    openNavItem("requirements", "detail");
    const panel = $("req-detail");
    panel.hidden = true;
    const edit = reqPart("edit");
    edit.hidden = true;
    Views.detail(panel, {
      title: id,
      sections: [{ nodes: [element("p", "req-detail__text", error.message)] }],
      actions: [edit],
      onBack: Views.openedByLink() ? () => history.back() : null,
      onClose: reqClosed,
    });
  }
}
// Closed by Close or Esc: back to the list, the address without `sel`.
function reqClosed() {
  reqAsk++;
  const id = reqDetail?.id;
  reqDetail = null;
  reqMissingId = null;
  navSelection.requirements = "all";
  renderRequirementsNav();
  closeAddress("requirements");
  // Focus goes back to the requirement's row, now shown again: Back's
  // closeReqPanel finds no open requirement and focus outside the panel.
  if (id) document.querySelector(`#req-tree [data-qa="req:${CSS.escape(id)}"]`)?.focus();
}
// Closed by the address (Back, a link to another view). Focus inside the
// panel goes to the requirement's row, not to a hidden node.
function closeReqPanel() {
  reqAsk++;
  const panel = $("req-detail");
  const hadFocus = !panel.hidden && panel.contains(document.activeElement);
  const id = reqDetail?.id;
  reqDetail = null;
  reqMissingId = null;
  panel.hidden = true;
  navSelection.requirements = "all";
  renderRequirementsNav();
  if (hadFocus && id) document.querySelector(`#req-tree [data-qa="req:${id}"]`)?.focus();
}
/** Opens a requirement of a project, from an issue card: a navigation only
 * (X-5), keeping the Requirements tab's filters (X-4, AC-6). */
function openRequirement(folder, id) {
  Views.go({ ...viewState("requirements"), project: folder, sel: id }, { push: true, fromLink: true });
}
// A requirement id in the detail (parent, children): its label as the rows
// have it, the bare id when the rows do not show it.
function reqLink(id) {
  const label = Views.label(id, reqRows.find((r) => r.id === id)?.issues ?? []);
  const button = element("button", "link-button", label.text);
  button.title = label.full;
  button.type = "button";
  button.dataset.qa = `req-link:${id}`;
  button.addEventListener("click", () => Views.go({ ...viewState("requirements"), sel: id }, { push: true, fromLink: true }));
  return button;
}
function refItems(refs, traced) {
  if (!refs.length) return [element("li", "req-refs__none", traced ? "None found." : "Not traced yet.")];
  return refs.map((ref) => element("li", "mono", `${ref.file}:${ref.line}`));
}
// `open`: a requirement opened now, so focus moves into the panel; else a
// refresh, drawn only while the panel is on screen.
function renderReqDetail(open = false) {
  const r = reqDetail;
  if (!r) return;
  reqPart("text").textContent = r.text;
  reqPart("edit").hidden = reqMissing();
  const attrs = [
    ["Parent", r.parent ? [reqLink(r.parent)] : [document.createTextNode(r.derived ? "none (derived)" : "none")]],
    ["Children", r.children.length ? r.children.flatMap((id, i) => (i ? [document.createTextNode(", "), reqLink(id)] : [reqLink(id)])) : [document.createTextNode("none")]],
    ["Verified by", [document.createTextNode(r.verification.join(", "))]],
    ["Gaps", [document.createTextNode(r.gaps.length ? r.gaps.map((g) => `${g} (${GAP_NAMES[g] ?? g})`).join("; ") : "none")]],
  ];
  reqPart("attrs").replaceChildren(...attrs.flatMap(([name, nodes]) => {
    const dd = element("dd");
    dd.append(...nodes);
    return [element("dt", null, name), dd];
  }));
  reqPart("issues").replaceChildren(...(r.issues.length ? r.issues.map((issue) => {
    const li = element("li");
    const label = `#${issue.number} ${issue.title} (${issue.state})`;
    const button = element("button", "link-button", label);
    button.type = "button";
    button.dataset.qa = `req-issue:${issue.number}`;
    button.addEventListener("click", () => openIssue(reqProject, issue.number));
    li.append(button);
    return li;
  }) : [element("li", "req-refs__none", "No issue names it.")]));
  const traced = reqDetailTrace?.state === "ready" || Boolean(reqDetailTrace?.as_of);
  reqPart("tests").replaceChildren(...refItems(r.tests, traced));
  reqPart("code").replaceChildren(...refItems(r.code, traced));
  reqPart("trace").textContent = traced ? `Tests, code and gaps from the trace ${traceAsOf(reqDetailTrace)}.` : "Tests, code and gaps appear once the trace is built.";
  reqPart("history").replaceChildren(...r.history.map((entry) => {
    const changes = entry.fields.map((f) => `${f.field}: ${f.old ?? "none"} -> ${f.new ?? "none"}`).join("; ");
    return element("li", null, `${since(entry.at)}, ${Views.whoText(entry.who)}: ${changes || "no field changed"}${entry.note ? `. ${entry.note}` : ""}`);
  }));
  const panel = $("req-detail");
  if (open) panel.hidden = true; // an open: Views.detail moves focus in
  else if (panel.hidden || panel.classList.contains("pane--off")) return;
  // The shared panel (C-5): header, fields, linked issues, trace, history.
  Views.detail(panel, {
    title: Views.label(r.id, r.issues.map((i) => i.number)).full,
    badges: [badge(r.status, `req-${r.status}`), badge(`${r.level} level`, "req-level")],
    sections: [
      { nodes: [reqPart("text"), reqPart("attrs")] },
      { heading: "Issues", nodes: [reqPart("issues")] },
      { heading: "Tests", nodes: [reqPart("tests")] },
      { heading: "Code", nodes: [reqPart("code"), reqPart("trace")] },
      { heading: "History", nodes: [reqPart("history")] },
    ],
    actions: [reqPart("edit")],
    onBack: Views.openedByLink() ? () => history.back() : null,
    onClose: reqClosed,
  });
}

// Create and edit (AC-23): every field is sent (a full replace); an edit
// carries the version it showed, so a change made meanwhile is refused.
// The form's fields as the bridge stores them (REQ_FIELDS).
function reqFormFields() {
  const low = $("req-form-level").value === "low";
  const derived = low && $("req-derived").checked;
  return {
    text: $("req-text").value,
    level: $("req-form-level").value,
    parent: low && !derived ? $("req-parent").value || null : null,
    derived,
    status: $("req-form-status").value,
    verification: [...document.querySelectorAll('input[name="req-verification"]:checked')].map((box) => box.value),
  };
}
function fillReqForm(fields) {
  $("req-text").value = fields.text;
  $("req-form-level").value = fields.level;
  $("req-derived").checked = fields.derived;
  $("req-parent").value = fields.parent ?? "";
  $("req-form-status").value = fields.status;
  for (const box of document.querySelectorAll('input[name="req-verification"]')) {
    box.checked = fields.verification.includes(box.value);
  }
  syncReqForm();
}
// One field's value for comparing: verification in any order is the same.
function reqFieldKey(field, value) {
  return JSON.stringify(field === "verification" ? [...(value ?? [])].sort() : value ?? null);
}
async function startReqForm(detail) {
  reqEditing = detail ? { id: detail.id, version: detail.version, base: detail } : null;
  $("req-form-title").textContent = detail ? `Edit ${detail.id}` : "New requirement";
  $("req-text").value = detail?.text ?? "";
  $("req-form-level").value = detail?.level ?? "high";
  $("req-derived").checked = detail?.derived ?? false;
  $("req-form-status").value = detail?.status ?? "draft";
  for (const box of document.querySelectorAll('input[name="req-verification"]')) {
    box.checked = (detail?.verification ?? ["test"]).includes(box.value);
  }
  $("req-note").value = "";
  $("req-issues").value = "";
  $("req-issues").setCustomValidity("");
  for (const id of ["req-issues-field", "req-issues-help"]) $(id).hidden = Boolean(detail);
  $("req-form-changed").textContent = "";
  // Parents: the project's high-level requirements, whatever the list shows.
  let parents = [];
  try {
    parents = (await call({ method: "requirements", project: reqProject, level: "high" })).rows ?? [];
  } catch (error) {
    $("req-form-changed").textContent = error.message;
  }
  $("req-parent").replaceChildren(element("option", null, "Choose a parent"), ...parents.filter((p) => p.id !== detail?.id).map((p) => {
    const option = element("option", null, `${p.id}: ${p.text.slice(0, 60)}`);
    option.value = p.id;
    return option;
  }));
  $("req-parent").firstElementChild.value = "";
  $("req-parent").value = detail?.parent ?? "";
  syncReqForm();
  openNavItem("requirements", detail ? "edit" : "new");
  $("req-text").focus();
}
// Parent and derived apply to a low-level requirement only; derived has none.
function syncReqForm() {
  const low = $("req-form-level").value === "low";
  $("req-parent-field").hidden = !low;
  $("req-derived-field").hidden = !low;
  $("req-parent").disabled = $("req-derived").checked;
}
/** "#6, 12" -> [6, 12]: the numbers the Issues field holds (its pattern
 * has checked the form). */
function issueNumbers(text) {
  return [...new Set((text.match(/[0-9]+/g) ?? []).map(Number))];
}
async function saveReq(event) {
  event.preventDefault();
  const body = {
    method: "user_save_requirement",
    project: reqProject,
    id: reqEditing?.id ?? null,
    version: reqEditing?.version ?? null,
    ...reqFormFields(),
    note: $("req-note").value.trim(),
  };
  // A new requirement links the issues given (AC-29); the bridge checks them.
  if (!reqEditing) body.issues = issueNumbers($("req-issues").value);
  try {
    const reply = await call(body);
    reqDetail = reply.requirement;
    reqEditing = null;
    $("requirements-note").textContent = `${reqDetail.id} saved.`;
    openNavItem("requirements", "detail");
    renderReqDetail(true);
    writeView("requirements");
    refreshRequirements(true);
  } catch (error) {
    if (error.status === 409 && reqEditing) {
      // Changed meanwhile: merge onto the new version. A field the user left
      // as it was takes the new value; a field the user edited keeps the
      // edit; one changed on both sides keeps the user's value and is named,
      // so saving again replaces only what the user chose.
      try {
        const current = (await call({ method: "requirement", project: reqProject, id: reqEditing.id })).requirement;
        const base = reqEditing.base;
        const mine = reqFormFields();
        const key = reqFieldKey;
        const changed = REQ_FIELDS.filter((f) => key(f, current[f]) !== key(f, base[f]));
        const both = changed.filter((f) => key(f, mine[f]) !== key(f, base[f]) && key(f, mine[f]) !== key(f, current[f]));
        const merged = Object.fromEntries(REQ_FIELDS.map((f) => [f, key(f, mine[f]) !== key(f, base[f]) ? mine[f] : current[f]]));
        fillReqForm(merged);
        reqEditing = { id: current.id, version: current.version, base: current };
        const taken = changed.filter((f) => !both.includes(f));
        $("req-form-changed").textContent = `${error.message}. ${changed.length ? `Changed meanwhile: ${changed.join(", ")}.` : "Only its history changed."}`
          + (taken.length ? ` Taken into the form: ${taken.join(", ")}.` : "")
          + (both.length ? ` You changed ${both.join(", ")} too; your value is kept and saving replaces theirs.` : "")
          + " Check the form and save again.";
      } catch (reload) {
        $("req-form-changed").textContent = `${error.message}. ${reload.message}`;
      }
    } else {
      $("req-form-changed").textContent = error.message;
    }
  }
}

document.addEventListener("DOMContentLoaded", () => {
  let typing = null;
  $("req-query").addEventListener("input", () => {
    clearTimeout(typing);
    typing = setTimeout(() => {
      refreshRequirements(true);
      writeView("requirements");
    }, 250);
  });
  for (const id of ["req-level", "req-status", "req-gaps"]) {
    $(id).addEventListener("change", () => {
      refreshRequirements(true);
      writeView("requirements");
    });
  }
  $("req-filters").addEventListener("submit", (event) => event.preventDefault());
  $("req-gap-chip").addEventListener("click", () => setReqGap(null));
  $("req-edit").addEventListener("click", () => startReqForm(reqDetail));
  $("req-form-level").addEventListener("change", syncReqForm);
  $("req-derived").addEventListener("change", syncReqForm);
  $("req-form").addEventListener("submit", saveReq);
  // The Issues field says how to fix its value; cleared as it is edited.
  $("req-issues").addEventListener("invalid", () => $("req-issues").setCustomValidity("Issue numbers, such as #6, 12."));
  $("req-issues").addEventListener("input", () => $("req-issues").setCustomValidity(""));
  $("req-cancel").addEventListener("click", () => {
    reqEditing = null;
    openNavItem("requirements", reqDetail ? "detail" : "all");
  });
  setInterval(() => refreshRequirements(), 2000);
  setInterval(refreshReqTrace, 5000);
});

// Issues tab (REQ-043): one project's board, a lane per SDLC state, cards
// that open a dialog with the criteria and history, and the user's own moves.
// Everything an issue says is shown as text, never as markup (AC-25).
const BOARD_KEY = "session-bridge-board-project";
let board = null;
let boardBusy = false;
let boardRevision = 0;
let releaseCatalog = [];
let shownBoard = "";
let closedOpen = false;
// The card whose dialog is open: { folder, number, view }.
let openCard = null;
let moveTarget = null;

// The project Issues and Requirements show (AC-19, REQ-044): the one last
// chosen on either, else the first of the Projects tab's order. Kept in this
// browser only, as a convenience.
let chosenBoard = (() => {
  try {
    return localStorage.getItem(BOARD_KEY);
  } catch {
    return null; // storage blocked: the page still works, it only forgets
  }
})();
function boardFolder() {
  return chosenBoard ?? projectViews[0]?.dir ?? null;
}
function chooseBoardFolder(folder) {
  if (folder !== boardFolder()) {
    boardRevision++;
    listAsked++;
    board = null;
    listReply = null;
    shownBoard = "";
    shownListTable = "";
    $("issues-board")?.replaceChildren();
    releaseCatalog = [];
    boardOwner = "";
    boardRelease = "";
  }
  chosenBoard = folder;
  if (typeof renderList === "function" && $("issues-table")) renderList();
  try {
    localStorage.setItem(BOARD_KEY, folder);
  } catch {
    // Storage blocked: the choice lasts for this page only.
  }
}

// "#name", with the shortest folder tail that tells twins apart, and a
// marker for a folder that is gone.
function boardLabel(project, projects) {
  const twins = projects.filter((p) => p.name === project.name && p.folder !== project.folder);
  let label = `#${project.name}`;
  if (twins.length) {
    const parts = project.folder.split("/").filter(Boolean);
    let tail = project.folder;
    for (let n = 1; n <= parts.length; n++) {
      const end = parts.slice(-n).join("/");
      if (twins.every((t) => t.folder !== `/${end}` && !t.folder.endsWith(`/${end}`))) {
        tail = end;
        break;
      }
    }
    label += ` (${tail})`;
  }
  return project.missing ? `${label} (folder missing)` : label;
}

// The shared project select: `projects` are {folder, name, missing}; a
// choice is remembered for both tabs, then `onChange(folder)`.
function renderProjectPicker(select, projects, onChange) {
  const current = boardFolder();
  const key = JSON.stringify([projects, current]);
  if (select.dataset.key !== key) {
    select.dataset.key = key;
    select.replaceChildren(...projects.map((p) => {
      const option = new Option(boardLabel(p, projects), p.folder);
      option.selected = p.folder === current;
      return option;
    }));
  }
  select.onchange = () => {
    chooseBoardFolder(select.value);
    onChange(select.value);
  };
}

async function refreshIssues(force = false) {
  if (boardBusy || $("tab-issues").hidden) return;
  boardBusy = true;
  const startedRevision = boardRevision;
  let requestProject = boardFolder();
  try {
    if (!boardFolder()) projectViews = (await call({ method: "projects" })).projects;
    const folder = boardFolder();
    requestProject = folder;
    if (!folder) {
      board = null;
      renderBoard();
      return;
    }
    const revision = boardRevision;
    const reply = await call({ method: "issues", project: folder, include_closed: closedOpen });
    if (revision !== boardRevision || folder !== boardFolder()) return;
    board = reply;
    const catalog = closedOpen ? reply : await call({ method: "issues", project: folder, include_closed: true });
    if (revision !== boardRevision || folder !== boardFolder()) return;
    if (catalog.releases !== undefined && !Array.isArray(catalog.releases)) throw new Error("Invalid release catalog response");
    releaseCatalog = catalog.releases ?? [];
    renderBoard(force);
    restorePendingScroll();
    syncClosedLink();
    // The List follows the same refresh (AC-39).
    if (issuesView === "list") {
      renderListBar();
      refreshList();
    }
    // An open card follows the board (AC-22): read again when it changed.
    const card = openCard && board.cards.find((c) => c.number === openCard.number);
    if (openCard && openCard.folder === board.project && card && card.version !== openCard.view.version) {
      await loadIssue(openCard.folder, openCard.number);
    }
  } catch (error) {
    if (startedRevision === boardRevision && requestProject === boardFolder()) showError(error);
  } finally {
    boardBusy = false;
    if (startedRevision !== boardRevision) refreshIssues(true);
  }
}

function blockerText(card) {
  const parts = [];
  if (card.blocker) parts.push(`Blocked: ${card.blocker}`);
  if (card.waits_for) parts.push(`Waits for #${card.waits_for}`);
  return parts.join("; ") || "Blocked";
}

// A requirement id: a link to it on the Requirements tab when that tab is
// there (REQ-044), else text.
function reqChip(folder, id) {
  if (typeof openRequirement !== "function") return badge(id, "req-id");
  const button = element("button", "badge badge--req-id badge--link", id);
  button.type = "button";
  button.dataset.qa = `issue-req:${id}`;
  button.title = `Open ${id} on the Requirements tab`;
  button.addEventListener("click", () => openRequirement(folder, id));
  return button;
}

// The sessions an issue names (#19): owner, reviewer and QA owner, each a
// chip with its live state from the sessions the page polls; a click opens
// its chat. A name no live session in the board's folder holds is marked
// ended and opens nothing: an ended session's conversation is not shown
// (REQ-038, renderChat).
let boardOwner = ""; // "" everyone, NO_OWNER, or a session ID
let boardRelease = "";
const NO_OWNER = ":none";

// The live session `name` in the board's folder, if any: by folder only, so
// a twin project's session of the same name is not taken for it.
function boardSession(id) {
  return Views.assignedSession(sessions, board?.project, id);
}

function sessionRole(session) {
  if (!session || sessions.filter((s) => s.name === session.name).length !== 1) return null;
  return roleBook.assignments[session.name] ?? null;
}

function assignedLabel(id) {
  const session = boardSession(id);
  if (!session) return `${id} (unavailable)`;
  const role = sessionRole(session);
  return `${session.name} (${role || "role unknown"})`;
}

function assigneeChip(_role, assigned) {
  const session = boardSession(assigned);
  const name = session?.name ?? assigned;
  const role = sessionRole(session);
  const state = !session ? "ended" : session.waiting_for ? "asking" : "live";
  const said = { live: "live", asking: `waiting for your answer: ${session?.waiting_for}`, ended: "unavailable" }[state];
  const chip = element(session ? "button" : "span", `assignee assignee--${state}`);
  chip.dataset.qa = "assignee:assigned";
  chip.dataset.state = state;
  chip.title = `Assigned ${name}, ${role || "role unknown"}, ${said}${session ? ": open the chat" : ""}`;
  // The project's prefix is the same on every chip of the board: dropped.
  const project = board?.projects?.find((p) => p.folder === board.project)?.name;
  const short = project && name.startsWith(`${project}-`) && name.length > project.length + 1 ? name.slice(project.length + 1) : name;
  const letter = element("span", "assignee__role", role || "?");
  letter.setAttribute("aria-hidden", "true");
  chip.append(letter, element("span", "visually-hidden", "Assigned "), element("span", "assignee__name", short), element("span", "visually-hidden", `${short === name ? "" : ` (${name})`}, ${role || "role unknown"}, ${said}`));
  if (session) {
    chip.type = "button";
    chip.addEventListener("click", () => {
      showTab("chats");
      select({ kind: "dm", address: session.session_id });
    });
  }
  return chip;
}

function issueCard(card) {
  const meta = [];
  if (card.blocked) meta.push(badge(blockerText(card), "blocked"));
  if (!card.assigned) meta.push(element("span", "issue__owner", "unassigned"));
  // Together, wrapping only when the lane is too narrow; the full name is
  // in the tooltip and read out.
  if (card.assigned) {
    const li = element("li", "issue__assignees");
    li.append(assigneeChip(null, card.assigned));
    meta.push(li);
  }
  for (const id of card.requirements) meta.push(reqChip(board.project, id));
  return Views.card({
    kind: "issue",
    key: card.number,
    qa: `issue:${card.number}`,
    label: `#${card.number}`,
    title: card.title,
    modifiers: card.blocked ? ["blocked"] : [],
    onOpen: () => openHere({ ...viewState("issues"), sel: `#${card.number}` }),
    meta,
  });
}


function renderBoard(force = false) {
  // The chips follow the sessions' live states (#19).
  const names = new Set((board?.cards ?? []).map((c) => c.assigned).filter(Boolean));
  const live = [...names].map((name) => { const s = boardSession(name); return [name, s?.session_id, s?.waiting_for]; });
  const key = JSON.stringify([board, closedOpen, boardOwner, boardRelease, live, roleBook.assignments]);
  if (!force && key === shownBoard) return;
  shownBoard = key;
  const projects = board?.projects ?? [];
  renderProjectPicker($("issues-project"), projects, () => {
    closedOpen = false;
    // Another project's board: the open issue belongs to the old one.
    closeIssuePanel();
    refreshIssues(true);
    writeView("issues");
  });
  const project = projects.find((p) => p.folder === board?.project);
  const name = project ? boardLabel(project, projects) : "";
  // Final states (no move out, REQ-048) are collapsed together, as Closed was.
  const states = boardStates();
  const finalIds = new Set(states.filter((s) => s.final).map((s) => s.id));
  const finalStates = states.filter((s) => s.final);
  renderOwnerFilter();
  const shown = (board?.cards ?? []).filter(ownerMatches);
  const open = shown.filter((c) => !finalIds.has(c.state));
  $("issues-title").textContent = board ? `Issues in ${name}` : "Issues";
  $("issues-missing").hidden = !project?.missing;
  const none = !board || (board.cards.length === 0 && board.closed_count === 0);
  $("issues-empty").hidden = !none;
  $("issues-empty").textContent = board
    ? `No issues in ${name} yet. Sessions create them with their create_issue tool.`
    : "No project on this laptop yet: a project appears once a session runs in it.";
  $("issues-board").hidden = none;
  // Lanes in workflow order, cards by priority, then number (AC-19, AC-20).
  const order = (a, b) => a.priority - b.priority || a.number - b.number;
  const lanes = states.filter((s) => !s.final).map((s) => ({ id: s.id, label: s.label, items: open.filter((c) => c.state === s.id).sort(order) }));
  lanes.push({
    id: "final",
    domId: "lane-final",
    qa: finalStates.length === 1 ? `lane:${finalStates[0].id}` : "lane:final",
    label: finalStates.length === 1 ? finalStates[0].label : "Finished",
    count: board?.closed_count ?? 0,
    foldable: true,
    open: closedOpen,
    items: closedOpen ? shown.filter((c) => finalIds.has(c.state)).sort(order) : [],
    onToggle: (opened) => {
      closedOpen = opened;
      refreshIssues(true);
    },
  });
  Views.board($("issues-board"), { lanes, card: issueCard, empty: "No issues" });
  // The folder this board shows (a stable hook for the qa/ tests).
  $("issues-board").dataset.project = board?.project ?? "";
  renderIssuesNav();
}

function ownerMatches(card) {
  return Views.issueMatches(card, boardOwner === NO_OWNER ? "-" : boardOwner, boardRelease);
}

// The owner filter under the project picker (#19): everyone, each owner of
// the board's cards, and no owner. A filtered-out owner falls back to
// everyone.
function renderOwnerFilter() {
  const select = $("issues-owner");
  const owners = [...new Set([...(board?.cards ?? []).map((c) => c.assigned), ...sessions.filter((s) => !s.host && s.cwd === board?.project).map((s) => s.session_id), boardOwner === NO_OWNER ? null : boardOwner].filter(Boolean))].sort((a, b) => a.localeCompare(b));
  const key = JSON.stringify([owners, boardOwner, releaseCatalog, boardRelease, sessions, roleBook.assignments]);
  if (select.dataset.key === key) return;
  select.dataset.key = key;
  select.replaceChildren(new Option("Everyone", ""), ...owners.map((o) => new Option(assignedLabel(o), o)), new Option("Unassigned", NO_OWNER));
  select.value = boardOwner;
  const releases = [...new Set([...releaseCatalog.map((r) => r.version), boardRelease].filter((r) => r && r !== "-"))].sort();
  const releaseSelect = $("issues-release");
  releaseSelect.replaceChildren(new Option("All releases", ""), ...releases.map((r) => new Option(r, r)), new Option("No release", "-"));
  releaseSelect.value = boardRelease;
}

function renderIssuesNav() {
  if (!board) {
    renderNav("issues", []);
    return;
  }
  const states = boardStates();
  const finalStates = states.filter((s) => s.final);
  const lane = (key, label, sub, target) => ({
    key,
    label,
    sub,
    pane: "board",
    open: () => {
      const node = target();
      node?.scrollIntoView({ block: "nearest", inline: "start" });
      node?.focus();
    },
  });
  // The List (A-1) has its own filter bar, owner included.
  $("issues-owner").closest("label").hidden = issuesView === "list";
  $("issues-release").closest("label").hidden = issuesView === "list";
  const workflowItem = { key: "workflow", label: "Workflow", sub: wfReply ? (wfReply.default ? "default" : `version ${wfReply.version}`) : "states and moves", pane: "workflow", open: () => refreshWorkflow(true) };
  if (issuesView === "list") {
    renderNav("issues", [
      { heading: "List", items: [{ key: "list", label: "Every issue", sub: listReply ? `${listReply.total} shown` : "", pane: "list" }] },
      { heading: "Workflow", items: [workflowItem] },
    ]);
    return;
  }
  const items = states.filter((s) => !s.final).map((s) => lane(`lane:${s.id}`, s.label, String(board.cards.filter((c) => c.state === s.id && ownerMatches(c)).length), () => $(`lane-title-${s.id}`)));
  if (finalStates.length) {
    const label = finalStates.length === 1 ? finalStates[0].label : "Finished";
    items.push(lane(`lane:${finalStates.length === 1 ? finalStates[0].id : "final"}`, label, String(board.closed_count), () => $("lane-final").querySelector("summary")));
  }
  renderNav("issues", [
    { heading: "Lanes", items },
    { heading: "Workflow", items: [{ key: "workflow", label: "Workflow", sub: wfReply ? (wfReply.default ? "default" : `version ${wfReply.version}`) : "states and moves", pane: "workflow", open: () => refreshWorkflow(true) }] },
  ]);
}

// A reread of the open card (a poll, a refused move): dropped when the
// card was closed or another opened meanwhile. Whether it was applied.
async function loadIssue(folder, number) {
  const asked = issueAsk;
  const view = (await call({ method: "issue", project: folder, number })).issue;
  if (asked !== issueAsk) return false;
  openCard = { folder, number, view };
  renderIssueDialog();
  return true;
}

// The issue named by the address that its call did not find, or null.
let issueMissing = null;
// The Move form: one node, kept below the detail's sections.
let issueMoveForm = null;
const moveForm = () => (issueMoveForm ??= $("issue-move"));

// Opens an issue's detail from its own call, so an issue the filters hide
// opens too, and one that does not exist says so (X-1, AC-6).
// Each open or close counts: a reply for an open that was closed or
// replaced meanwhile (Back while it loads) is dropped.
let issueAsk = 0;
async function openIssueDialog(folder, number) {
  moveTarget = null;
  const asked = ++issueAsk;
  try {
    const view = (await call({ method: "issue", project: folder, number })).issue;
    if (asked !== issueAsk) return;
    openCard = { folder, number, view };
    renderIssueDialog();
    issueMissing = null;
  } catch (error) {
    if (asked !== issueAsk) return;
    openCard = null;
    issueMissing = `#${number}`;
    const form = moveForm();
    form.hidden = true;
    Views.detail($("issue-detail"), {
      title: `#${number}`,
      sections: [{ nodes: [element("p", "issue-dialog__missing", error.message)] }],
      actions: [form],
      onBack: Views.openedByLink() ? () => history.back() : null,
      onClose: issueClosed,
    });
  }
}
// Where focus goes when the issue panel closes: the issue's card on the
// Board, which a refresh may have drawn anew; on the List its row, else the
// List's search field (focusListRow, issues-list.js).
function focusIssueOpener(number) {
  if (issuesView === "list") focusListRow(number);
  else $(`issue-open-${number}`)?.focus();
}
// Closed by Close or Esc: the address loses its `sel`; focus goes back to
// where the issue was opened from.
function issueClosed() {
  issueAsk++;
  const number = openCard?.number;
  openCard = null;
  issueMissing = null;
  resetMoveForm();
  closeAddress("issues");
  if (number !== undefined) focusIssueOpener(number);
}
// Closed by the address (Back, another tab's link). Focus inside the panel
// goes to where the issue was opened from, not to a hidden node.
function closeIssuePanel() {
  issueAsk++;
  const panel = $("issue-detail");
  const hadFocus = !panel.hidden && panel.contains(document.activeElement);
  const number = openCard?.number;
  openCard = null;
  issueMissing = null;
  resetMoveForm();
  panel.hidden = true;
  if (hadFocus && number !== undefined) focusIssueOpener(number);
}

// For the Requirements tab's issue links (REQ-044): a navigation only
// (X-5), keeping the Issues tab's filters (X-4, AC-6).
function openIssue(folder, number) {
  Views.go({ ...viewState("issues"), project: folder, sel: `#${number}` }, { push: true, fromLink: true });
}


function historyItem(change) {
  const item = element("li");
  const when = new Date(change.at * 1000);
  const time = element("time", "issue-history__time", when.toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }));
  time.dateTime = when.toISOString();
  const what = change.kind === "move"
    ? `moved it from ${stateLabel(change.from)} to ${stateLabel(change.to)}`
    : change.kind === "create" ? "created it" : "edited it";
  item.append(time, " ", element("strong", null, Views.whoText(change.who)), ` ${what}`);
  if (change.result) item.append(`, result ${change.result === "pass" ? "PASS" : "NOT PASS"}`);
  for (const [label, text] of [["Note", change.note], ["Evidence", change.evidence], ["Commit", change.commit]]) {
    if (text) item.append(element("span", "issue-history__detail", `${label}: ${text}`));
  }
  return item;
}

// The open card's project folder is gone: its board is read-only (AC-9c).
function cardReadOnly() {
  return board?.projects.find((p) => p.folder === openCard?.folder)?.missing === true;
}

function renderIssueDialog() {
  const view = openCard.view;
  const missing = cardReadOnly();
  const state = element("span", "issue-dialog__state", `#${view.number} - ${stateLabel(view.state)}${missing ? " - read-only" : ""}`);
  state.id = "issue-detail-state";
  const body = [];
  if (view.blocked) {
    const blocked = element("p", "issue-dialog__blocked");
    blocked.append(badge(blockerText(view), "blocked"));
    body.push(blocked);
  }
  const facts = element("dl", "issue-facts");
  const fact = (term, value) => {
    facts.append(element("dt", null, term));
    const dd = element("dd");
    dd.append(value);
    facts.append(dd);
  };
  fact("Assigned", view.assigned ? assigneeChip(null, view.assigned) : "unassigned");
  fact("Release", view.release ?? "none");
  fact("Next step", view.next_step || "none");
  fact("Priority", String(view.priority));
  body.push(facts);
  // The cross-reference (A-1): each linked requirement with its status and
  // text, from the issue reply's requirement_links (bare ids from an older
  // bridge); a requirement the project lacks says so.
  const links = view.requirement_links?.length ? view.requirement_links : view.requirements.map((id) => ({ id, label: id }));
  let linked;
  if (links.length) {
    linked = element("ul", "issue-reqs");
    linked.dataset.qa = "issue-reqs";
    linked.append(...links.map((link) => {
      const item = element("li", "issue-reqs__item");
      item.append(reqChip(openCard.folder, link.id));
      if (link.status) item.append(badge(link.status, `req-${link.status}`));
      item.append(element("span", "issue-reqs__title", link.title ?? (view.requirement_links?.length ? "Not among this project's requirements" : "")));
      return item;
    }));
  } else {
    linked = element("p", "lane__empty", "None linked.");
  }
  let criteria;
  if (view.criteria.length) {
    criteria = element("ol", "issue-criteria");
    criteria.append(...view.criteria.map((c) => element("li", null, c)));
  } else {
    criteria = element("p", "lane__empty", "None yet: work cannot start without them.");
  }
  const changes = element("ol", "issue-history");
  changes.append(...view.history.map(historyItem));
  // The shared panel (C-5): header, fields, linked requirements, criteria,
  // history oldest first, then the Move form.
  Views.detail($("issue-detail"), {
    title: view.title,
    badges: [state],
    sections: [{ nodes: body }, ...(view.playbook ? [{ heading: "Delivery playbook", nodes: [renderPlaybook(view, missing)] }] : []), { heading: "Requirements", nodes: [linked] }, { heading: "Acceptance criteria", nodes: [criteria] }, { heading: "History", nodes: [changes] }],
    actions: [moveForm()],
    onBack: Views.openedByLink() ? () => history.back() : null,
    onClose: issueClosed,
  });
  renderMoveForm();
}

// REQ-059: persisted evidence is shown independently of message delivery.
function renderPlaybook(view, readOnly) {
  const book = view.playbook;
  const panel = element("div", "playbook");
  panel.dataset.qa = "issue-playbook";
  panel.append(element("p", null, `Configuration ${book.configuration_version}; playbook ${book.version}; source ${book.source_revision ?? "not set"}.`));
  if (view.export_warning) panel.append(element("p", "field__problem", view.export_warning));
  const steps = element("ol", "playbook__steps");
  for (const step of book.steps) {
    const definition = book.configuration.delivery.find((item) => item.id === step.id);
    const ready = view.ready_steps?.includes(step.id);
    const item = element("li", "playbook__step");
    item.append(element("strong", null, definition?.label ?? step.id), `: ${step.execution.state}${ready ? " (ready)" : ""}`);
    if (definition) item.append(element("span", "playbook__detail", `Stage ${definition.state}; target ${definition.assignee}: ${view[definition.assignee] ?? "unassigned"}${definition.required ? "; required" : "; optional"}`));
    if (step.approval_hold) item.append(element("span", "playbook__detail", `Approval hold: ${step.approval_hold}`));
    if (step.execution.actor) item.append(element("span", "playbook__detail", `Running attempt ${step.execution.attempt_version}, agent ${step.execution.actor}`));
    if (step.execution.evidence || step.execution.reason) item.append(element("span", "playbook__detail", step.execution.evidence ?? step.execution.reason));
    steps.append(item);
  }
  panel.append(steps);
  if (view.handoffs?.length) {
    panel.append(element("h4", "wf__subtitle", "Targeted handoffs"));
    const handoffs = element("ol", "playbook__steps");
    for (const handoff of view.handoffs) {
      const labels = {
        unresolved: "Missing assigned agent",
        pending: "Waiting to send",
        dispatching: "Sending; delivery not yet confirmed",
        superseded: "Superseded; will not send",
        sent: "Submitted; not work completion",
        uncertain: "Inspect delivery; do not resend",
      };
      const item = element("li", "playbook__handoff");
      item.dataset.qa = `playbook-handoff:${handoff.id}`;
      item.append(element("strong", null, handoff.step), `: ${labels[handoff.state] ?? handoff.state}`);
      item.append(element("span", "playbook__detail", `Target: ${handoff.target || "Missing assigned agent"}; sender: ${handoff.sender}`));
      item.append(element("span", "playbook__detail", `Generation ${handoff.generation}; configuration ${handoff.configuration_version}; source ${handoff.source_revision}`));
      if (handoff.message_id) item.append(element("span", "playbook__detail", `Message: ${handoff.message_id}`));
      handoffs.append(item);
    }
    panel.append(handoffs);
  }
  const events = element("details", "playbook__events");
  events.append(element("summary", null, `Execution history (${book.events.length})`));
  const history = element("ol", "playbook__history");
  for (const event of book.events) history.append(element("li", null, `v${event.version}: ${event.actor} - ${event.action}: ${event.note}`));
  events.append(history);
  panel.append(events);
  if (!readOnly) panel.append(playbookRecoveryForm(view));
  return panel;
}

function playbookRecoveryForm(view) {
  const book = view.playbook;
  const folder = openCard.folder;
  const form = element("form", "playbook__form");
  form.setAttribute("aria-label", "Update delivery playbook");
  const action = document.createElement("select");
  action.name = "action";
  action.append(new Option("Set source revision", "set_revision"), new Option("Release approval hold", "release_hold"), new Option("Interrupt running attempt", "interrupt"), new Option("Retry failed or blocked step", "retry"), new Option("Skip optional step", "skip"), new Option("Adopt current project workflow", "adopt"));
  const step = document.createElement("select");
  step.name = "step";
  step.append(...book.steps.map((item) => new Option(item.id, item.id)));
  const stepField = workflowField("Step", step);
  const revision = document.createElement("input");
  revision.name = "revision";
  revision.maxLength = 200;
  revision.value = book.source_revision ?? "";
  const revisionField = workflowField("Source revision", revision);
  const note = document.createElement("textarea");
  note.name = "note";
  note.required = true;
  note.maxLength = 4000;
  note.rows = 2;
  const status = element("p", "field__problem");
  status.setAttribute("role", "status");
  const submit = element("button", "button button--small", "Apply update");
  submit.type = "submit";
  const showFields = () => {
    stepField.hidden = ["set_revision", "adopt"].includes(action.value);
    revisionField.hidden = action.value !== "set_revision";
    revision.required = !revisionField.hidden;
  };
  action.addEventListener("change", showFields);
  form.append(element("p", "schedule-form__hint", "Source changes and workflow adoption reset execution evidence but preserve approval holds. Interrupt records a stopped attempt; it does not stop the agent process."), workflowField("Action", action), stepField, revisionField, workflowField("Reason / note (required)", note), status, submit);
  showFields();
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!form.reportValidity()) return;
    submit.disabled = true;
    status.textContent = "";
    try {
      const operation = { expected_version: book.version, action: action.value };
      if (action.value === "set_revision") operation.revision = revision.value;
      else if (action.value === "adopt") {
        const latest = await call({ method: "workflow", project: folder });
        operation.configuration_version = latest.version;
      } else {
        operation.step = step.value;
        if (["interrupt", "retry", "skip"].includes(action.value)) operation.reason = note.value;
        if (action.value === "interrupt") {
          const running = book.steps.find((item) => item.id === step.value)?.execution;
          if (running?.state !== "running") throw new Error("Choose a running step to interrupt.");
          operation.attempt_version = running.attempt_version;
        }
      }
      await call({ method: "user_update_playbook", project: folder, number: view.number, operation, note: note.value });
      if (openCard?.folder === folder && openCard.number === view.number) await loadIssue(folder, view.number);
    } catch (error) {
      status.textContent = error.message;
    } finally {
      submit.disabled = false;
    }
  });
  return form;
}

// The Move menu (AC-23): only the allowed moves, each with what its guard
// needs: the card's `moves` [{to, label, guard: [words]}] (REQ-048 AC-9).
function cardMoves(view) {
  return view.moves ?? [];
}
// What a move's guard words ask of the form: the result is fixed, evidence,
// commit and a reason are fields; the rest (criteria, owner, roles) are
// told, since the bridge checks them.
function moveNeeds(move) {
  const words = move.guard ?? [];
  const result = words.includes("result PASS") ? "pass" : words.includes("result NOT PASS") ? "not_pass" : null;
  return {
    result,
    evidence: words.includes("evidence"),
    commit: words.includes("commit"),
    reason: words.includes("reason"),
    checked: words.filter((w) => !["result PASS", "result NOT PASS", "evidence", "commit", "reason"].includes(w)),
  };
}
function renderMoveForm() {
  const view = openCard.view;
  const moves = cardReadOnly() ? [] : cardMoves(view);
  $("issue-move").hidden = moves.length === 0;
  $("issue-move-targets").replaceChildren(...moves.map((move) => {
    const button = element("button", `button button--small${move.to === moveTarget ? "" : " button--quiet"}`, `Move to ${move.label}`);
    button.type = "button";
    button.dataset.qa = `issue-move:${move.to}`;
    if (move.rules?.length) button.title = `${move.label} needs ${Workflow.ruleWords(move.rules).join(", ")}`;
    button.setAttribute("aria-pressed", String(move.to === moveTarget));
    button.addEventListener("click", () => chooseMove(move.to));
    return button;
  }));
  if (moveTarget && !moves.some((m) => m.to === moveTarget)) {
    $("issue-move-problem").textContent = `#${view.number} is now ${stateLabel(view.state)}: it cannot move to ${stateLabel(moveTarget)} from there.`;
    moveTarget = null;
  }
  $("issue-move-fields").hidden = !moveTarget;
  const target = moveTarget && moves.find((m) => m.to === moveTarget);
  if (target) renderMoveAssign(target);
}

function chooseMove(target) {
  const move = cardMoves(openCard.view).find((m) => m.to === target);
  if (!move) return;
  moveTarget = target;
  const needs = moveNeeds(move);
  const told = [needs.result ? `Result: ${needs.result === "pass" ? "PASS" : "NOT PASS"}` : "", needs.checked.length ? `Checked: ${needs.checked.join(", ")}` : "", move.rules?.length ? `${move.label} needs ${Workflow.ruleWords(move.rules).join(", ")}` : ""].filter(Boolean).join(". ");
  $("issue-move-result").textContent = told;
  $("issue-move-result").hidden = !told;
  $("issue-move-note-name").textContent = needs.reason ? "Reason" : needs.result === "not_pass" ? "Findings" : "Note";
  $("issue-move-evidence-label").hidden = !needs.evidence;
  $("issue-move-commit-label").hidden = !needs.commit;
  renderMoveAssign(move);
  $("issue-move-submit").textContent = `Move to ${move.label}`;
  $("issue-move-problem").textContent = "";
  renderMoveForm();
  $("issue-move-note").focus();
}

// A-1: the target state's rules as fields in the move (D-11): each a
// choice of the project's live sessions acting in one of the rule's roles
// (the board's roster, as the bridge checks it), preset to the current one.
// A current assignee that does not meet the rule stays listed, marked, so
// the bridge's refusal can say why.
const ASSIGNEE_LABELS = Object.fromEntries(Workflow.ASSIGNEE_FIELDS);
function renderMoveAssign(move) {
  const box = $("issue-move-assign");
  const rules = move.rules ?? [];
  box.hidden = rules.length === 0;
  const roster = sessions.filter((session) => !session.host && session.cwd === openCard.folder);
  // A redraw (the issue or the roster changed) keeps a choice still offered.
  const chosen = Object.fromEntries([...box.querySelectorAll("select")].map((s) => [s.dataset.field, s.value]));
  box.replaceChildren(...rules.map((rule) => {
    const current = openCard.view[rule.field] ?? "";
    const fits = (s) => !rule.roles.length || rule.roles.includes(sessionRole(s));
    const label = element("label", "schedule-form__field issue-move__assignee");
    label.dataset.qa = `issue-move-assign:${rule.field}`;
    const needs = rule.roles.length ? `holding ${rule.roles.join(" or ")}` : "any live session";
    label.append(`${ASSIGNEE_LABELS[rule.field]} (${needs}) `);
    const select = document.createElement("select");
    select.dataset.field = rule.field;
    select.dataset.current = current;
    const options = roster.filter(fits).map((s) => new Option(assignedLabel(s.session_id), s.session_id));
    if (current && !roster.some((s) => s.session_id === current && fits(s))) {
      options.unshift(new Option(`${assignedLabel(current)} (does not meet role)`, current));
    }
    options.unshift(new Option("Unassigned", ""));
    select.replaceChildren(...options);
    select.value = options.some((o) => o.value === chosen[rule.field]) ? chosen[rule.field] : current;
    label.append(select);
    return label;
  }));
}
// What the move assigns: each ruled field whose choice differs.
function moveAssignments() {
  const assign = {};
  for (const select of $("issue-move-assign").querySelectorAll("select")) {
    if (select.value !== select.dataset.current) assign[select.dataset.field] = select.value || null;
  }
  return assign;
}

function resetMoveForm() {
  moveTarget = null;
  $("issue-move-assign").replaceChildren();
  $("issue-move-assign").hidden = true;
  for (const id of ["issue-move-note", "issue-move-evidence", "issue-move-commit"]) $(id).value = "";
  $("issue-move-problem").textContent = "";
}

async function submitMove(event) {
  event.preventDefault();
  if (!openCard || !moveTarget) return;
  const target = moveTarget;
  const body = {
    method: "user_move_issue",
    project: openCard.folder,
    number: openCard.number,
    version: openCard.view.version,
    to: target,
    note: $("issue-move-note").value.trim(),
    evidence: $("issue-move-evidence-label").hidden ? "" : $("issue-move-evidence").value.trim(),
    commit: $("issue-move-commit-label").hidden ? "" : $("issue-move-commit").value.trim(),
  };
  const result = moveNeeds(cardMoves(openCard.view).find((m) => m.to === target) ?? {}).result;
  if (result) body.result = result;
  // A-1: assignees set together with the move, in one change.
  const assign = moveAssignments();
  if (Object.keys(assign).length) body.assign = assign;
  try {
    const moved = (await call(body)).issue;
    openCard.view = moved;
    resetMoveForm();
    renderIssueDialog();
    $("issues-note").textContent = `#${moved.number} moved to ${stateLabel(moved.state)}.`;
    refreshIssues(true);
  } catch (error) {
    if (error.status === 409) {
      // Changed meanwhile (AC-24): keep what was typed, show the current state.
      $("issue-move-problem").textContent = "Changed since you opened it. It now shows its current state; check it and move again.";
      try {
        const keep = moveTarget;
        // Closed, or another card opened meanwhile: nothing to keep.
        if (await loadIssue(openCard.folder, openCard.number)) {
          moveTarget = keep;
          renderMoveForm();
        }
      } catch (reload) {
        $("issue-move-problem").textContent = reload.message;
      }
    } else {
      // A refused check: its text as the bridge gave it.
      $("issue-move-problem").textContent = error.message;
    }
  }
}

// The workflow (REQ-048): the board's lanes come from its states; the
// Workflow pane draws it as an SVG graph from the pure layout in
// /workflow.js, with the same moves as a list beside it.
const SVG_NS = "http://www.w3.org/2000/svg";
let wfReply = null;
let wfBusy = false;
let shownWorkflow = "";

// The board's states in workflow order (REQ-048).
function boardStates() {
  return board?.states ?? [];
}
function stateLabel(id) {
  // While editing, the draft's labels (a new or relabelled state) come first.
  const drafted = wfDraft?.states.find((s) => s.id === id)?.label;
  if (drafted) return drafted;
  return boardStates().find((s) => s.id === id)?.label ?? wfReply?.workflow.states.find((s) => s.id === id)?.label ?? id;
}

async function refreshWorkflow(force = false) {
  if (wfBusy || $("tab-issues").hidden || navSelection.issues !== "workflow") return;
  const folder = board?.project ?? boardFolder();
  if (!folder) return;
  wfBusy = true;
  try {
    wfReply = await call({ method: "workflow", project: folder });
    $("wf-problem").textContent = "";
    renderWorkflowPane(force);
    renderIssuesNav();
  } catch (error) {
    $("wf-problem").textContent = `The workflow could not be read: ${error.message}`;
  } finally {
    wfBusy = false;
  }
}

function svgNode(name, attributes = {}, text) {
  const node = document.createElementNS(SVG_NS, name);
  for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, String(value));
  if (text !== undefined) node.textContent = text;
  return node;
}

// The graph as an SVG element; `problems` marks states and transitions an
// error names ({ states: Set, transitions: Set }). Every label is a text
// node (AC-11).
function drawWorkflow(workflow, problems = { states: new Set(), transitions: new Set() }) {
  const drawn = Workflow.layout(workflow);
  const svg = svgNode("svg", { xmlns: SVG_NS, viewBox: `0 0 ${drawn.width} ${drawn.height}`, width: drawn.width, height: drawn.height, role: wfDraft ? "group" : "img", "aria-labelledby": "wf-svg-title wf-svg-desc", class: "wf-svg" });
  svg.append(
    svgNode("title", { id: "wf-svg-title" }, "Issue workflow"),
    svgNode("desc", { id: "wf-svg-desc" }, `${workflow.states.length} states and ${workflow.transitions.length} transitions; the list of moves names each.`),
  );
  const defs = svgNode("defs");
  const marker = svgNode("marker", { id: "wf-arrow", viewBox: "0 0 10 10", refX: 9, refY: 5, markerWidth: 7, markerHeight: 7, orient: "auto-start-reverse" });
  marker.append(svgNode("path", { d: "M0,0 L10,5 L0,10 z", class: "wf-arrow" }));
  defs.append(marker);
  svg.append(defs);
  const edges = svgNode("g", { class: "wf-edges" });
  const labels = svgNode("g", { class: "wf-labels" });
  for (const e of drawn.edges) {
    const kind = `wf-edge${e.back ? " wf-edge--back" : ""}${e.any ? " wf-edge--any" : ""}${problems.transitions.has(e.index) ? " wf-edge--error" : ""}`;
    const path = svgNode("path", { d: e.d, class: kind, "marker-end": "url(#wf-arrow)", "data-transition": e.index });
    path.append(svgNode("title", {}, `${e.from === Workflow.ANY_OPEN ? "any open state" : stateLabel(e.from)} to ${stateLabel(e.to)}${e.label ? `: ${e.label}` : ""}`));
    if (wfDraft) makeWorkflowSelectable(path, { kind: "transition", index: e.index }, `Edit transition from ${e.from} to ${e.to}`);
    edges.append(path);
    if (e.label) labels.append(svgNode("text", { x: e.lx, y: e.ly, class: "wf-label", "text-anchor": "middle" }, e.label));
  }
  const nodes = svgNode("g", { class: "wf-nodes" });
  for (const n of drawn.nodes) {
    const kind = ["wf-node", n.start && "wf-node--start", n.final && "wf-node--final", !n.open && "wf-node--closed", n.pseudo && "wf-node--any", problems.states.has(n.id) && "wf-node--error"].filter(Boolean).join(" ");
    const group = svgNode("g", { class: kind, "data-state": n.id });
    group.append(svgNode("title", {}, n.pseudo ? "Any open state" : `${n.label} (${n.id})${n.release ? "; the release state" : ""}${n.rules?.length ? `; needs ${n.rules.join(", ")}` : ""}`));
    group.append(svgNode("rect", { x: n.x, y: n.y, width: n.w, height: n.h, rx: 8 }));
    if (n.final) group.append(svgNode("rect", { x: n.x + 3, y: n.y + 3, width: n.w - 6, height: n.h - 6, rx: 6, class: "wf-node__inner" }));
    if (n.start) group.append(svgNode("text", { x: n.x + 8, y: n.y - 6, class: "wf-tag" }, "start"));
    // A-1: what entering the state needs, and the release mark, centred
    // under the state: above it, a neighbour's tag would run into this one,
    // and the arcs of moves back pass there.
    // The layout made the node as wide as its tag (cut past TAG_MAX).
    if (n.tag) group.append(svgNode("text", { x: n.x + n.w / 2, y: n.y + n.h + 14, class: "wf-tag wf-tag--rules", "text-anchor": "middle" }, n.tag));
    const label = n.lines;
    const text = svgNode("text", { x: n.x + n.w / 2, y: n.y + n.h / 2, class: "wf-node__label", "text-anchor": "middle", "dominant-baseline": "middle" });
    label.forEach((line, k) => text.append(svgNode("tspan", { x: n.x + n.w / 2, dy: k === 0 ? (label.length > 1 ? "-0.6em" : 0) : "1.2em" }, line)));
    group.append(text);
    if (wfDraft && !n.pseudo) makeWorkflowSelectable(group, { kind: "state", index: workflow.states.findIndex((s) => s.id === n.id) }, `Edit stage ${n.label}`);
    nodes.append(group);
  }
  svg.append(edges, nodes, labels);
  return svg;
}

// REQ-059: SVG selection and native controls edit the same draft.
function makeWorkflowSelectable(node, selection, label) {
  node.setAttribute("role", "button");
  node.setAttribute("tabindex", "0");
  node.setAttribute("aria-label", label);
  const selected = wfSelection?.kind === selection.kind && wfSelection.index === selection.index;
  node.setAttribute("aria-pressed", String(selected));
  node.classList.toggle("wf-selected", selected);
  const choose = () => {
    wfSelection = selection;
    for (const item of $("wf-graph").querySelectorAll('[role="button"]')) {
      item.setAttribute("aria-pressed", String(item === node));
      item.classList.toggle("wf-selected", item === node);
    }
    renderWorkflowInspector();
  };
  node.addEventListener("click", choose);
  node.addEventListener("keydown", (event) => {
    if (!event.isComposing && ["Enter", " "].includes(event.key)) {
      event.preventDefault();
      choose();
      $("wf-inspector").querySelector("input,select,button")?.focus();
    }
  });
}

function workflowField(label, control) {
  const wrap = element("label", "wf-property");
  if (control.type === "checkbox") wrap.append(control, ` ${label}`);
  else wrap.append(element("span", "wf-property__label", label), control);
  return wrap;
}

function workflowText(value, onChange, maxLength = 100) {
  const input = document.createElement("input");
  input.value = value ?? "";
  input.maxLength = maxLength;
  input.addEventListener("change", () => { onChange(input.value); changed(); });
  return input;
}

function workflowFlag(value, onChange) {
  const input = document.createElement("input");
  input.type = "checkbox";
  input.checked = !!value;
  input.addEventListener("change", () => { onChange(input.checked); changed(true); });
  return input;
}

function renderWorkflowInspector() {
  const panel = $("wf-inspector");
  panel.hidden = !wfDraft;
  panel.replaceChildren(element("h4", "wf__subtitle", "Properties"));
  if (!wfDraft || !wfSelection) {
    panel.append(element("p", "schedule-form__hint", "Select a stage block or an arrow. The tables below provide the same controls."));
    return;
  }
  const selection = wfSelection;
  if (selection.kind === "state") {
    const state = wfDraft.states[selection.index];
    if (!state) { wfSelection = null; renderWorkflowInspector(); return; }
    panel.append(element("p", "wf-inspector__name", `Stage: ${state.id || "new"}`));
    panel.append(workflowField("Label", workflowText(state.label, (value) => {
      state.label = value;
      renderDraftRows();
    }, 40)));
    panel.append(workflowField("Open", workflowFlag(state.open, (value) => { state.open = value; })));
    panel.append(workflowField("Counts as work in progress", workflowFlag(state.wip !== false, (value) => { state.wip = value; })));
    panel.append(workflowField("Release stage", workflowFlag(state.release, (value) => {
      for (const item of wfDraft.states) item.release = item === state && value;
    })));
    panel.append(stateRules(state));
    const to = document.createElement("select");
    stateOptions(to, endpoint(wfDraft.states.find((item) => item !== state) ?? state), false);
    const connect = element("button", "button button--small", "Connect stage");
    connect.type = "button";
    connect.addEventListener("click", () => {
      wfDraft.transitions.push({ from: endpoint(state), to: to.value, guard: blankGuard() });
      wfSelection = { kind: "transition", index: wfDraft.transitions.length - 1 };
      changed(true);
    });
    panel.append(workflowField("Connect to", to), connect);
    const add = element("button", "button button--quiet button--small", "Add delivery step here");
    add.type = "button";
    add.addEventListener("click", () => addDeliveryStep(endpoint(state)));
    panel.append(add);
  } else {
    const transition = wfDraft.transitions[selection.index];
    if (!transition) { wfSelection = null; renderWorkflowInspector(); return; }
    const guard = transition.guard ?? (transition.guard = blankGuard());
    panel.append(element("p", "wf-inspector__name", `Transition ${selection.index + 1}`));
    for (const key of ["from", "to"]) {
      const select = document.createElement("select");
      stateOptions(select, transition[key], key === "from");
      select.addEventListener("change", () => { transition[key] = select.value; changed(true); });
      panel.append(workflowField(key === "from" ? "From" : "To", select));
    }
    const result = document.createElement("select");
    result.append(new Option("No result required", ""), new Option("PASS", "pass"), new Option("NOT PASS", "not_pass"));
    result.value = guard.result ?? "";
    result.addEventListener("change", () => { guard.result = result.value || null; changed(true); });
    panel.append(workflowField("Required result", result));
    const note = document.createElement("select");
    note.append(new Option("Note", "note"), new Option("Reason", "reason"));
    note.value = guard.note_label ?? "note";
    note.addEventListener("change", () => { guard.note_label = note.value; changed(true); });
    panel.append(workflowField("Ask for", note));
    panel.append(workflowField("Allowed roles (comma separated)", workflowText((guard.roles ?? []).join(", "), (value) => {
      guard.roles = value.split(",").map((part) => part.trim()).filter(Boolean);
      renderDraftRows();
    }, 4000)));
    for (const [key, label] of GUARD_FLAGS) panel.append(workflowField(label, workflowFlag(guard[key], (value) => { guard[key] = value; })));
    const remove = element("button", "button button--danger button--small", "Remove connection");
    remove.type = "button";
    remove.addEventListener("click", () => { wfDraft.transitions.splice(selection.index, 1); wfSelection = null; changed(true); });
    panel.append(remove);
  }
}

function addDeliveryStep(state) {
  let number = wfDraft.delivery.length + 1;
  while (wfDraft.delivery.some((step) => step.id === `step-${number}`)) number++;
  wfDraft.delivery.push({ id: `step-${number}`, label: "New check", state: state ?? endpoint(wfDraft.states.find((s) => s.open && !s.release && !s.start) ?? wfDraft.states[0] ?? { id: "" }), roles: [], depends_on: [], required: true, independent_of_owner: false, assignee: "owner" });
  changed(true);
  $("wf-delivery").querySelector("fieldset:last-child input")?.focus();
}

function renderDeliverySteps() {
  $("wf-delivery").replaceChildren(...(wfDraft.delivery ?? []).map((step, index) => {
    const box = element("fieldset", "wf-delivery__step");
    box.dataset.qa = `wf-delivery:${index}`;
    box.append(element("legend", null, `Step ${index + 1}`));
    for (const [key, label, limit] of [["id", "Id", 32], ["label", "Label", 100]]) {
      box.append(workflowField(label, workflowText(step[key], (value) => { step[key] = value; }, limit)));
    }
    const state = document.createElement("select");
    stateOptions(state, step.state, false);
    state.addEventListener("change", () => { step.state = state.value; changed(); });
    const assignee = document.createElement("select");
    assignee.append(...Workflow.ASSIGNEE_FIELDS.map(([value, label]) => new Option(label, value)));
    assignee.value = step.assignee;
    assignee.addEventListener("change", () => { step.assignee = assignee.value; changed(); });
    box.append(workflowField("Stage", state), workflowField("Target agent assignment", assignee));
    for (const [key, label] of [["roles", "Allowed roles (comma separated; empty allows any role)"], ["depends_on", "Prerequisite step ids (comma separated, same stage)"]]) {
      box.append(workflowField(label, workflowText((step[key] ?? []).join(", "), (value) => { step[key] = value.split(",").map((part) => part.trim()).filter(Boolean); }, 4000)));
    }
    box.append(workflowField("Required for acceptance", workflowFlag(step.required !== false, (value) => { step.required = value; })));
    box.append(workflowField("Must be independent of the issue owner", workflowFlag(step.independent_of_owner, (value) => { step.independent_of_owner = value; })));
    const remove = element("button", "button button--quiet button--small", "Remove step");
    remove.type = "button";
    remove.addEventListener("click", () => { wfDraft.delivery.splice(index, 1); changed(true); });
    box.append(remove);
    return box;
  }));
}

// The same moves as text: "Review to QA: PASS, evidence, not owner".
function workflowList(workflow) {
  return [...workflow.transitions.map((t, index) => {
    const item = element("li", "wf__move");
    item.dataset.transition = String(index);
    const from = t.from === Workflow.ANY_OPEN ? "Any open state" : stateLabel(t.from);
    const words = Workflow.guardWords(t.guard);
    item.append(element("span", "wf__pair", `${from} to ${stateLabel(t.to)}`));
    item.append(words.length ? `: ${words.join(", ")}` : ": a note");
    return item;
  }), ...workflow.states.filter((s) => s.rules?.length || s.release).map((s) => {
    // A-1: who an issue needs to enter a state; the release state.
    const item = element("li", "wf__move wf__move--state");
    item.dataset.state = s.id;
    item.append(element("span", "wf__pair", stateLabel(s.id)));
    const words = [s.release ? "the release state" : "", s.rules?.length ? `needs ${Workflow.ruleWords(s.rules).join(", ")}` : ""].filter(Boolean);
    item.append(`: ${words.join("; ")}`);
    return item;
  })];
}

async function openProjectWorkflow(folder) {
  if (wfDraft && board?.project !== folder) {
    showError(new Error("Save or cancel the current workflow edits before switching projects."));
    return;
  }
  chooseBoardFolder(folder);
  board = await call({ method: "issues", project: folder, include_closed: closedOpen });
  navSelection.issues = "workflow";
  showTab("issues");
  renderIssuesNav();
  await refreshWorkflow(true);
}

function renderWorkflowPane(force = false) {
  if (!wfReply) return;
  const key = JSON.stringify([wfReply, board?.project]);
  if (!force && key === shownWorkflow) return;
  shownWorkflow = key;
  const project = board?.projects.find((p) => p.folder === board.project);
  $("wf-title").textContent = project ? `Workflow of ${boardLabel(project, board.projects)}` : "Workflow";
  $("wf-version").textContent = wfReply.default ? "the default (REQ-043's steps)" : `version ${wfReply.version}`;
  $("wf-edit").hidden = !!project?.missing || !!wfDraft;
  $("wf-default").hidden = !!project?.missing || !wfReply.default_workflow;
  // While editing, the graph and the list show the draft (renderDraft).
  if (wfDraft) return;
  // A stored workflow that no longer validates (the bridge logs it too):
  // its errors at their place, as the editor shows them.
  const stored = { errors: wfReply.errors ?? [], warnings: wfReply.warnings ?? [] };
  $("wf-graph").replaceChildren(drawWorkflow(wfReply.workflow, problemsOf(stored)));
  $("wf-list").replaceChildren(...workflowList(wfReply.workflow));
  for (const item of $("wf-list").querySelectorAll("li")) {
    item.toggleAttribute("data-error", stored.errors.some((e) => e.transition === Number(item.dataset.transition)));
  }
  // A-1, D-14: a workflow saved before release marks has none; say so.
  const unmarked = !wfReply.workflow.states.some((s) => s.release)
    ? "No state is marked as the release state, so releases cannot be frozen or published: Edit and tick Release on one state." : "";
  $("wf-problem").textContent = stored.errors.length
    ? `This saved workflow has problems: ${stored.errors.map((e) => e.text).join("; ")}. Edit it to fix them.`
    : [stored.warnings.length ? `Note: ${stored.warnings.map((w) => w.text).join("; ")}` : "", unmarked].filter(Boolean).join(" ");
  $("wf-legend").textContent = "Thick border: where new issues start. Double border: final, no move out. Grey: not open (left out of the sessions' default list). Dashed: any open state. Arrows over the top: a move back. Under a state: the assignees an issue needs to enter it, and the release state.";
}

// The editor (REQ-048 AC-12, AC-13): a draft of the workflow, checked by
// the bridge (workflow_check) after each change; errors show in the list, at
// their row and on the graph; issues in removed states are mapped on the
// page before the save.
let wfDraft = null;
let wfBase = null; // { version, ids: Set of saved state ids }
let wfCheck = { errors: [], warnings: [], moving: {} };
let wfMoves = {};
let wfTimer = null;
let wfAsked = 0;
let wfNewKeys = 0;
let wfSelection = null;

// A new state's transitions point at its draft-local key, not at its id,
// so typing an id that passes through an existing one ("fix" on the way to
// "fixed") never moves that state's transitions (review of #12).
function endpoint(state) {
  return state._key ?? state.id;
}
// The draft as the bridge and the graph take it: keys replaced by ids.
function draftOut() {
  return Workflow.toConfiguration(wfDraft);
}
const GUARD_FLAGS = [["criteria", "criteria"], ["owner", "owner"], ["not_owner", "not owner"], ["evidence", "evidence"], ["commit", "commit"]];

function blankGuard() {
  return { note_label: "note", result: null, evidence: false, commit: false, criteria: false, owner: false, not_owner: false, roles: [] };
}

function startEditing() {
  if (!wfReply) return;
  wfDraft = JSON.parse(JSON.stringify(wfReply.workflow));
  wfDraft.delivery ??= [];
  wfSelection = null;
  wfBase = { version: wfReply.version, ids: new Set(wfReply.workflow.states.map((s) => s.id)) };
  wfMoves = {};
  wfCheck = { errors: [], warnings: [], moving: {} };
  $("wf-editor").hidden = false;
  $("wf-edit").hidden = true;
  $("wf-save-problem").textContent = "";
  $("wf-example-note").textContent = "";
  renderDraft();
  checkDraft();
  $("wf-graph").scrollIntoView({ block: "nearest" });
  $("wf-graph").querySelector('[role="button"]')?.focus();
}

function stopEditing() {
  wfDraft = null;
  wfBase = null;
  wfSelection = null;
  $("wf-inspector").hidden = true;
  $("wf-editor").hidden = true;
  renderWorkflowPane(true);
  $("wf-edit").focus();
}

// A change to the draft: redraw, then ask the bridge (debounced).
function changed(redrawRows = false) {
  if (redrawRows) {
    renderDraftRows();
    renderWorkflowInspector();
  }
  renderDraftGraph();
  clearTimeout(wfTimer);
  wfTimer = setTimeout(checkDraft, 300);
}

async function checkDraft() {
  if (!wfDraft) return;
  const ask = ++wfAsked;
  try {
    const reply = await call({ method: "workflow_check", project: board.project, workflow: draftOut(), moves: wfMoves });
    if (ask !== wfAsked || !wfDraft) return;
    wfCheck = { errors: reply.errors ?? [], warnings: reply.warnings ?? [], moving: reply.moving ?? {}, issue_versions: reply.issue_versions };
  } catch (error) {
    if (ask !== wfAsked) return;
    wfCheck = { errors: [{ text: error.message }], warnings: [], moving: {} };
  }
  renderChecks();
}

function problemsOf(check) {
  return {
    states: new Set(check.errors.filter((e) => e.state).map((e) => e.state)),
    transitions: new Set(check.errors.filter((e) => Number.isInteger(e.transition)).map((e) => e.transition)),
  };
}

function renderDraftGraph() {
  const out = draftOut();
  $("wf-graph").replaceChildren(drawWorkflow(out, problemsOf(wfCheck)));
  $("wf-list").replaceChildren(...workflowList(out));
}

function renderDraft() {
  renderDraftRows();
  renderDraftGraph();
  renderChecks();
  renderWorkflowInspector();
}

function stateOptions(select, value, withAny) {
  const options = wfDraft.states.map((s) => new Option(s.label ? `${s.label} (${s.id || "new"})` : s.id || "(new state)", endpoint(s)));
  if (withAny) options.unshift(new Option("Any open state", Workflow.ANY_OPEN));
  select.replaceChildren(...options);
  select.value = value;
}

function labelled(control, text) {
  control.setAttribute("aria-label", text);
  return control;
}

function cellWith(...nodes) {
  const td = document.createElement("td");
  td.append(...nodes);
  return td;
}

function renderDraftRows() {
  const final = Workflow.finals(draftOut());
  const counts = wfReply?.counts ?? {};
  $("wf-states").replaceChildren(...wfDraft.states.map((state, index) => {
    const row = document.createElement("tr");
    row.dataset.state = state.id;
    row.dataset.qa = `wf-state:${index}`;
    // A saved state's id is fixed; only a state added in this draft (it has
    // a draft-local key) takes a typed id, also after a 409 reload.
    const id = labelled(document.createElement("input"), `Id of state ${index + 1}`);
    id.value = state.id;
    id.readOnly = !state._key;
    id.dataset.qa = "wf-state-id";
    id.spellcheck = false;
    id.autocomplete = "off";
    id.addEventListener("input", () => {
      // Only this state changes: its transitions follow its key.
      state.id = id.value.trim();
      row.dataset.state = state.id;
      changed();
    });
    id.addEventListener("change", () => renderDraftRows());
    const label = labelled(document.createElement("input"), `Label of ${state.id || `state ${index + 1}`}`);
    label.value = state.label;
    label.maxLength = 40;
    label.dataset.qa = "wf-state-label";
    label.addEventListener("input", () => {
      state.label = label.value;
      changed();
    });
    const start = labelled(document.createElement("input"), `${state.label || state.id} is the start`);
    start.type = "radio";
    start.name = "wf-start";
    start.checked = !!state.start;
    start.addEventListener("change", () => {
      for (const s of wfDraft.states) s.start = s === state;
      changed(true);
    });
    const open = labelled(document.createElement("input"), `${state.label || state.id} is open`);
    open.type = "checkbox";
    open.checked = !!state.open;
    open.addEventListener("change", () => {
      state.open = open.checked;
      changed(true);
    });
    // A-1: at most one release state; ticking one unticks the others.
    const release = labelled(document.createElement("input"), `${state.label || state.id} is the release state`);
    release.type = "checkbox";
    release.checked = !!state.release;
    release.dataset.qa = "wf-state-release";
    release.addEventListener("change", () => {
      for (const s of wfDraft.states) s.release = s === state ? release.checked : false;
      changed(true);
    });
    const remove = element("button", "button button--quiet button--small", "Remove");
    remove.type = "button";
    remove.dataset.qa = "wf-state-remove";
    remove.setAttribute("aria-label", `Remove ${state.label || state.id || "this state"}`);
    remove.addEventListener("click", () => {
      const end = endpoint(state);
      wfDraft.states.splice(index, 1);
      wfDraft.transitions = wfDraft.transitions.filter((t) => t.from !== end && t.to !== end);
      wfSelection = null;
      changed(true);
    });
    const problem = element("span", "wf-row__problem");
    problem.dataset.qa = "wf-row-problem";
    row.append(
      cellWith(id),
      cellWith(label, problem, stateRules(state)),
      cellWith(start),
      cellWith(open),
      cellWith(release),
      cellWith(element("span", "wf-row__final", final.has(state.id) ? "final" : "")),
      cellWith(String(counts[state.id] ?? 0)),
      cellWith(remove),
    );
    return row;
  }));
  $("wf-transitions").replaceChildren(...wfDraft.transitions.map((transition, index) => {
    const row = document.createElement("tr");
    row.dataset.transition = String(index);
    row.dataset.qa = `wf-transition:${index}`;
    const guard = transition.guard ?? (transition.guard = blankGuard());
    const name = `transition ${index + 1}`;
    const from = labelled(document.createElement("select"), `From, ${name}`);
    stateOptions(from, transition.from, true);
    from.addEventListener("change", () => {
      transition.from = from.value;
      changed(true);
    });
    const to = labelled(document.createElement("select"), `To, ${name}`);
    stateOptions(to, transition.to, false);
    to.addEventListener("change", () => {
      transition.to = to.value;
      changed(true);
    });
    const note = labelled(document.createElement("select"), `Note asked as, ${name}`);
    note.append(new Option("note", "note"), new Option("reason", "reason"));
    note.value = guard.note_label ?? "note";
    note.addEventListener("change", () => {
      guard.note_label = note.value;
      changed();
    });
    const result = labelled(document.createElement("select"), `Result, ${name}`);
    result.append(new Option("none", ""), new Option("PASS", "pass"), new Option("NOT PASS", "not_pass"));
    result.value = guard.result ?? "";
    result.addEventListener("change", () => {
      guard.result = result.value || null;
      changed();
    });
    const needs = element("span", "wf-needs");
    for (const [key, text] of GUARD_FLAGS) {
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = !!guard[key];
      box.dataset.qa = `wf-guard-${key}`;
      box.addEventListener("change", () => {
        guard[key] = box.checked;
        changed();
      });
      const wrap = element("label", "wf-needs__item");
      wrap.append(box, ` ${text}`);
      needs.append(wrap);
    }
    const roles = labelled(document.createElement("input"), `Roles allowed, ${name}`);
    roles.value = (guard.roles ?? []).join(", ");
    roles.placeholder = "any session";
    roles.spellcheck = false;
    roles.addEventListener("input", () => {
      guard.roles = roles.value.split(",").map((r) => r.trim()).filter(Boolean);
      changed();
    });
    const remove = element("button", "button button--quiet button--small", "Remove");
    remove.type = "button";
    remove.dataset.qa = "wf-transition-remove";
    remove.setAttribute("aria-label", `Remove ${name}`);
    remove.addEventListener("click", () => {
      wfDraft.transitions.splice(index, 1);
      changed(true);
    });
    const problem = element("span", "wf-row__problem");
    problem.dataset.qa = "wf-row-problem";
    row.append(cellWith(from), cellWith(to, problem), cellWith(note), cellWith(result), cellWith(needs), cellWith(roles), cellWith(remove));
    return row;
  }));
  renderDeliverySteps();
}

// The roles a rule may name: the role book's, and the built-in root.
function ruleRoles() {
  const names = roleBook.roles.map((r) => r.name);
  return names.includes("root") ? names : [...names, "root"];
}

// A state's assignment rules (A-1) in its row: each a field and the roles
// its session must hold (none ticked: any live session), and "Add rule".
// The start state takes none: issues are created there without a move.
function stateRules(state) {
  const box = element("div", "wf-rules");
  box.dataset.qa = "wf-rules";
  const rules = state.rules ?? (state.rules = []);
  const name = state.label || state.id || "this state";
  rules.forEach((rule, index) => {
    const line = element("div", "wf-rule");
    line.dataset.qa = `wf-rule:${index}`;
    line.dataset.rule = String(index);
    const field = labelled(document.createElement("select"), `Assignee field, rule ${index + 1} of ${name}`);
    field.dataset.qa = "wf-rule-field";
    field.append(...Workflow.ASSIGNEE_FIELDS.map(([value, text]) => new Option(text, value)));
    field.value = rule.field;
    field.addEventListener("change", () => {
      rule.field = field.value;
      changed();
    });
    // The roles as checkboxes in a disclosure, so a row stays one line.
    const roles = element("details", "wf-rule__roles");
    const summary = element("summary", "wf-rule__summary", rule.roles.length ? rule.roles.join(" or ") : "any session");
    summary.dataset.qa = "wf-rule-roles";
    roles.append(summary);
    const known = ruleRoles();
    for (const role of [...known, ...rule.roles.filter((r) => !known.includes(r))]) {
      const box = document.createElement("input");
      box.type = "checkbox";
      box.value = role;
      box.checked = rule.roles.includes(role);
      box.dataset.qa = `wf-rule-role:${role}`;
      box.addEventListener("change", () => {
        rule.roles = box.checked ? [...rule.roles, role] : rule.roles.filter((r) => r !== role);
        summary.textContent = rule.roles.length ? rule.roles.join(" or ") : "any session";
        changed();
      });
      const item = element("label", "wf-rule__role");
      item.append(box, ` ${role}${known.includes(role) ? "" : " (no such role)"}`);
      roles.append(item);
    }
    const remove = element("button", "button button--quiet button--small", "Remove");
    remove.type = "button";
    remove.dataset.qa = "wf-rule-remove";
    remove.setAttribute("aria-label", `Remove rule ${index + 1} of ${name}`);
    remove.addEventListener("click", () => {
      rules.splice(index, 1);
      changed(true);
    });
    const problem = element("span", "wf-row__problem wf-rule__problem");
    problem.dataset.qa = "wf-rule-problem";
    line.append(field, roles, remove, problem);
    box.append(line);
  });
  const add = element("button", "button button--quiet button--small wf-rules__add", "Add rule");
  add.type = "button";
  add.dataset.qa = "wf-rule-add";
  add.setAttribute("aria-label", `Add an assignment rule to ${name}`);
  // A field not yet ruled in this state, else the first (the bridge says
  // a field is listed twice).
  const free = Workflow.ASSIGNEE_FIELDS.map(([f]) => f).find((f) => !rules.some((r) => r.field === f));
  add.disabled = !!state.start || !free;
  add.title = state.start ? "The start state carries no rules: issues are created there without a move." : !free ? "Every field already has a rule here." : "";
  add.addEventListener("click", () => {
    rules.push({ field: free, roles: [] });
    changed(true);
  });
  box.append(add);
  return box;
}

// Errors (and warnings) at their place: the list, the row, the graph.
function renderChecks() {
  const { errors, warnings, moving } = wfCheck;
  const list = element("ul", "wf-editor__list");
  for (const e of errors) list.append(element("li", "wf-editor__error", e.text));
  for (const w of warnings) list.append(element("li", "wf-editor__warning", `Note: ${w.text}`));
  $("wf-errors").replaceChildren(...(errors.length || warnings.length ? [list] : [element("p", "wf-editor__ok", "No problems: the workflow can be saved.")]));
  for (const row of $("wf-states").querySelectorAll("tr")) {
    const mine = errors.filter((e) => e.state && e.state === row.dataset.state && !Number.isInteger(e.rule)).map((e) => e.text);
    row.toggleAttribute("data-error", mine.length > 0 || errors.some((e) => e.state === row.dataset.state && Number.isInteger(e.rule)));
    row.querySelector(":scope > td > .wf-row__problem").textContent = mine.join("; ");
    // A-1: a rule's error (and warning) at that rule.
    for (const line of row.querySelectorAll(".wf-rule")) {
      const at = (p) => p.state === row.dataset.state && p.rule === Number(line.dataset.rule);
      const said = [...errors.filter(at).map((e) => e.text), ...warnings.filter(at).map((w) => `Note: ${w.text}`)];
      line.toggleAttribute("data-error", errors.some(at));
      line.toggleAttribute("data-warning", warnings.some(at));
      line.querySelector(".wf-rule__problem").textContent = said.join("; ");
    }
  }
  for (const row of $("wf-transitions").querySelectorAll("tr")) {
    const mine = errors.filter((e) => e.transition === Number(row.dataset.transition)).map((e) => e.text);
    row.toggleAttribute("data-error", mine.length > 0);
    row.querySelector(".wf-row__problem").textContent = mine.join("; ");
  }
  for (const item of $("wf-list").querySelectorAll("li")) {
    item.toggleAttribute("data-error", errors.some((e) => e.transition === Number(item.dataset.transition)));
  }
  renderDraftGraph();
  // Removed states that hold issues (AC-13): where their issues go. Taken
  // from the saved workflow's counts and the draft (so they show at once),
  // and from the check's `moving`.
  const removed = removedWithIssues(moving);
  $("wf-moving").hidden = removed.length === 0;
  $("wf-moving-rows").replaceChildren(...removed.map(([id, count]) => {
    const row = element("label", "wf-moving__row");
    row.dataset.qa = `wf-moving:${id}`;
    const select = document.createElement("select");
    select.dataset.qa = "wf-moving-to";
    select.append(new Option("Choose a state", ""), ...wfDraft.states.filter((s) => s.id).map((s) => new Option(s.label || s.id, s.id)));
    select.value = wfMoves[id] ?? "";
    select.addEventListener("change", () => {
      if (select.value) wfMoves[id] = select.value;
      else delete wfMoves[id];
      // The bridge checks the mapping too.
      clearTimeout(wfTimer);
      wfTimer = setTimeout(checkDraft, 150);
    });
    row.append(`${count} ${count === 1 ? "issue" : "issues"} in ${stateLabel(id)} move to `, select);
    return row;
  }));
  for (const id of Object.keys(wfMoves)) if (!removed.some(([r]) => r === id)) delete wfMoves[id];
  $("wf-save").disabled = false;
}

// [id, count] of each saved state the draft removes that holds issues.
function removedWithIssues(moving = wfCheck.moving) {
  const kept = new Set(wfDraft.states.map((s) => s.id));
  const counts = { ...(wfReply?.counts ?? {}), ...moving };
  return Object.entries(counts).filter(([id, n]) => n > 0 && !kept.has(id) && wfBase.ids.has(id));
}

// A-1, D-9: the example rules as a one-click start; saved only with Save.
function useExampleRules() {
  if (!wfDraft) return;
  const { states, changed: ids } = Workflow.withExampleRules(wfDraft.states);
  wfDraft.states = states;
  $("wf-example-note").textContent = ids.length
    ? `Example rules set on ${ids.map((id) => stateLabel(id)).join(", ")}. Save to keep them.`
    : "This workflow has none of the example's states (in-progress, review, qa).";
  changed(true);
}

async function saveWorkflow(event) {
  event.preventDefault();
  if (!wfDraft) return;
  const unmapped = removedWithIssues().filter(([id]) => !wfMoves[id]);
  if (unmapped.length) {
    $("wf-save-problem").textContent = `Choose where the issues of ${unmapped.map(([id]) => stateLabel(id)).join(", ")} go.`;
    $("wf-moving-rows").querySelector("select")?.focus();
    return;
  }
  try {
    wfReply = await call({ method: "user_save_workflow", project: board.project, version: wfBase.version, workflow: draftOut(), moves: wfMoves, ...(wfCheck.issue_versions ? { issue_versions: wfCheck.issue_versions } : {}) });
    $("issues-note").textContent = `Workflow saved (version ${wfReply.version}).`;
    stopEditing();
    refreshIssues(true);
  } catch (error) {
    if (error.status === 409) {
      // Changed meanwhile: keep the edits, take the new version, say so.
      try {
        const current = await call({ method: "workflow", project: board.project });
        wfBase = { version: current.version, ids: new Set(current.workflow.states.map((s) => s.id)) };
        wfReply = current;
        $("wf-save-problem").textContent = `The workflow changed meanwhile (now version ${current.version}). Your edits are kept; save again to replace it.`;
        // The other save may hold issues in states this draft lacks: show
        // their mapping now and check the draft against the new version.
        renderDraftRows();
        renderChecks();
        checkDraft();
      } catch (reload) {
        $("wf-save-problem").textContent = `${error.message}. ${reload.message}`;
      }
    } else {
      $("wf-save-problem").textContent = `Not saved: ${error.message}`;
    }
  }
}

// "Save as SVG" (AC-14): the drawing with its colours written into it, so
// the file looks the same outside the page.
const WF_SVG_STYLE = ".wf-node rect{fill:#fff;stroke:#5f6b76;stroke-width:1.5}.wf-node--start rect{stroke:#1f6feb;stroke-width:3}.wf-node--closed rect{fill:#eef1f4}.wf-node--any rect{stroke-dasharray:5 4;fill:#fff}.wf-node__inner{fill:none}.wf-node__label,.wf-tag{font:13px -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;fill:#1d2125}.wf-tag{font-size:11px;fill:#5f6b76}.wf-tag--rules{fill:#8250df;font-weight:600}.wf-edge{fill:none;stroke:#5f6b76;stroke-width:1.5}.wf-edge--back{stroke-dasharray:6 4}.wf-arrow{fill:#5f6b76}.wf-label{font:11px -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;fill:#1d2125;paint-order:stroke;stroke:#fff;stroke-width:4px;stroke-linejoin:round}";
function saveWorkflowSvg() {
  const svg = $("wf-graph").querySelector("svg");
  if (!svg) return;
  const copy = svg.cloneNode(true);
  copy.insertBefore(svgNode("style", {}, WF_SVG_STYLE), copy.firstChild);
  const text = `<?xml version="1.0" encoding="UTF-8"?>\n${new XMLSerializer().serializeToString(copy)}`;
  const url = URL.createObjectURL(new Blob([text], { type: "image/svg+xml" }));
  const name = (board?.projects.find((p) => p.folder === board.project)?.name ?? "project").replace(/[^A-Za-z0-9._-]/g, "-");
  Object.assign(document.createElement("a"), { href: url, download: `workflow-${name}.svg` }).click();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
  $("wf-problem").textContent = "";
}

document.addEventListener("DOMContentLoaded", () => {
  $("wf-save-svg").addEventListener("click", saveWorkflowSvg);
  $("wf-edit").addEventListener("click", startEditing);
  $("wf-default").addEventListener("click", () => {
    if (!wfReply?.default_workflow) return;
    if (!wfDraft) startEditing();
    wfDraft = structuredClone(wfReply.default_workflow);
    wfDraft.delivery ??= [];
    wfSelection = null;
    wfMoves = {};
    renderDraft();
    checkDraft();
    $("wf-save-problem").textContent = "Default workflow loaded as a draft. Save to use it for this project.";
  });
  $("wf-cancel").addEventListener("click", stopEditing);
  $("wf-editor").addEventListener("submit", saveWorkflow);
  $("wf-example-rules").addEventListener("click", useExampleRules);
  $("wf-add-state").addEventListener("click", () => {
    wfDraft.states.push({ _key: `~new${++wfNewKeys}`, id: "", label: "", start: false, open: true });
    changed(true);
    $("wf-states").querySelector("tr:last-child input")?.focus();
  });
  $("wf-add-delivery").addEventListener("click", () => addDeliveryStep());
  $("wf-add-transition").addEventListener("click", () => {
    const first = wfDraft.states[0] ? endpoint(wfDraft.states[0]) : "";
    wfDraft.transitions.push({ from: first, to: first, guard: blankGuard() });
    changed(true);
    $("wf-transitions").querySelector("tr:last-child select")?.focus();
  });
  $("issues-owner").addEventListener("change", (event) => {
    boardOwner = event.target.value;
    renderBoard(true);
    writeView("issues");
  });
  $("issues-release").addEventListener("change", (event) => {
    boardRelease = event.target.value;
    renderBoard(true);
    writeView("issues");
  });
  $("issue-move").addEventListener("submit", submitMove);
  $("issue-move-cancel").addEventListener("click", () => {
    resetMoveForm();
    renderMoveForm();
  });
  setInterval(() => refreshIssues(), 2000);
  setInterval(() => refreshWorkflow(), 5000);
  // Last, once every tab's controls are wired: the address's view, then
  // each Back and Forward (REQ-054 C-3).
  Views.onState(applyView);
  viewsStarted = true;
});

// Phone access (Peers tab): the HTTPS listener for the phone app, its
// trust profile, pairing with a one-time offer, and the paired phones.
let phones = null;
let phonesBusy = false;
let shownPhones = "";
// The LAN address whose links the pane shows; the default route's unless the user picks another.
let phoneAddress = null;

// A QR matrix (one string per row, "1" dark) as SVG with a 4-module margin.
function qrSvg(rows) {
  const ns = "http://www.w3.org/2000/svg";
  const size = rows.length + 8;
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", `0 0 ${size} ${size}`);
  svg.setAttribute("shape-rendering", "crispEdges");
  svg.setAttribute("role", "img");
  const back = document.createElementNS(ns, "rect");
  for (const [k, v] of [["width", size], ["height", size], ["fill", "#fff"]]) back.setAttribute(k, v);
  svg.append(back);
  rows.forEach((row, y) => {
    [...row].forEach((bit, x) => {
      if (bit !== "1") return;
      const r = document.createElementNS(ns, "rect");
      for (const [k, v] of [["x", x + 4], ["y", y + 4], ["width", 1], ["height", 1], ["fill", "#000"]]) r.setAttribute(k, v);
      svg.append(r);
    });
  });
  return svg;
}

function since(seconds) {
  return seconds ? new Date(seconds * 1000).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }) : "never";
}

function offerStateText(offer) {
  const s = offer.state.state;
  if (s === "waiting") return `Waiting for a phone. The code expires in ${offer.expires_in} s.`;
  if (s === "scanned") return "A phone is asking to pair.";
  if (s === "confirmed") return "A phone confirmed the code and asks to pair.";
  if (s === "paired") return "Paired.";
  if (s === "declined") return "You declined that phone. Start again to pair another one.";
  if (s === "expired") return "The code expired. Start again to pair a phone.";
  if (s === "failed") return "A wrong code was typed; that code is used up. Start again.";
  return "";
}

// REQ-036 A-1: a phone that keeps refusing this laptop's certificate. A
// dismissed hint stays hidden in this browser until a new one starts at that
// address (another `since`); without storage, for this page load only.
const TRUST_DISMISSED_KEY = "session-bridge:trust-dismissed";
// The stored list of dismissed hints; any other stored value (a number, an
// object, broken JSON, entries that are not text) counts as none, so the page
// always loads.
function readDismissedTrust() {
  try {
    const stored = JSON.parse(localStorage.getItem(TRUST_DISMISSED_KEY) ?? "[]");
    return Array.isArray(stored) ? stored.filter((key) => typeof key === "string") : [];
  } catch {
    return []; // storage blocked or unreadable: nothing was dismissed
  }
}
const dismissedTrust = new Set(readDismissedTrust());
function trustKey(hint) {
  return `${hint.address}@${hint.since}`;
}
function dismissTrust(hint) {
  dismissedTrust.add(trustKey(hint));
  try {
    localStorage.setItem(TRUST_DISMISSED_KEY, JSON.stringify([...dismissedTrust].slice(-32)));
  } catch {
    // Storage blocked: the hint stays dismissed for this page only.
  }
  shownPhones = null;
  renderPhones();
}
function renderTrustHints() {
  const hints = (phones.trust_hints ?? []).filter((hint) => !dismissedTrust.has(trustKey(hint)));
  $("phones-trust").hidden = hints.length === 0;
  $("phones-trust").replaceChildren(...hints.map((hint) => {
    const row = element("div", "phones__trust-hint");
    row.dataset.qa = "phones-trust-hint";
    // The address is text, never markup.
    const text = element("span", "phones__text", `A phone at ${hint.address} does not trust this laptop's certificate. Install the profile again (Phones > Download profile), or switch the phone to no-certificate mode.`);
    const dismiss = element("button", "button button--quiet", "Dismiss");
    dismiss.type = "button";
    dismiss.dataset.qa = "phones-trust-dismiss";
    dismiss.addEventListener("click", () => dismissTrust(hint));
    row.append(text, dismiss);
    return row;
  }));
}

function renderPhones() {
  if (!phones) return;
  const addresses = phones.addresses ?? (phones.address ? [phones.address] : []);
  if (!addresses.includes(phoneAddress)) phoneAddress = addresses[0] ?? null;
  const key = JSON.stringify([phones, phoneAddress]);
  if (key === shownPhones) return;
  shownPhones = key;
  // REQ-047: "no_certificate" (plain HTTP, sealed requests) or "certificate"
  // (REQ-036); a bridge without the field shows no choice.
  const plain = phones.mode === "no_certificate";
  $("phones-mode").hidden = phones.mode === undefined;
  if (!$("phones-mode-dialog").open) {
    for (const radio of document.querySelectorAll('input[name="phones-mode"]')) radio.checked = radio.value === phones.mode;
  }
  $("phones-port").placeholder = plain ? "47822" : "47821";
  $("phones-toggle").textContent = phones.enabled ? "Turn phone access off" : "Turn phone access on";
  $("phones-toggle").dataset.enabled = String(phones.enabled);
  $("phones-toggle").classList.toggle("button--quiet", phones.enabled);
  if (document.activeElement !== $("phones-port")) $("phones-port").value = phones.port ?? "";
  $("phones-status").textContent = !phones.enabled ? "Phone access is off."
    : phones.problem ? `Not listening: ${phones.problem}`
    : phones.listening ? `Listening on ${plain ? "http" : "https"}://${phoneAddress ?? phones.host}:${phones.port}.`
    : "Starting...";
  renderTrustHints();
  const ready = phones.enabled && phones.listening;
  // Several addresses (Wi-Fi and Ethernet, a VPN): the user picks the phone's network.
  $("phones-addresses").hidden = !ready || addresses.length < 2;
  $("phones-address-picks").replaceChildren(...(ready && addresses.length > 1 ? addresses.map((address) => {
    const pick = element("button", `button ${address === phoneAddress ? "" : "button--quiet"}`.trim(), address);
    pick.type = "button";
    pick.setAttribute("aria-pressed", String(address === phoneAddress));
    pick.addEventListener("click", () => { phoneAddress = address; renderPhones(); });
    return pick;
  }) : []));
  // The links for the chosen address, falling back to the first ones.
  const linkFor = (links, url, qr) => links?.find((l) => l.address === phoneAddress) ?? { url, qr };
  // No certificate mode has nothing to install: pairing is the only step.
  $("phones-step1").hidden = !ready || plain;
  $("phones-step2").hidden = !ready;
  $("phones-step2-title").textContent = plain ? "Pair a phone" : "2. Pair a phone";
  if (ready && !plain) {
    const profile = linkFor(phones.profile_links, phones.profile_url, phones.profile_qr);
    $("phones-profile-qr").replaceChildren(...(profile.qr ? [qrSvg(profile.qr)] : []));
    // A link only for an http(s) address; its text is the address itself.
    const link = $("phones-profile-link");
    const url = profile.url ?? "";
    link.textContent = url || "(no network address)";
    if (/^https?:\/\//.test(url)) link.href = url;
    else link.removeAttribute("href");
    $("phones-fingerprint").textContent = phones.fingerprint_short ?? "";
    $("phones-fingerprint-full").textContent = phones.fingerprint ? `Full fingerprint: ${phones.fingerprint}` : "";
  }
  const offer = phones.offer;
  $("phones-offer-box").hidden = !ready || !offer;
  if (ready && offer) {
    // No certificate mode: once both sides confirmed the code it is used,
    // so only the accept question stays.
    const open = offer.state.state === "waiting" || (!plain && offer.state.state === "scanned");
    const pairing = linkFor(offer.links, offer.url, offer.qr);
    $("phones-offer-qr").replaceChildren(...(open && pairing.qr ? [qrSvg(pairing.qr)] : []));
    $("phones-offer-qr").hidden = !open;
    $("phones-offer-code").textContent = open ? offer.code : "";
    // Once the offer has ended, only its outcome is shown.
    $("phones-offer-hint").textContent = plain
      ? "Scan with the phone's camera: the page it opens pairs the phone. The code, and this laptop's fingerprint the phone checks:"
      : "Scan with the phone, or type this code in the session-bridge app on its Home Screen:";
    $("phones-offer-hint").hidden = !open;
    $("phones-offer-code").hidden = !open;
    $("phones-offer-fingerprint").textContent = plain && open ? `Laptop fingerprint: ${offer.fingerprint ?? ""}` : "";
    $("phones-offer-fingerprint").hidden = !plain || !open;
    $("phones-offer-state").textContent = offerStateText(offer);
    const asking = offer.state.state === (plain ? "confirmed" : "scanned");
    $("phones-confirm").hidden = !asking;
    // The name is the phone's own claim; the key is what to compare.
    if (asking) {
      $("phones-confirm-text").textContent = plain
        ? `Pair the phone "${offer.state.device_name}" with fingerprint ${groupBy4(offer.state.key)}? Accept only if the phone you are holding shows the same fingerprint. On a network you don't trust, use certificate mode.`
        : `Pair the phone with key ${offer.state.key}? It calls itself "${offer.state.device_name}". Accept only if the phone you are holding shows this key.`;
    }
  }
  $("phones-risk").hidden = !plain;
  const devices = phones.devices ?? [];
  $("phones-empty").hidden = devices.length > 0;
  $("phones-devices").hidden = devices.length === 0;
  const pairedNow = offer?.state.state === "paired" ? offer.state.device_id : null;
  $("phones-send-head").hidden = !plain;
  $("phones-send-hint").hidden = !plain || devices.length === 0;
  $("phones-devices-body").replaceChildren(...devices.map((d) => {
    const row = document.createElement("tr");
    if (d.id === pairedNow) row.className = "phones__new";
    row.append(cell(d.name), cell(plain ? groupBy4(d.phone_id ?? "") : d.key, "mono"), cell(since(d.paired_at)), cell(d.last_seen ? `${since(d.last_seen)}${d.last_address ? `, ${d.last_address}` : ""}` : "never"), cell(String(d.sessions ?? 0)));
    if (plain) row.append(sendAsUserCell(d));
    const actions = document.createElement("td");
    row.dataset.qa = `phone:${d.id}`;
    const unpair = element("button", "button button--danger schedule__action", "Unpair");
    unpair.dataset.qa = "phone-unpair";
    unpair.type = "button";
    unpair.addEventListener("click", () => unpairPhone(d));
    actions.append(unpair);
    row.append(actions);
    return row;
  }));
  $("phones-hint").textContent = plain
    ? `Up to ${phones.max_devices ?? 5} phones. Phones reach this bridge on the local network over plain HTTP; every request and reply is signed and encrypted. A phone writes as you only where you allow it above, and never as an approval. Unpair a phone you no longer use.`
    : `Up to ${phones.max_devices ?? 5} phones. Phones reach this bridge on the local network over HTTPS with this bridge's own certificate. A paired phone writes as you, never as an approval. Unpair a phone you no longer use.`;
  renderPeersNav();
}

const groupBy4 = (text) => (text.match(/.{1,4}/g) ?? []).join(" ");

// REQ-047 D-3: whether a phone in no-certificate mode may send as the user;
// off by default, its risk in #phones-send-hint.
function sendAsUserCell(device) {
  const td = document.createElement("td");
  const input = document.createElement("input");
  input.type = "checkbox";
  input.setAttribute("switch", "");
  input.checked = device.send_as_user === true;
  input.dataset.qa = "phone-send-as-user";
  input.setAttribute("aria-label", `Send messages as you from ${device.name}`);
  input.setAttribute("aria-describedby", "phones-send-hint");
  input.addEventListener("change", () => phonesCall(
    { method: "phone_send_as_user", device_id: device.id, enabled: input.checked },
    input.checked ? `${device.name} may now send messages as you.` : `${device.name} can no longer send messages as you.`,
  ));
  td.append(input);
  return td;
}

const MODE_NAMES = { no_certificate: "No certificate", certificate: "Certificate (strongest)" };

// M-3: a mode change unpairs every phone, so it waits for a confirmation in
// the page; until then the current mode stays selected.
function askPhoneMode(mode) {
  if (!phones || mode === phones.mode) return;
  const dialog = $("phones-mode-dialog");
  dialog.dataset.mode = mode;
  $("phones-mode-dialog-title").textContent = `Switch to ${MODE_NAMES[mode]}?`;
  dialog.showModal();
}
function phoneModeClosed() {
  const dialog = $("phones-mode-dialog");
  const choice = dialog.returnValue;
  dialog.returnValue = "";
  const mode = dialog.dataset.mode;
  if (choice === "switch" && phones) {
    phonesCall({ method: "phone_mode", mode, from: phones.mode }, `Switched to ${MODE_NAMES[mode]}. Pair your phones again.`);
  } else {
    for (const radio of document.querySelectorAll('input[name="phones-mode"]')) radio.checked = radio.value === phones?.mode;
  }
}

// X-1, AC-18: in no-certificate mode the risk is shown before phone access
// goes on; the text is the one under "No certificate mode".
function askPhonesOn(turnOn) {
  const dialog = $("phones-risk-dialog");
  $("phones-risk-dialog-body").replaceChildren($("phones-risk-text").cloneNode(true));
  $("phones-risk-dialog-body").firstElementChild.removeAttribute("id");
  dialog.onclose = () => {
    const choice = dialog.returnValue;
    dialog.returnValue = "";
    if (choice === "on") turnOn();
  };
  dialog.showModal();
}

async function phonesCall(body, done) {
  try {
    phones = (await call(body)).phones;
    renderPhones();
    if (done) $("phones-note").textContent = done;
    showError(null);
  } catch (error) {
    // A refused change shows the bridge's last state again, so a control
    // the user moved (the send-as-you switch) never shows what is not so.
    shownPhones = "";
    renderPhones();
    $("phones-note").textContent = error.message;
    showError(error);
  }
}

async function refreshPhones() {
  if (phonesBusy || $("tab-peers").hidden) return;
  phonesBusy = true;
  try {
    phones = (await call({ method: "phones" })).phones;
    renderPhones();
  } catch (error) {
    showError(error);
  } finally {
    phonesBusy = false;
  }
}

function togglePhones(event) {
  event.preventDefault();
  const enabled = $("phones-toggle").dataset.enabled !== "true";
  const port = Number($("phones-port").value.trim());
  const body = { method: "phone_access", enabled };
  if (enabled && port) body.port = port;
  const go = () => phonesCall(body, enabled ? "Phone access on." : "Phone access off.");
  if (enabled && phones?.mode === "no_certificate") askPhonesOn(go);
  else go();
}

function unpairPhone(device) {
  if (!confirm(`Unpair ${device.name}? It can no longer reach this bridge until you pair it again.`)) return;
  phonesCall({ method: "phone_unpair", device_id: device.id }, `${device.name} unpaired.`);
}

function confirmPhone(accept) {
  const offer = phones?.offer;
  if (!offer) return;
  phonesCall({ method: "phone_confirm", id: offer.id, accept }, accept ? "Phone paired." : "Phone declined.");
}

// The trust profile as a file to AirDrop: the route needs the bearer token,
// which a plain link cannot send, so it is fetched and saved from a blob.
async function downloadPhoneProfile() {
  try {
    const response = await fetch("/phone/bridge.mobileconfig", { headers: { Authorization: `Bearer ${token}` } });
    if (!response.ok) throw new Error((await response.text()).trim() || `The profile download failed (${response.status}).`);
    const url = URL.createObjectURL(await response.blob());
    Object.assign(document.createElement("a"), { href: url, download: "session-bridge.mobileconfig" }).click();
    setTimeout(() => URL.revokeObjectURL(url), 10_000);
    $("phones-note").textContent = "Profile downloaded. AirDrop the file to the iPhone.";
  } catch (error) {
    $("phones-note").textContent = error.message;
  }
}

document.addEventListener("DOMContentLoaded", () => {
  $("phones-switch").addEventListener("submit", togglePhones);
  for (const radio of document.querySelectorAll('input[name="phones-mode"]')) {
    radio.addEventListener("change", () => { if (radio.checked) askPhoneMode(radio.value); });
  }
  $("phones-mode-dialog").addEventListener("close", phoneModeClosed);
  $("phones-airdrop").addEventListener("click", downloadPhoneProfile);
  $("phones-offer").addEventListener("click", () => phonesCall({ method: "phone_offer" }, "Scan the code with the phone."));
  $("phones-accept").addEventListener("click", () => confirmPhone(true));
  $("phones-decline").addEventListener("click", () => confirmPhone(false));
  // Every 6 s on the Peers tab; every 2 s while an offer waits for a phone.
  let tick = 0;
  setInterval(() => {
    tick += 1;
    const open = ["waiting", "scanned"].includes(phones?.offer?.state.state);
    if (open || tick % 3 === 0) refreshPhones();
  }, 2000);
});
