// Restarting a session from the page (REQ-049, AC-11, AC-12, P-1): the
// Restart button with its refusal reason, the dialog prefilled from the
// launch record and checked by the bridge, the confirm in the page, and the
// session shown restarting, then back. Skipped while the bridge has no
// `restart_preview`, unless QA_RESTART_STUB=1, which answers the two restart
// methods and the view's `restart` field in the page, as REQ-049 section 4
// of architect-1's design says, so the page can be checked before the backend.
import type { Ctx, Domain } from "../framework/context";
import { Skip } from "../framework/context";
import { openConversation } from "./chats";

type Json = Record<string, any>;

const NO_RECORD = "No launch record: this session was started before restarts existed, or not by the bridge, so its start arguments are not known.";
const stubbed = process.env.QA_RESTART_STUB === "1";
const card = (project: string) => `article.project[data-project="${project}"]`;
const row = (id: string) => `[data-qa="project-session:${id}"]`;

/** Installs the page stand-in for the restart methods (QA_RESTART_STUB=1):
 * `records` maps a session id to its launch record; other ids are refused
 * with the no-launch-record reason. */
async function stub(ctx: Ctx, records: Record<string, Json>) {
  if (!stubbed) return;
  await ctx.page.evaluate((records: Record<string, Json>, noRecord: string) => {
    const W = window as any;
    W.__realCall ??= W.call;
    const real = W.__realCall;
    const state = (W.__restart = { records, calls: [] as Json[], restarting: new Set<string>(), lost: new Set<string>(), gone: new Set<string>(), refuse: {} as Record<string, string>, next: null as null | "stale" | "stuck" | "ended" | "lost", pid: 4242 });
    const fail = (text: string, status?: number) => Object.assign(new Error(text), status ? { status } : {});
    const check = (body: Json): string | undefined => {
      if (body.model && !/^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,99}$/.test(body.model)) return `The model "${body.model}" is not a model name: letters, digits, . _ : / @ or -.`;
      if (/--evil/.test(body.flags ?? "")) return "--evil is not an allowed flag (Run tab).";
      if (body.resend && !String(body.prompt ?? "").trim()) return "The prompt is empty.";
      return undefined;
    };
    const args = (id: string, r: Json, body: Json) => {
      const model = body.model ?? (r.model?.source === "spawn" ? r.model.value : null);
      const effort = body.effort ?? (r.effort?.source === "spawn" ? r.effort.value : null);
      return ["claude", ...(model ? ["--model", model] : []), ...(effort ? ["--effort", effort] : []), ...(body.flags ? [body.flags] : []), "--resume", id.split(":")[1], "-n", r.name, ...(body.resend ? [JSON.stringify(body.prompt ?? r.prompt)] : [])].join(" ");
    };
    W.call = async (body: Json) => {
      if (body.method === "list") {
        const reply = await real(body);
        for (const s of reply.sessions ?? []) {
          if (s.host || s.agent === "user") continue;
          s.restart = state.records[s.session_id] ? { ok: true } : { refused: noRecord };
          if (state.restarting.has(s.session_id)) s.status = "restarting";
          if (state.lost.has(s.session_id)) {
            s.status = "did not come back";
            if (state.records[s.session_id]?.agent === "codex") s.agent = "codex";
            else delete s.restart;
          }
        }
        return reply;
      }
      if (body.method === "restart_preview") {
        state.calls.push(body);
        const r = state.records[body.session_id];
        if (!r) return { result: "restart_preview", pid: state.pid, record: null, args: "", refused: noRecord };
        if (state.refuse[body.session_id]) return { result: "restart_preview", pid: 0, record: null, args: "", refused: state.refuse[body.session_id] };
        if (state.gone.has(body.session_id)) return { result: "restart_preview", pid: 0, record: null, args: "", refused: `${r.name} is not live on this laptop` };
        const error = check(body);
        return { result: "restart_preview", pid: state.lost.has(body.session_id) ? 0 : state.pid, record: r, args: error ? "" : args(body.session_id, r, body), ...(error ? { error } : {}) };
      }
      if (body.method === "user_restart") {
        state.calls.push(body);
        const r = state.records[body.session_id];
        const next = state.next;
        state.next = null;
        if (next === "stale") { state.pid += 1; throw fail(`${r.name} restarted or changed since the dialog opened: reload`, 409); }
        if (next === "stuck") throw fail(`${r.name} was not restarted; nothing else was changed: ${r.name} did not exit within 10 s`);
        if (next === "ended") { state.gone.add(body.session_id); throw fail(`${r.name} ended and did not restart: the terminal did not open`); }
        const expected = state.lost.has(body.session_id) ? 0 : state.pid;
        if (body.pid !== expected) throw fail(`${r.name} restarted or changed since the dialog opened: reload`, 409);
        const error = check(body);
        if (error) throw fail(error);
        state.lost.delete(body.session_id);
        state.restarting.add(body.session_id);
        setTimeout(() => {
          state.restarting.delete(body.session_id);
          if (next === "lost") state.lost.add(body.session_id);
        }, 4000);
        return { result: "restarting", name: r.name };
      }
      return real(body);
    };
  }, records, NO_RECORD);
}

