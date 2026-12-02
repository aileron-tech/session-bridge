// Restarting a session (REQ-049): the Restart button on a session (the
// conversation header, the Projects tab's session rows) and its dialog,
// prefilled from the session's launch record. The bridge checks and previews
// every edit (restart_preview) and restarts on confirm (user_restart); the
// dialog is the confirmation, in the page. Loaded after admin.js, whose
// helpers ($, call, element, roleBook, sessions, ...) it uses.
"use strict";

// The open dialog: { session, pid, record, note } (note: where the outcome is
// said once the dialog closes).
let restartOpen = null;
let restartAsked = 0;
let restartTimer = null;
let restartBusy = false;
// Sessions this page restarted, until they are back or the window is over
// (REQ-049 M-1, M-2): session id -> { name, since, note }.
const restartWatch = new Map();
const RESTART_WINDOW_MS = 120_000;
// The listing's status for a restart that did not come back (REQ-049 M-2).
const RESTART_LOST = "did not come back";

/** Whether the listing marks `session` as holding root (REQ-057): the page
 * offers neither Close nor Restart for it. */
function holdsRoot(session) {
  return session?.restart?.holds_root === true;
}

/** What the session view offers (REQ-049 P-1): null when it says nothing
 * (an older bridge, the user, another laptop's session, the session that
 * holds root), else { ok } or { ok: false, reason }. */
function restartOffer(session) {
  if (!session || session.host || session.agent === "user" || !session.restart || holdsRoot(session)) return null;
  if (session.status === "restarting") return { ok: false, reason: `${session.name} is restarting.` };
  return session.restart.ok ? { ok: true } : { ok: false, reason: String(session.restart.refused ?? "") };
}

/** Sets a Restart button for `session`: hidden without an offer; refused, it
 * stays focusable (aria-disabled) with the reason as its tooltip, and a
 * click says the reason in `note`. */
function setRestartButton(button, session, note) {
  const offer = restartOffer(session);
  button.hidden = !offer;
  if (!offer) return;
  button.dataset.session = session.session_id;
  if (offer.ok) {
    button.removeAttribute("aria-disabled");
    button.title = `Restart ${session.name}: same or new arguments, the same conversation`;
  } else {
    button.setAttribute("aria-disabled", "true");
    button.title = offer.reason;
  }
  button.onclick = () => {
    const now = sessions.find((s) => s.session_id === session.session_id) ?? session;
    const current = restartOffer(now);
    if (!current?.ok) {
      note().textContent = current?.reason ?? `${session.name} cannot be restarted.`;
      return;
    }
    openRestart(now, note);
  };
}

/** A Restart button for a Projects tab row. */
function restartRowButton(session) {
  const button = element("button", "button button--quiet schedule__action", "Restart");
  button.type = "button";
  button.dataset.qa = "project-restart";
  setRestartButton(button, session, () => $("projects-note"));
  return button;
}

function restartValues() {
  const resend = $("restart-resend").checked;
  return {
    role: $("restart-role").value,
    // "" is the role's default, else the agent's (an absent value would be
    // the launch record's).
    model: $("restart-model").value.trim(),
    effort: $("restart-effort").value,
    flags: $("restart-flags").value.trim(),
    resend,
    prompt: resend ? $("restart-prompt").value : null,
  };
}

// The model placeholder, hint and effort options follow the chosen role's
// defaults for the session's agent (REQ-045), as in the start forms.
function syncRestartRole() {
  const { record } = restartOpen;
  const own = roleBook.defaults?.[$("restart-role").value]?.[record.agent] ?? {};
  $("restart-model").placeholder = own.model ? `${own.model} (role default)` : "agent default";
  $("restart-model-hint").textContent = own.model ? `Role default: ${own.model}` : "Agent default";
  effortOptions($("restart-effort"), record.agent, own.effort ? `${own.effort} (role default)` : "agent default");
  syncRestartPrompt();
}

// The prompt box shows when "Send the first prompt again" is ticked; a new
// role offers its instructions as the prompt (REQ-049 D-b).
function syncRestartPrompt() {
  const role = $("restart-role").value;
  const resend = $("restart-resend").checked;
  $("restart-prompt-box").hidden = !resend;
  const instructions = roleBook.roles.find((r) => r.name === role)?.prompt;
  const offer = $("restart-role-prompt");
  offer.hidden = !(resend && instructions && role !== restartOpen.record.role && $("restart-prompt").value !== instructions);
  offer.textContent = `Use the ${role} instructions`;
}

