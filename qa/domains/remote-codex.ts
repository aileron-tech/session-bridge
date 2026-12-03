/* REQ-041, REQ-049: Remote Codex lifecycle preserves the app server and thread. */
import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync } from "node:fs";
import { join } from "node:path";
import type { Domain } from "../framework/context";

type Client = { pid: number; argv: string[] };
type Request = { method: string; params?: { threadId?: string; name?: string; approvalPolicy?: string } };

function lines<T>(path: string): T[] {
  return existsSync(path) ? readFileSync(path, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line) as T) : [];
}

function alive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ESRCH") return false;
    throw error;
  }
}

export const remoteCodex: Domain = {
  name: "remoteCodex",
  actions: {
    /* REQ-028, REQ-041, REQ-049: A named remote client restarts and closes without stopping its shared server. */
    lifecycle: async (ctx) => {
      const bridge = ctx.bridge;
      const fixtures = join(import.meta.dir, "../framework/codex-fixtures");
      const tools = join(bridge.dir, "remote-tools");
      const log = join(bridge.dir, "remote-requests.jsonl");
      const clientsFile = join(bridge.dir, "clients.jsonl");
      const serverSocket = join(bridge.home, ".codex/app-server-control/app-server-control.sock");
      const codex = join(bridge.dir, "bin/codex");
      const backup = join(bridge.dir, "bin/codex-original");
      const native = join(bridge.dir, "native-codex");
      const previous = await ctx.pageOk({ method: "spawn_settings" });
      mkdirSync(tools, { recursive: true });
      copyFileSync(join(fixtures, "codex-hold"), join(tools, "codex-hold"));
      chmodSync(join(tools, "codex-hold"), 0o755);
      const compiled = Bun.spawnSync(["cc", "-O2", "-Wall", "-o", native, join(fixtures, "codex.c")]);
      if (compiled.exitCode !== 0) throw new Error(`Could not compile stand-in client: ${compiled.stderr.toString()}`);
      let control: ReturnType<typeof Bun.spawn> | undefined;
      let server: ReturnType<typeof Bun.spawn> | undefined;
      try {
        renameSync(codex, backup);
        copyFileSync(native, codex);
        chmodSync(codex, 0o755);
        control = Bun.spawn([native], { env: { ...bridge.env, SB_QA_CLIENT_LOGS: tools }, stdout: "ignore", stderr: "ignore" });
        server = Bun.spawn([process.execPath, join(import.meta.dir, "../framework/codex-appserver.ts"), "app-server", "--home", join(bridge.home, ".codex"), "--tools", tools, "--log", log], { stdout: "ignore", stderr: "inherit" });
        await ctx.eventually("app server socket", async () => existsSync(serverSocket) && server?.exitCode === null, 5000);
        const project = ctx.uid("rc");
        const role = ctx.uid("dev");
        await bridge.addClaude(ctx.uid("anchor"), project);
        await ctx.pageOk({ method: "save_role", name: role, prompt: `Work as ${role}.`, previous: null });
        await ctx.pageOk({ method: "save_spawn_settings", codex: { approvals: "on-request", flags: "-c sandbox_mode=workspace-write", remote: true } });
        const card = `article.project[data-project="${project}"]`;
        await ctx.step("launch named remote Codex from Projects", async () => {
          await ctx.open("projects");
          await ctx.nav("projects", `project:${project}`);
          const form = `${card} form.project__spawn`;
          await ctx.page.select(`${form} [data-field="agent"]`, "codex");
          await ctx.page.select(`${form} [data-field="role"]`, role);
          await ctx.page.click(`${card} [data-qa="project-start"]`);
          await ctx.page.textContains("#projects-note", "Starting");
        });
        const name = (await ctx.page.text("#projects-note")).match(/Starting (\S+)/)?.[1];
        if (!name) throw new Error("Project page did not report the started name");
        const first = await ctx.eventually("first remote client", async () => lines<Client>(clientsFile)[0], 30000);
        const nameRequest = await ctx.eventually("named thread", async () => lines<Request>(log).find((r) => r.method === "thread/name/set" && r.params?.name === name), 30000);
        const thread = nameRequest.params?.threadId;
        if (!thread) throw new Error("Named request has no thread id");
        const id = `codex:${thread}`;
        const listed = await bridge.waitSession(name, 30000);
        const isRemoteThread = (client: Client) => {
          const remote = client.argv.indexOf("--remote");
          return client.argv[0] === "resume" && remote >= 0 && client.argv[remote + 1] === "unix://" && client.argv.includes(thread);
        };
        ctx.expect(listed.session_id === id && isRemoteThread(first), `launch mismatch: ${JSON.stringify({ listed, first, thread })}`);
        ctx.expect(server?.exitCode === null && alive(first.pid), "app server or first client exited");
        const update = lines<Request>(log).find((r) => r.method === "thread/settings/update" && r.params?.threadId === thread);
        ctx.expect(update?.params?.approvalPolicy === "on-request", `native approval policy: ${JSON.stringify(update)}`);
        await ctx.step("restart the same thread", async () => {
          await ctx.open("chats");
          await ctx.page.click(`[data-qa="chat:${id}"]`);
          await ctx.page.visible("#composer-text");
          await ctx.page.click('[data-qa="restart-session"]:not([aria-disabled])');
          await ctx.page.visible('[data-qa="restart-dialog"]');
          await ctx.page.click('[data-qa="restart-confirm"]');
          await ctx.page.hidden('[data-qa="restart-dialog"]', 15000);
          const second = await ctx.eventually("restarted remote client", async () => lines<Client>(clientsFile)[1], 30000);
          ctx.expect(second.pid !== first.pid && isRemoteThread(second), `restart changed remote thread: ${JSON.stringify(second)}`);
          ctx.expect(!alive(first.pid) && alive(second.pid) && server?.exitCode === null && control?.exitCode === null, "restart affected wrong process");
          const permissionUpdates = lines<Request>(log).filter((r) => r.method === "thread/settings/update" && r.params?.threadId === thread && r.params.approvalPolicy === "on-request");
          ctx.expect(permissionUpdates.length >= 2, `restart omitted approval update: ${JSON.stringify(permissionUpdates)}`);
          await ctx.eventually("restarted client recorded", async () => {
            const preview = await ctx.pageOk({ method: "restart_preview", session_id: id });
            return preview.pid === second.pid && !preview.refused && !preview.error;
          }, 30000);
          await ctx.eventually("same session after restart", async () => (await bridge.sessions()).some((s) => s.session_id === id && s.name === name), 30000);
        });
        await ctx.step("close client and keep thread hidden", async () => {
          const second = lines<Client>(clientsFile)[1];
          await ctx.open("projects");
          await ctx.nav("projects", `project:${project}`);
          await ctx.page.evaluate(() => {
            type FetchCall = (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>;
            const state = window as unknown as { closeResult?: string; originalFetch?: FetchCall; fetch: FetchCall };
            state.originalFetch = state.fetch;
            const original = state.fetch.bind(window);
            state.fetch = async (...args: Parameters<FetchCall>) => {
              const response = await original(...args);
              if (String(args[1]?.body ?? "").includes('"method":"close"')) state.closeResult = await response.clone().text();
              return response;
            };
          });
          await ctx.page.answerDialogs(true);
          await ctx.page.click(`tr[data-qa="project-session:${id}"] [data-qa="project-close"]`);
          await ctx.dialog(`Close ${name}?`);
          await ctx.page.textContains("#projects-note", `Closed ${name}`, 10000);
          await ctx.eventually("closed client exits", async () => !alive(second.pid), 15000);
          const rollout = join(bridge.home, ".codex/sessions", `rollout-${thread}.jsonl`);
          const holders = Bun.spawnSync(["lsof", "-t", rollout]);
          ctx.expect(server?.exitCode === null && control?.exitCode === null && holders.exitCode === 0 && holders.stdout.toString().trim().length > 0, "app server, control process or held thread stopped");
          for (let i = 0; i < 8; i++) {
            ctx.expect(!(await bridge.sessions()).some((s) => s.session_id === id), "closed thread returned to session list");
            await Bun.sleep(500);
          }
        });
      } catch (error) {
        const terminal = readdirSync(bridge.dir).filter((file) => file.startsWith("term-")).map((file) => readFileSync(join(bridge.dir, file), "utf8")).join("\n");
        const dialogs = await ctx.page.dialogs();
        const pageError = await ctx.page.evaluate(() => JSON.stringify({ error: document.getElementById("error")?.textContent, close: (window as unknown as { closeResult?: string }).closeResult }));
        throw new Error(`${error}\ndialogs: ${JSON.stringify(dialogs)}\npage error: ${pageError}\nrequests: ${existsSync(log) ? readFileSync(log, "utf8") : "none"}\nterminal: ${terminal}`);
      } finally {
        await ctx.page.evaluate(() => {
          type FetchCall = (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>;
          const state = window as unknown as { originalFetch?: FetchCall; fetch: FetchCall };
          if (state.originalFetch) { state.fetch = state.originalFetch; delete state.originalFetch; }
        }).catch((error) => console.error(`Restore test fetch: ${error}`));
        if (server) {
          if (server.exitCode === null) server.kill();
          await server.exited;
        }
        if (control) {
          if (control.exitCode === null) control.kill();
          await control.exited;
        }
        if (existsSync(backup)) renameSync(backup, codex);
        await ctx.pageOk({ method: "save_spawn_settings", codex: previous.codex });
      }
    },
  },
};
