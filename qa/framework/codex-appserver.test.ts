/* REQ-041: A test app server creates the private Codex control socket. */
import { afterEach, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";

const roots: string[] = [];
const children: ReturnType<typeof Bun.spawn>[] = [];

afterEach(async () => {
  for (const child of children.splice(0)) {
    if (child.exitCode === null) child.kill();
    await child.exited;
  }
  for (const root of roots.splice(0)) rmSync(root, { force: true, recursive: true });
});

/* REQ-041: The private control socket is removed on normal termination. */
test("the stand-in serves the Codex control socket and removes it on exit", async () => {
  const root = mkdtempSync(join(tmpdir(), "sb-remote-"));
  roots.push(root);
  const home = join(root, "home");
  const tools = join(root, "tools");
  const socket = join(home, "app-server-control", "app-server-control.sock");
  const child = Bun.spawn([process.execPath, join(import.meta.dir, "codex-appserver.ts"), "app-server", "--home", home, "--tools", tools, "--log", join(root, "calls.log")], { stdout: Bun.file(join(root, "server.log")), stderr: "pipe" });
  children.push(child);
  const deadline = performance.now() + 5000;
  const ready = () => existsSync(join(root, "server.log")) && readFileSync(join(root, "server.log"), "utf8").includes("stand-in app server on");
  while (!ready() && child.exitCode === null && performance.now() < deadline) await Bun.sleep(20);
  expect(ready()).toBe(true);
  expect(child.exitCode).toBeNull();
  expect(existsSync(socket)).toBe(true);
  child.kill();
  await child.exited;
  expect(existsSync(socket)).toBe(false);
});

/* REQ-041: The recovered control protocol covers permission reads, refusal, hanging, missing rollouts and turn interruption. */
test("the app server preserves remote protocol modes", async () => {
  const { cpSync, mkdirSync, writeFileSync } = await import("node:fs");
  const root = mkdtempSync(join(tmpdir(), "sb-remote-wire-"));
  roots.push(root);
  const home = join(root, "home");
  const tools = join(root, "tools");
  mkdirSync(tools, { recursive: true });
  cpSync(join(import.meta.dir, "codex-fixtures/codex-hold"), join(tools, "codex-hold"));
  const socket = join(home, "app-server-control", "app-server-control.sock");
  const child = Bun.spawn([process.execPath, join(import.meta.dir, "codex-appserver.ts"), "app-server", "--home", home, "--tools", tools, "--log", join(root, "calls.log")], { stdout: Bun.file(join(root, "server.log")), stderr: "pipe" });
  children.push(child);
  const deadline = performance.now() + 5000;
  const ready = () => existsSync(join(root, "server.log")) && readFileSync(join(root, "server.log"), "utf8").includes("stand-in app server on");
  while (!ready() && child.exitCode === null && performance.now() < deadline) await Bun.sleep(20);
  expect(ready()).toBe(true);
  expect(existsSync(socket)).toBe(true);

  type Reply = { id: number; result?: { config?: { approvals_reviewer?: string }; thread?: { id: string; path: string }; data?: { status: string }[] }; error?: { message: string } };
  let buffer = new Uint8Array(0);
  let opened = false;
  const pending = new Map<number, (reply: Reply) => void>();
  const cat = (left: Uint8Array, right: Uint8Array) => {
    const joined = new Uint8Array(left.length + right.length);
    joined.set(left); joined.set(right, left.length);
    return joined;
  };
  const connection = await Bun.connect({
    unix: socket,
    socket: {
      data(_connection, chunk) {
        buffer = cat(buffer, new Uint8Array(chunk));
        if (!opened) {
          const header = new TextDecoder().decode(buffer);
          const end = header.indexOf("\r\n\r\n");
          if (end < 0) return;
          if (!header.startsWith("HTTP/1.1 101")) throw new Error("WebSocket upgrade refused");
          opened = true;
          buffer = buffer.slice(end + 4);
        }
        while (buffer.length >= 2) {
          let length = buffer[1] & 0x7f;
          let offset = 2;
          if (length === 126) {
            if (buffer.length < 4) return;
            length = (buffer[2] << 8) | buffer[3]; offset = 4;
          }
          if (buffer.length < offset + length) return;
          const reply = JSON.parse(new TextDecoder().decode(buffer.slice(offset, offset + length))) as Reply;
          buffer = buffer.slice(offset + length);
          pending.get(reply.id)?.(reply);
          pending.delete(reply.id);
        }
      },
    },
  });
  connection.write(`GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${btoa("qa-smoke-key-123")}\r\nSec-WebSocket-Version: 13\r\n\r\n`);
  const call = (id: number, method: string, params: object = {}, timeout = 3000): Promise<Reply> => new Promise((resolve, reject) => {
    const timer = setTimeout(() => { pending.delete(id); reject(new Error(`No reply to ${method}`)); }, timeout);
    pending.set(id, (reply) => { clearTimeout(timer); resolve(reply); });
    const bytes = new TextEncoder().encode(JSON.stringify({ id, method, params }));
    if (bytes.length >= 126) { clearTimeout(timer); pending.delete(id); reject(new Error("Test request is too large")); return; }
    const mask = crypto.getRandomValues(new Uint8Array(4));
    const payload = bytes.map((byte, index) => byte ^ mask[index % 4]);
    connection.write(cat(cat(new Uint8Array([0x81, 0x80 | bytes.length]), mask), payload));
  });
  try {
    expect((await call(1, "config/read")).result?.config?.approvals_reviewer).toBe("user");
    const started = (await call(2, "thread/start", { cwd: root })).result?.thread;
    expect(started).toBeDefined();
    if (!started) throw new Error("No thread in start response");
    writeFileSync(join(tools, "mode"), "norollout");
    await call(3, "thread/name/set", { threadId: started.id, name: "qa" });
    expect(existsSync(started.path)).toBe(false);
    writeFileSync(join(tools, "mode"), "normal");
    await call(4, "thread/name/set", { threadId: started.id, name: "qa" });
    expect(existsSync(started.path)).toBe(true);
    writeFileSync(join(tools, `turn-${started.id}`), "");
    expect((await call(5, "thread/turns/list", { threadId: started.id })).result?.data?.[0]?.status).toBe("inProgress");
    expect((await call(6, "turn/interrupt", { threadId: started.id })).result).toBeDefined();
    expect(existsSync(join(tools, `turn-${started.id}`))).toBe(false);
    writeFileSync(join(tools, "mode"), "refuse");
    expect((await call(7, "thread/start")).error?.message).toContain("refuses");
    writeFileSync(join(tools, "mode"), "hang");
    await expect(call(8, "thread/start", {}, 150)).rejects.toThrow("No reply");
  } finally {
    connection.end();
  }
}, 15000);