// Asks the bridge, debounced, what the restart would run with the dialog's
// values; a value it refuses comes back as `error`, a session it will not
// restart as `refused`.
function previewRestart(delay = 250) {
  clearTimeout(restartTimer);
  restartTimer = setTimeout(async () => {
    if (!restartOpen) return;
    const ask = ++restartAsked;
    try {
      const reply = await call({ method: "restart_preview", session_id: restartOpen.session.session_id, ...restartValues() });
      if (ask !== restartAsked || !restartOpen) return;
      showRestartCheck(reply);
    } catch (error) {
      if (ask !== restartAsked || !restartOpen) return;
      $("restart-args").textContent = "";
      $("restart-problem").textContent = error.message;
      $("restart-confirm").disabled = true;
    }
  }, delay);
}

function showRestartCheck(reply) {
  $("restart-args").textContent = reply.refused ? "" : (reply.args ?? "");
  $("restart-problem").textContent = reply.refused ?? reply.error ?? "";
  $("restart-confirm").disabled = Boolean(reply.refused || reply.error) || restartBusy;
  const bad = /model/i.test(reply.error ?? "");
  if (bad) $("restart-model").setAttribute("aria-invalid", "true");
  else $("restart-model").removeAttribute("aria-invalid");
  if (/flag/i.test(reply.error ?? "")) $("restart-flags").setAttribute("aria-invalid", "true");
  else $("restart-flags").removeAttribute("aria-invalid");
}

function restartWhat(name, cwd, pid) {
  if (pid === 0) return `${name} opens again in a new terminal on this laptop, in ${cwd}, continuing the same conversation under the same session id. Messages for it wait meanwhile.`;
  return `${name} (pid ${pid}) gets a stop signal and up to 10 s to exit, then opens again in a new terminal on this laptop, in ${cwd}, continuing the same conversation under the same session id. Messages for it wait meanwhile.`;
}

// Opens the dialog for a live session, prefilled from its launch record.
async function openRestart(session, note) {
  let reply;
  try {
    reply = await call({ method: "restart_preview", session_id: session.session_id });
  } catch (error) {
    note().textContent = error.message;
    return;
  }
  // The listing's offer is the cheap check; the preview also checks the
  // process (the shared Codex app server, a session that just ended), and
  // a refusal comes without a record.
  if (reply.refused || !reply.record) {
    note().textContent = reply.refused ?? `${session.name} cannot be restarted.`;
    return;
  }
  const { record } = reply;
  restartOpen = { session, pid: reply.pid, record, note };
  restartBusy = false;
  $("restart-title").textContent = `Restart ${record.name}?`;
  $("restart-what").textContent = restartWhat(record.name, record.cwd, reply.pid);
  $("restart-agent").textContent = AGENT_NAMES[record.agent] ?? record.agent;
  const roles = roleBook.roles.map((r) => r.name);
  const role = $("restart-role");
  role.replaceChildren(...roles.map((name) => new Option(name, name)));
  // A role removed since the start stays choosable; the bridge says why not.
  if (!roles.includes(record.role)) role.prepend(new Option(`${record.role} (not on the Roles tab)`, record.role));
  role.value = record.role;
  // A value the start chose is kept; a role default follows the role.
  $("restart-model").value = record.model?.source === "spawn" ? record.model.value : "";
  syncRestartRole();
  $("restart-effort").value = record.effort?.source === "spawn" ? record.effort.value : "";
  $("restart-flags").value = record.flags ?? "";
  $("restart-resend").checked = false;
  $("restart-prompt").value = record.prompt ?? "";
  $("restart-status").textContent = "";
  $("restart-confirm").textContent = "Restart";
  syncRestartPrompt();
  showRestartCheck(reply);
  $("restart-dialog").showModal();
}