const lastCall = (ctx: Ctx, method: string) => ctx.page.evaluate((m: string) => (window as any).__restart.calls.filter((c: Json) => c.method === m).at(-1), method);

/** A session started from its project card (a launch record) and one the
 * bridge did not start; two roles. */
async function setup(ctx: Ctx) {
  const project = ctx.uid("rs");
  const [role, other] = [ctx.uid("dev"), ctx.uid("lead")];
  const plain = ctx.uid("plain");
  const first = await ctx.bridge.addClaude(plain, project);
  await ctx.pageOk({ method: "save_role", name: role, prompt: `You build as ${role}.`, previous: null });
  await ctx.pageOk({ method: "save_role", name: other, prompt: `You lead as ${other}.`, previous: null });
  await ctx.open("projects");
  await ctx.nav("projects", `project:${project}`);
  const form = `${card(project)} form.project__spawn`;
  await ctx.page.select(`${form} [data-field="agent"]`, "claude");
  await ctx.page.select(`${form} [data-field="role"]`, role);
  await ctx.page.type(`${form} [data-field="model"]`, "qa-model-1");
  await ctx.page.select(`${form} [data-field="effort"]`, "high");
  await ctx.page.click(`${card(project)} [data-qa="project-start"]`);
  await ctx.page.textContains("#projects-note", "Starting");
  const name = (await ctx.page.text("#projects-note")).match(/Starting (\S+)/)![1];
  const started = await ctx.bridge.waitSession(name, 20_000);
  const record = {
    agent: "claude", role, by_user: true, flags: "", cwd: started.cwd, name, prompt: `You build as ${role}.`, last_seen: 0,
    model: { value: "qa-model-1", source: "spawn" }, effort: { value: "high", source: "spawn" },
  };
  return { project, role, other, name, id: started.session_id as string, plainId: first.session_id as string, records: { [started.session_id]: record } };
}

async function probe(ctx: Ctx) {
  if (stubbed) return;
  const reply = await ctx.bridge.page({ method: "restart_preview", session_id: "claude:00000000-0000-0000-0000-000000000000" }).catch((e: Error) => ({ result: "error", message: e.message }));
  if (reply.result !== "restart_preview" && /unknown variant|expected/i.test(String(reply.message))) throw new Skip("the bridge has no restart_preview yet (QA_RESTART_STUB=1 checks the page)");
}

async function openDialog(ctx: Ctx, s: Json) {
  await openConversation(ctx, s.name);
  await stub(ctx, s.records);
  await ctx.page.click('[data-qa="restart-session"]:not([aria-disabled])');
  await ctx.page.visible('[data-qa="restart-dialog"]');
  await ctx.eventually("the bridge's preview", async () => (await ctx.page.text('[data-qa="restart-args"]')) || null);
}

