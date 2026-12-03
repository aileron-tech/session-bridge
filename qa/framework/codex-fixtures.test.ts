/* REQ-028, REQ-041: Native-shaped and shim clients and the MCP caller remain owned test processes. */
import { expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Bridge } from "./bridge";

const fixtures = join(import.meta.dir, "codex-fixtures");

type ClientRecord = { pid: number; child?: number; argv: string | string[] };

async function waitForRecord(path: string): Promise<ClientRecord> {
  const deadline = performance.now() + 5000;
  while (performance.now() < deadline) {
    if (existsSync(path)) {
      const content = readFileSync(path, "utf8");
      const newline = content.indexOf("\n");
      if (newline >= 0) return JSON.parse(content.slice(0, newline)) as ClientRecord;
    }
    await Bun.sleep(20);
  }
  throw new Error(`Timed out waiting for a complete client record: ${path}`);
}

/* REQ-041: A partial fixture record is not parsed until its newline is written. */
test("waits for the complete client record", async () => {
  const dir = mkdtempSync(join(tmpdir(), "sb-record-"));
  const file = join(dir, "clients.jsonl");
  try {
    writeFileSync(file, '{"pid":');
    const later = setTimeout(() => writeFileSync(file, '{"pid":42,"argv":[]}\n'), 60);
    try { expect((await waitForRecord(file)).pid).toBe(42); }
    finally { clearTimeout(later); }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

/* REQ-041: A completed malformed record is surfaced rather than retried. */
test("rejects malformed completed client records", async () => {
  const dir = mkdtempSync(join(tmpdir(), "sb-record-"));
  const file = join(dir, "clients.jsonl");
  try {
    writeFileSync(file, '{"pid":}\n');
    await expect(waitForRecord(file)).rejects.toThrow();
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

/* REQ-041: Client stand-ins terminate only their own processes. */
test("native, shim and refused-shape clients record their own process and terminate", async () => {
  const dir = mkdtempSync(join(tmpdir(), "sb-fixtures-"));
  const native = join(dir, "codex");
  const children: ReturnType<typeof Bun.spawn>[] = [];
  const shimChildren: number[] = [];
  try {
    const cc = Bun.spawnSync(["cc", "-O2", "-Wall", "-o", native, join(fixtures, "codex.c")]);
    expect(cc.exitCode).toBe(0);
    for (const [file, subdir] of [[native, "native"], [join(fixtures, "shim/codex"), "shim"], [join(fixtures, "plain/codex"), "plain"]]) {
      const output = join(dir, subdir);
      await Bun.write(join(output, ".keep"), "");
      const child = Bun.spawn([file, "resume", "--remote", "unix://", "thread-id"], { env: { ...process.env, SB_QA_CLIENT_LOGS: output }, stdout: "ignore", stderr: "pipe" });
      children.push(child);
      const log = join(output, "clients.jsonl");
      const record = await waitForRecord(log);
      expect(record.pid).toBe(child.pid);
      expect(record.argv.includes("--remote")).toBe(true);
      if (record.child !== undefined) shimChildren.push(record.child);
      child.kill();
      await child.exited;
      expect(child.exitCode).not.toBeNull();
      if (record.child !== undefined) {
        const deadline = performance.now() + 2000;
        let alive = true;
        while (alive && performance.now() < deadline) {
          try { process.kill(record.child, 0); await Bun.sleep(20); }
          catch (error) {
            if ((error as NodeJS.ErrnoException).code !== "ESRCH") throw error;
            alive = false;
          }
        }
        expect(alive).toBe(false);
        shimChildren.splice(shimChildren.indexOf(record.child), 1);
      }
    }
  } finally {
    for (const child of children) {
      if (child.exitCode === null) child.kill();
      await child.exited;
    }
    for (const pid of shimChildren) {
      try { process.kill(pid, 0); process.kill(pid, "SIGKILL"); }
      catch (error) { if ((error as NodeJS.ErrnoException).code !== "ESRCH") throw error; }
    }
    rmSync(dir, { recursive: true, force: true });
  }
});

/* REQ-028: The recovered MCP caller is identified as its registered session. */
test("the recovered MCP wrapper registers its caller and lists tools", async () => {
  const bridge = await Bridge.start("mcp");
  const sessionId = crypto.randomUUID();
  const project = bridge.project("wrapper");
  const child = Bun.spawn(["python3", "-I", join(fixtures, "mcp_session.py"), bridge.bin, "qa-mcp", sessionId], { cwd: project, env: bridge.env, stdin: "pipe", stdout: "pipe", stderr: "pipe" });
  try {
    await bridge.waitSession("qa-mcp", 20000);
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-03-26", capabilities: {}, clientInfo: { name: "qa", version: "0" } } }) + "\n");
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 2, method: "tools/list", params: {} }) + "\n");
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "list_sessions", arguments: {} } }) + "\n");
    child.stdin.flush();
    const reader = child.stdout.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    const responses = new Map<number, { id?: number; result?: { tools?: { name: string }[] } }>();
    const deadline = performance.now() + 20000;
    let pending = reader.read();
    while ((!responses.has(2) || !responses.has(3)) && performance.now() < deadline) {
      const chunk = await Promise.race([pending, Bun.sleep(1000).then(() => null)]);
      if (!chunk) continue;
      if (chunk.done) break;
      pending = reader.read();
      buffer += decoder.decode(chunk.value, { stream: true });
      let newline = buffer.indexOf("\n");
      while (newline >= 0) {
        const line = buffer.slice(0, newline);
        buffer = buffer.slice(newline + 1);
        const parsed = JSON.parse(line) as { id?: number; result?: { tools?: { name: string }[] } };
        if (parsed.id === 2 || parsed.id === 3) responses.set(parsed.id, parsed);
        newline = buffer.indexOf("\n");
      }
    }
    expect(responses.get(2)?.result?.tools?.some((tool) => tool.name === "list_sessions")).toBe(true);
    expect(JSON.stringify(responses.get(3))).toContain(`claude:${sessionId}`);
  } finally {
    child.stdin.end();
    const exited = await Promise.race([child.exited.then(() => true), Bun.sleep(5000).then(() => false)]);
    if (!exited) { child.kill(); await child.exited; }
    await bridge.stop();
  }
}, 30000);