async function confirmRestart(event) {
  event.preventDefault();
  if (!restartOpen || restartBusy) return;
  const form = $("restart-form");
  if (!form.reportValidity()) return;
  const { session, pid, record, note } = restartOpen;
  restartBusy = true;
  $("restart-confirm").disabled = true;
  $("restart-confirm").textContent = "Restarting...";
  $("restart-status").textContent = pid === 0 ? `Opening ${record.name} again.` : `Stopping ${record.name}: it gets up to 10 s to exit.`;
  try {
    const reply = await call({ method: "user_restart", session_id: session.session_id, pid, ...restartValues() });
    restartBusy = false;
    restartOpen = null;
    $("restart-dialog").close();
    note().textContent = `Restarting ${reply.name}: it opens in a new terminal and continues its conversation. Messages for it wait until it is back.`;
    restartWatch.set(session.session_id, { name: reply.name, since: Date.now(), note });
    showError(null);
    await refreshSessions();
  } catch (error) {
    restartBusy = false;
    $("restart-confirm").textContent = "Restart";
    $("restart-status").textContent = "";
    if (error.status === 409) {
      // The session restarted or changed: read it again, keep the edits.
      $("restart-problem").textContent = `${error.message} The dialog was read again: check it and confirm.`;
      try {
        const again = await call({ method: "restart_preview", session_id: session.session_id, ...restartValues() });
        // A refusal has no record: keep the one shown; confirm stays off.
        if (!again.refused && again.record) {
          restartOpen.pid = again.pid;
          restartOpen.record = again.record;
          $("restart-what").textContent = restartWhat(again.record.name, again.record.cwd, again.pid);
        }
        $("restart-confirm").disabled = Boolean(again.refused || again.error);
        if (again.refused || again.error) $("restart-problem").textContent = again.refused ?? again.error;
        $("restart-args").textContent = again.refused ? "" : (again.args ?? "");
      } catch (reread) {
        $("restart-problem").textContent = reread.message;
      }
      return;
    }
    // Said by the bridge: nothing changed ("was not restarted"), or the
    // session ended ("ended and did not restart"). The dialog keeps its
    // edits; read again, a session that ended is refused, so no retry.
    $("restart-problem").textContent = error.message;
    $("restart-confirm").disabled = false;
    await refreshSessions();
    try {
      const again = await call({ method: "restart_preview", session_id: session.session_id, ...restartValues() });
      if (again.refused && restartOpen) {
        $("restart-problem").textContent = `${error.message} ${again.refused}`;
        $("restart-confirm").disabled = true;
        $("restart-args").textContent = "";
      }
    } catch (reread) {
      $("restart-problem").textContent = `${error.message} ${reread.message}`;
      $("restart-confirm").disabled = true;
    }
  }
}

// After a restart: once the session is listed again with its normal status
// it is back; listed as "did not come back", or gone from the listing after
// the window, the page says it did not come back (REQ-049 M-2, P-2).
function watchRestarts() {
  for (const [id, watch] of restartWatch) {
    const session = sessions.find((s) => s.session_id === id);
    if (session?.status === RESTART_LOST) {
      restartWatch.delete(id);
      watch.note().textContent = session.restart?.ok
        ? `${watch.name} did not come back within 120 s; messages for it wait until it returns or is closed.`
        : `${watch.name} did not come back within 120 s; check its message delivery status.`;
    } else if (session && session.status !== "restarting") {
      restartWatch.delete(id);
      watch.note().textContent = `${watch.name} is back, in the same conversation.`;
    } else if (!session && Date.now() - watch.since > RESTART_WINDOW_MS + 5_000) {
      // The listing decides: the page's own clock runs on through a laptop's
      // sleep or a throttled tab, so it only speaks for a session no longer
      // listed at all.
      restartWatch.delete(id);
      watch.note().textContent = `${watch.name} did not come back within 120 s; messages for it are now refused as for an ended session.`;
    }
  }
}

document.addEventListener("DOMContentLoaded", () => {
  const dialog = $("restart-dialog");
  $("restart-form").addEventListener("submit", confirmRestart);
  $("restart-cancel").addEventListener("click", () => dialog.requestClose ? dialog.requestClose() : dialog.close());
  // While the bridge is stopping the session, the dialog stays: its outcome
  // is shown there (the status line says what is happening).
  dialog.addEventListener("cancel", (event) => { if (restartBusy) event.preventDefault(); });
  dialog.addEventListener("close", () => {
    if (restartBusy) return;
    restartOpen = null;
    clearTimeout(restartTimer);
  });
  $("restart-role").addEventListener("change", () => {
    $("restart-model").value = "";
    $("restart-effort").value = "";
    syncRestartRole();
    previewRestart();
  });
  $("restart-resend").addEventListener("change", () => { syncRestartPrompt(); previewRestart(); });
  $("restart-role-prompt").addEventListener("click", () => {
    const instructions = roleBook.roles.find((r) => r.name === $("restart-role").value)?.prompt;
    if (instructions) $("restart-prompt").value = instructions;
    syncRestartPrompt();
    previewRestart();
  });
  for (const id of ["restart-model", "restart-flags", "restart-prompt"]) $(id).addEventListener("input", () => { syncRestartPrompt(); previewRestart(); });
  $("restart-effort").addEventListener("change", () => previewRestart());
  // Cmd/Ctrl+Enter confirms from the prompt, as in the composer.
  $("restart-prompt").addEventListener("keydown", (event) => {
    if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) $("restart-form").requestSubmit();
  });
  setInterval(watchRestarts, 2000);
});