export const restart: Domain = {
  name: "restart",
  actions: {
    /** P-1: Restart is offered for a session the bridge started; for one it
     * did not, it is refused with the reason, as a tooltip and as text. */
    offer: async (ctx) => {
      await probe(ctx);
      const s = await ctx.step("a started session and one the bridge did not start", () => setup(ctx));
      await ctx.step("the Projects tab offers Restart for the started one", async () => {
        await ctx.open("projects");
        await stub(ctx, s.records);
        await ctx.nav("projects", `project:${s.project}`);
        await ctx.eventually("its Restart", async () => ctx.page.evaluate((sel: string) => {
          const b = document.querySelector(`${sel} [data-qa="project-restart"]`) as HTMLButtonElement | null;
          return !!b && !b.hidden && !b.hasAttribute("aria-disabled");
        }, row(s.id)));
      });
      await ctx.step("the other's Restart is refused, with the reason", async () => {
        const sel = `${row(s.plainId)} [data-qa="project-restart"]`;
        const title: string = await ctx.eventually("the refused button", async () => ctx.page.evaluate((sel: string) => {
          const b = document.querySelector(sel) as HTMLButtonElement | null;
          return b && !b.hidden && b.getAttribute("aria-disabled") === "true" ? b.title : "";
        }, sel));
        ctx.expect(title === NO_RECORD, `tooltip: ${title}`);
        await ctx.page.click(sel);
        await ctx.page.textContains("#projects-note", "No launch record");
        ctx.expect(!(await ctx.page.isVisible('[data-qa="restart-dialog"]')), "a dialog opened for a refused session");
      });
    },

    /** AC-11: the dialog is prefilled from the launch record, checks and
     * previews each edit, offers the new role's instructions when the prompt
     * is sent again, and is confirmed in the page. */
    dialog: async (ctx) => {
      await probe(ctx);
      const s = await ctx.step("a started session", () => setup(ctx));
      await ctx.step("the dialog is prefilled from the launch record", async () => {
        await openDialog(ctx, s);
        const v = await ctx.page.evaluate(() => ({
          modal: document.querySelector("#restart-dialog")!.matches(":modal"),
          role: (document.querySelector("#restart-role") as HTMLSelectElement).value,
          model: (document.querySelector("#restart-model") as HTMLInputElement).value,
          effort: (document.querySelector("#restart-effort") as HTMLSelectElement).value,
          resend: (document.querySelector("#restart-resend") as HTMLInputElement).checked,
          prompt: (document.querySelector("#restart-prompt-box") as HTMLElement).hidden,
          title: document.querySelector("#restart-title")!.textContent,
        }));
        ctx.expect(v.modal, "not a modal dialog");
        ctx.expect(v.role === s.role && v.model === "qa-model-1" && v.effort === "high", JSON.stringify(v));
        ctx.expect(!v.resend && v.prompt, `send again: ${v.resend}, prompt hidden: ${v.prompt}`);
        ctx.expect(v.title === `Restart ${s.name}?`, String(v.title));
        await ctx.page.textContains('[data-qa="restart-args"]', "--resume");
      });
      await ctx.step("a refused value is said and blocks the confirm", async () => {
        await ctx.page.type('[data-qa="restart-model"]', "no such model!");
        await ctx.eventually("the problem", async () => (await ctx.page.text('[data-qa="restart-problem"]')) || null);
        ctx.expect(await ctx.page.evaluate(() => (document.querySelector("#restart-confirm") as HTMLButtonElement).disabled), "confirm enabled");
      });
      await ctx.step("a good value is previewed", async () => {
        await ctx.page.type('[data-qa="restart-model"]', "qa-model-2");
        await ctx.page.textContains('[data-qa="restart-args"]', "qa-model-2");
        ctx.expect((await ctx.page.text('[data-qa="restart-problem"]')) === "", "a problem stayed");
      });
      await ctx.step("sending the prompt again offers the new role's instructions", async () => {
        await ctx.page.click('[data-qa="restart-resend"]');
        await ctx.page.visible('[data-qa="restart-prompt"]');
        ctx.expect((await ctx.page.value('[data-qa="restart-prompt"]')).includes(`You build as ${s.role}.`), "the first prompt is not prefilled");
        await ctx.page.select('[data-qa="restart-role"]', s.other);
        await ctx.page.click('[data-qa="restart-role-prompt"]');
        ctx.expect((await ctx.page.value('[data-qa="restart-prompt"]')) === `You lead as ${s.other}.`, "the role's instructions were not used");
        await ctx.page.hidden('[data-qa="restart-role-prompt"]');
        // The new role cleared the model and effort: the preview follows the
        // fields (the defaults) and carries the prompt.
        await ctx.eventually("the preview of the edited dialog", async () => {
          const args = await ctx.page.text('[data-qa="restart-args"]');
          return args.includes("You lead as") && !args.includes("qa-model") && !args.includes("--effort high") ? args : null;
        });
      });
      await ctx.step("Cancel closes it; nothing restarted; no browser dialog", async () => {
        await ctx.page.click('[data-qa="restart-cancel"]');
        await ctx.page.hidden('[data-qa="restart-dialog"]');
        ctx.expect((await ctx.page.dialogs()).length === 0, "a browser dialog opened");
        if (stubbed) ctx.expect(!(await lastCall(ctx, "user_restart")), "a restart was sent");
      });
    },

    /** AC-11, AC-12: a refused restart shows its reason in the dialog and
     * keeps the edits; a stale one is read again; a confirmed one sends the
     * dialog's values, the session shows restarting, then it is back. */
    confirm: async (ctx) => {
      await probe(ctx);
      const s = await ctx.step("a started session", () => setup(ctx));
      await ctx.step("open its dialog and edit it", async () => {
        await openDialog(ctx, s);
        await ctx.page.type('[data-qa="restart-model"]', "qa-model-2");
        await ctx.page.click('[data-qa="restart-resend"]');
        await ctx.page.type('[data-qa="restart-prompt"]', "Pick up the review.");
        await ctx.page.textContains('[data-qa="restart-args"]', "qa-model-2");
      });
      if (stubbed) {
        await ctx.step("the process did not exit: the reason, the dialog and edits kept", async () => {
          await ctx.page.evaluate(() => { (window as any).__restart.next = "stuck"; });
          await ctx.page.click('[data-qa="restart-confirm"]');
          await ctx.page.textContains('[data-qa="restart-problem"]', "was not restarted; nothing else was changed");
          ctx.expect(await ctx.page.isVisible('[data-qa="restart-dialog"]'), "the dialog closed");
          ctx.expect((await ctx.page.value('[data-qa="restart-model"]')) === "qa-model-2", "the edit was lost");
        });
        await ctx.step("restarted meanwhile: refused, read again, the edits kept", async () => {
          await ctx.page.evaluate(() => { (window as any).__restart.next = "stale"; });
          await ctx.page.click('[data-qa="restart-confirm"]');
          await ctx.page.textContains('[data-qa="restart-problem"]', "read again");
          await ctx.page.textContains('[data-qa="restart-what"]', "pid 4243");
          ctx.expect((await ctx.page.value('[data-qa="restart-prompt"]')) === "Pick up the review.", "the prompt edit was lost");
        });
      }
      await ctx.step("confirm: the dialog's values are sent and the session shows restarting", async () => {
        await ctx.page.click('[data-qa="restart-confirm"]');
        await ctx.page.hidden('[data-qa="restart-dialog"]', 15_000);
        await ctx.page.textContains("#composer-hint", `Restarting ${s.name}`);
        if (stubbed) {
          const sent = await lastCall(ctx, "user_restart");
          ctx.expect(sent.pid === 4243 && sent.role === s.role && sent.model === "qa-model-2" && sent.effort === "high" && sent.flags === "" && sent.resend === true && sent.prompt === "Pick up the review.", JSON.stringify(sent));
          await ctx.page.textContains("#thread-badges", "restarting", 5_000);
        }
      });
      await ctx.step("then it is back, in the same conversation", async () => {
        await ctx.page.textContains("#composer-hint", `${s.name} is back`, 30_000);
        const again = await ctx.bridge.waitSession(s.name, 20_000);
        ctx.expect(again.session_id === s.id, `a new session id ${again.session_id}`);
        if (!stubbed) {
          // The stand-in was resumed under its id with the edited prompt (AC-4, AC-6).
          const resumed = ctx.bridge.received(s.name).filter((r) => r.resumed);
          ctx.expect(resumed.length === 1 && resumed[0].resumed === s.id.split(":")[1] && resumed[0].first_prompt === "Pick up the review.", JSON.stringify(resumed));
        }
        ctx.expect((await ctx.page.dialogs()).length === 0, "a browser dialog opened");
      });
    },

    /** REQ-049 M-2 and the failures after the stop (with the stub only): a
     * session that ended without restarting is refused from then on; one the
     * listing offers but the preview refuses (the app-server check) is said
     * so without a dialog; one that did not come back is said so, marked,
     * and offers no Restart. */
    failed: async (ctx) => {
      if (!stubbed) throw new Skip("needs QA_RESTART_STUB=1: the real bridge cannot be made to fail on demand here");
      const s = await ctx.step("a started session", () => setup(ctx));
      await ctx.step("ended and did not restart: the reason, then no retry", async () => {
        await openDialog(ctx, s);
        await ctx.page.evaluate(() => { (window as any).__restart.next = "ended"; });
        await ctx.page.click('[data-qa="restart-confirm"]');
        await ctx.page.textContains('[data-qa="restart-problem"]', "ended and did not restart");
        await ctx.page.textContains('[data-qa="restart-problem"]', "not live on this laptop");
        ctx.expect(await ctx.page.evaluate(() => (document.querySelector("#restart-confirm") as HTMLButtonElement).disabled), "confirm still enabled");
        await ctx.page.click('[data-qa="restart-cancel"]');
      });
      const u = await ctx.step("a session the listing offers but the preview refuses", () => setup(ctx));
      await ctx.step("the preview's refusal is said; no dialog, no error", async () => {
        await openConversation(ctx, u.name);
        await stub(ctx, u.records);
        await ctx.page.evaluate((id: string, name: string) => { (window as any).__restart.refuse[id] = `${name} runs in the shared Codex app server; restart it in its terminal`; }, u.id, u.name);
        await ctx.page.click('[data-qa="restart-session"]:not([aria-disabled])');
        await ctx.page.textContains("#composer-hint", "runs in the shared Codex app server");
        ctx.expect(!(await ctx.page.isVisible('[data-qa="restart-dialog"]')), "a dialog opened");
      });
      const t = await ctx.step("another session", () => setup(ctx));
      await ctx.step("did not come back: said, marked, no Restart", async () => {
        await openDialog(ctx, t);
        await ctx.page.evaluate(() => { (window as any).__restart.next = "lost"; });
        await ctx.page.click('[data-qa="restart-confirm"]');
        await ctx.page.hidden('[data-qa="restart-dialog"]');
        await ctx.page.textContains("#composer-hint", `${t.name} did not come back within 120 s`, 20_000);
        await ctx.page.textContains("#composer-hint", "check its message delivery status");
        await ctx.page.textContains("#thread-badges", "did not come back", 10_000);
        await ctx.page.hidden('[data-qa="restart-session"]');
      });
      /* REQ-049: Issue #110: a lost Codex client offers a same-thread retry. */
      const c = await ctx.step("a lost Codex client", () => setup(ctx));
      await ctx.step("the lost client can be restarted without a stop signal", async () => {
        await openConversation(ctx, c.name);
        await stub(ctx, c.records);
        await ctx.page.evaluate((id: string) => {
          const state = (window as unknown as { __restart: { records: { [key: string]: { agent: string } }; lost: Set<string> } }).__restart;
          state.records[id].agent = "codex";
          state.lost.add(id);
        }, c.id);
        await ctx.page.evaluate(() => (window as unknown as { refreshSessions: () => Promise<void> }).refreshSessions());
        await ctx.page.visible('[data-qa="restart-session"]');
        await ctx.page.visible('#close-session');
        await ctx.page.evaluate(() => {
          const state = window as unknown as { closePrompt: string; originalConfirm: typeof window.confirm };
          state.originalConfirm = window.confirm;
          window.confirm = (message: string) => { state.closePrompt = message; return false; };
        });
        await ctx.page.click('#close-session');
        const closePrompt = await ctx.page.evaluate(() => {
          const state = window as unknown as { closePrompt: string; originalConfirm: typeof window.confirm };
          window.confirm = state.originalConfirm;
          return state.closePrompt;
        });
        ctx.expect(closePrompt.includes("pending messages will be refused"), closePrompt);
        await ctx.page.click('.tabs__tab[data-tab="projects"]');
        await ctx.page.visible('#tab-projects');
        await ctx.nav("projects", `project:${c.project}`);
        await ctx.page.textContains(row(c.id), "did not come back");
        await ctx.page.evaluate(() => {
          const state = window as unknown as { closePrompt: string; originalConfirm: typeof window.confirm };
          state.originalConfirm = window.confirm;
          window.confirm = (message: string) => { state.closePrompt = message; return false; };
        });
        await ctx.page.click(`${row(c.id)} [data-qa="project-close"]`);
        const projectPrompt = await ctx.page.evaluate(() => {
          const state = window as unknown as { closePrompt: string; originalConfirm: typeof window.confirm };
          window.confirm = state.originalConfirm;
          return state.closePrompt;
        });
        ctx.expect(projectPrompt.includes("pending messages will be refused"), projectPrompt);
        await ctx.page.click('.tabs__tab[data-tab="chats"]');
        await ctx.page.visible('#tab-chats');
        await ctx.page.click('[data-qa="restart-session"]:not([aria-disabled])');
        await ctx.page.visible('[data-qa="restart-dialog"]');
        ctx.expect(!(await ctx.page.text('[data-qa="restart-what"]')).includes("stop signal"), "lost client should not be signalled");
        await ctx.page.evaluate(() => { (window as unknown as { __restart: { next: string } }).__restart.next = "lost"; });
        await ctx.page.click('[data-qa="restart-confirm"]');
        const sent = await lastCall(ctx, "user_restart");
        ctx.expect(sent.pid === 0 && sent.session_id === c.id, JSON.stringify(sent));
        await ctx.page.textContains("#composer-hint", "messages for it wait until it returns or is closed", 20_000);
      });
    },
  },
};
