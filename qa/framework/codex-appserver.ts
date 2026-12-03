/* REQ-041: Stand-in app server for remote Codex lifecycle QA. */
// QA stand-in for `codex app-server` (#82), ported from tests/codex_remote.rs
// (S3a rev 2) and the S1 interrupt tests. QA scratch only (root, 2026-11-30).
//   bun appserver.ts app-server --home <CODEX_HOME> --tools <dir> --log <file>
// The words "app-server" stay in the process line, so the bridge's
// app-server line check sees it as the app server.
// Socket: <CODEX_HOME>/app-server-control/app-server-control.sock (WebSocket).
// Behaviour switches, re-read on every request (tests flip them live):
//   <tools>/mode        normal | refuse | hang | norollout | malformed
//   <tools>/turn-<id>   exists: thread <id> has a running turn ("t-run")
//   <tools>/release-<id> exists: stop holding thread <id> (checked each 200 ms)
// Every request is logged as one JSON line {at, method, params} to --log.
import { appendFileSync, existsSync, mkdirSync, readFileSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const arg = (k: string) => { const i = process.argv.indexOf(k); return i > 0 ? process.argv[i + 1] : ""; };
const home = arg("--home"), tools = arg("--tools"), log = arg("--log");
if (!home || !tools || !log) { console.error("usage: appserver.ts app-server --home H --tools T --log L"); process.exit(2); }
const socket = join(home, "app-server-control", "app-server-control.sock");
mkdirSync(dirname(socket), { recursive: true });
mkdirSync(join(home, "sessions"), { recursive: true });
if (existsSync(socket)) unlinkSync(socket);

const threads = new Map<string, { path: string; cwd: string }>();
const holders = new Map<string, ReturnType<typeof Bun.spawn>>();
const mode = () => {
  try { return readFileSync(join(tools, "mode"), "utf8").trim() || "normal"; }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return "normal";
    throw error;
  }
};
type Request = { id?: string | number | null; method: string; params?: { cwd?: string; threadId?: string; name?: string } };
type ResponseBody = { result?: unknown; error?: { code: number; message: string } };
const record = (m: Request) => appendFileSync(log, JSON.stringify({ at: Date.now(), method: m.method, id: m.id ?? null, params: m.params ?? null }) + "\n");

/** A named thread: rollout, index line, and a holder process keeping the rollout open. */
async function liveThread(id: string, name: string) {
  const t = threads.get(id)!;
  writeFileSync(t.path, JSON.stringify({ type: "session_meta", payload: { id, cwd: t.cwd, source: "vscode" } }) + "\n");
  appendFileSync(join(home, "session_index.jsonl"), JSON.stringify({ id, thread_name: name, updated_at: new Date().toISOString() }) + "\n");
  const ready = join(tools, `held-${id}`);
  const holder = Bun.spawn(["sh", join(tools, "codex-hold"), t.path, ready], { stdout: "ignore", stderr: "ignore" });
  holders.set(id, holder);
  for (let i = 0; i < 250 && !existsSync(ready); i++) await Bun.sleep(20);
  if (!existsSync(ready)) throw new Error(`Rollout holder did not start for ${id}`);
}

async function answer(m: Request): Promise<ResponseBody | null> {
  const how = mode();
  if (how === "hang") return null; // never answers
  switch (m.method) {
    case "initialize": return { result: { userAgent: "qa-stand-in" } };
    // Match the current permission read contract used before remote resume.
    case "config/read": return { result: { config: { approvals_reviewer: "user", sandbox_workspace_write: { writable_roots: ["/extra-root"], network_access: true } } } };
    case "thread/start": {
      if (how === "refuse") return { error: { code: -32600, message: "qa stand-in refuses thread/start" } };
      if (how === "malformed") return { result: { thread: { id: "not-a-uuid" } } };
      const id = crypto.randomUUID();
      const path = join(home, "sessions", `rollout-${id}.jsonl`);
      threads.set(id, { path, cwd: m.params?.cwd ?? "" });
      return { result: { thread: { id, path, name: null } } };
    }
    case "thread/name/set": {
      const id = m.params?.threadId ?? "";
      if (!threads.has(id)) return { error: { code: -32600, message: `no thread ${id}` } };
      if (how !== "norollout") await liveThread(id, m.params?.name ?? "");
      return { result: {} };
    }
    case "thread/turns/list": {
      const running = existsSync(join(tools, `turn-${m.params?.threadId}`));
      return { result: { data: [{ id: running ? "t-run" : "t-old", status: running ? "inProgress" : "completed" }] } };
    }
    case "turn/interrupt": {
      const f = join(tools, `turn-${m.params?.threadId}`);
      if (!existsSync(f)) return { error: { code: -32600, message: "no running turn" } };
      rmSync(f);
      return { result: {} };
    }
    default: return { result: {} };
  }
}

const server = Bun.serve({
  unix: socket,
  fetch(req, srv) { return srv.upgrade(req) ? undefined : new Response("websocket only", { status: 400 }); },
  websocket: {
    async message(ws, text) {
      let m: Request;
      try { m = JSON.parse(String(text)) as Request; } catch (error) { console.error(`Invalid request: ${error}`); return; }
      record(m);
      if (m.id === undefined || m.id === null) return; // a notification
      try {
        const a = await answer(m);
        if (a) ws.send(JSON.stringify({ id: m.id, ...a }));
      } catch (e) {
        console.error(`answer ${m.method} failed: ${(e as Error).stack ?? e}`);
        ws.send(JSON.stringify({ id: m.id, error: { code: -32603, message: String(e) } }));
      }
    },
  },
});

// Release threads on request (OQ-2 / 6d), and end holders on exit.
setInterval(() => {
  for (const [id, h] of holders) {
    if (existsSync(join(tools, `release-${id}`))) { h.kill(); holders.delete(id); }
  }
}, 200);
const stop = () => { for (const h of holders.values()) h.kill(); server.stop(true); try { unlinkSync(socket); } catch (error) { if ((error as NodeJS.ErrnoException).code !== "ENOENT") console.error(`Socket cleanup: ${error}`); } process.exit(0); };
process.on("SIGTERM", stop);
process.on("SIGINT", stop);
console.log(`stand-in app server on ${socket} pid ${process.pid}`);
