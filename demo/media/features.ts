// README media for a release's newer features, without Docker: a scratch
// bridge (its own HOME and SESSION_BRIDGE_STATE under /tmp, as qa/ starts
// it) with stand-in sessions and an invented shop project, seeded with
// issues across the lanes, requirements traced to tests, and a session the
// bridge started (for the Restart dialog). Headless Chrome at 1440x900:
// PNGs to $MEDIA_OUT/shots, and with `record` a short tour as frames in
// $MEDIA_OUT/frames for features.sh to assemble. Nothing is read from this
// machine's own bridge; every name is invented.
//   bun features.ts [record] [only...]   e.g. bun features.ts issues workflow
import { mkdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { launch } from "../../qa/framework/browser";
import { Bridge } from "../../qa/framework/bridge";

type Json = Record<string, any>;

const MEDIA = process.env.MEDIA_OUT ?? "/tmp/session-bridge-media";
const OUT = join(MEDIA, "shots");
const FRAMES = join(MEDIA, "frames");
mkdirSync(OUT, { recursive: true });
const args = process.argv.slice(2);
const recording = args.includes("record");
const only = args.filter((a) => a !== "record");
const want = (name: string) => only.length === 0 || only.includes(name);

const bridge = await Bridge.start("a");
const ok = async (request: Json) => {
  const reply = await bridge.page(request);
  if (reply.result === "error") throw new Error(`${request.method}: ${reply.message}`);
  return reply;
};
const rpc = async (request: Json) => {
  const reply = await bridge.rpc(request);
  if (reply.result === "error") throw new Error(`${request.method}: ${reply.message}`);
  return reply;
};

// ---- the demo project --------------------------------------------------
const PROJECT = "shop";
const names = { dev: "shop-developer-1", dev2: "shop-developer-2", rv: "shop-reviewer-1", qa: "shop-qa-1", an: "shop-analyst-1" };
const roles: [string, string, string][] = [
  ["developer", names.dev, "You build the shop's checkout."],
  ["reviewer", names.rv, "You review changes before QA."],
  ["qa", names.qa, "You test each change before it is released."],
  ["requirements", names.an, "You keep the shop's requirements."],
];
// The header names this bridge "laptop-a", not this machine.
await ok({ method: "network", enabled: false, name: "laptop-a" });
const ids: Record<string, string> = {};
for (const key of ["dev", "dev2", "rv", "qa", "an"] as const) {
  const s = await bridge.addClaude(names[key], PROJECT);
  ids[key] = s.session_id;
}
const folder = (await bridge.waitSession(names.dev)).cwd as string;
for (const [role, name, prompt] of roles) {
  await ok({ method: "save_role", name: role, prompt, previous: null }).catch(() => null);
  await ok({ method: "assign_role", session_id: ids[Object.entries(names).find(([, n]) => n === name)![0]], role });
}
await ok({ method: "assign_role", session_id: ids.dev2, role: "developer" });

// Requirements, written by the analyst as its tools would.
const requirement = async (text: string, fields: Json = {}) =>
  (await rpc({ method: "create_requirement", sender: ids.an, text, level: "high", note: "", ...fields })).requirement.id as string;
const total = await requirement("Checkout computes the order total with discounts and VAT.");
const guest = await requirement("A guest can check out without an account.");
const coupon = await requirement("An expired coupon is refused with a message.", { level: "low", parent: total });
const email = await requirement("The order email lists the VAT of each line.");
await requirement("Payment retries once after a gateway timeout.", { level: "low", parent: total });
for (const id of [total, guest, coupon]) await rpc({ method: "update_requirement", sender: ids.an, id, status: "approved", note: "agreed with the team" });

// Issues across the lanes, moved by the sessions as the workflow asks.
const issue = async (sender: string, fields: Json) =>
  (await rpc({ method: "create_issue", sender, criteria: ["It works as the requirement says"], note: "", ...fields })).issue.number as number;
const move = (sender: string, number: number, to: string, extra: Json = {}) =>
  rpc({ method: "move_issue", sender, number, to, note: extra.note ?? `to ${to}`, ...extra });
const cart = await issue(ids.dev, { title: "Cart total ignores discounts", owner: names.dev, reviewer: names.rv, qa_owner: names.qa, requirements: [total], priority: 1 });
const button = await issue(ids.dev, { title: "Checkout button stays disabled on Safari", owner: names.dev, reviewer: names.rv, priority: 2 });
const coupons = await issue(ids.dev, { title: "Coupon field accepts expired codes", owner: names.dev2, requirements: [coupon], priority: 1 });
await issue(ids.an, { title: "Order email misses the VAT line", requirements: [email], priority: 3 });
const postcode = await issue(ids.dev, { title: "Address form loses the postcode", owner: names.dev, reviewer: names.rv, priority: 2 });
const guests = await issue(ids.dev, { title: "Guest checkout", owner: names.dev, reviewer: names.rv, qa_owner: names.qa, requirements: [guest], priority: 1 });
await issue(ids.dev, { title: "Payment retry after a gateway timeout", owner: names.dev, priority: 4 });
for (const n of [cart, button, coupons, postcode, guests]) await move(ids.dev, n, "in-progress");
for (const n of [cart, button, postcode, guests]) await move(ids.dev, n, "review");
for (const n of [cart, guests]) await move(ids.rv, n, "qa", { result: "pass", evidence: "Read the diff; the tests pass." });
await move(ids.rv, postcode, "fix", { result: "not_pass", note: "The postcode is still lost after a validation error." });
await move(ids.qa, guests, "released", { result: "pass", evidence: "Checked out as a guest on three browsers.", commit: "4f2c1e9" });

// The trace: a git repository whose tests name their requirements.
const files: [string, string][] = [
  ["tests/checkout.rs", `/* ${total}: the total applies discounts, then VAT */\n#[test]\nfn total_with_discount_and_vat() {}\n\n/* ${guest}: a guest checks out */\n#[test]\nfn guest_checkout() {}\n`],
  ["src/coupon.rs", `// Refuses expired coupons (${coupon}).\npub fn check() {}\n`],
];
const git = (...a: string[]) => {
  const r = Bun.spawnSync(["git", "-C", folder, ...a], { env: { ...bridge.env, GIT_AUTHOR_NAME: "demo", GIT_AUTHOR_EMAIL: "demo@example.com", GIT_COMMITTER_NAME: "demo", GIT_COMMITTER_EMAIL: "demo@example.com" } });
  if (r.exitCode !== 0) throw new Error(`git ${a.join(" ")}: ${r.stderr}`);
};
git("init", "-q");
for (const [path, text] of files) {
  mkdirSync(dirname(join(folder, path)), { recursive: true });
  writeFileSync(join(folder, path), text);
}
git("add", "--", ...files.map(([p]) => p));

// A session the bridge starts (it has a launch record: Restart is offered).
const started = await ok({ method: "spawn", project: folder, agent: "claude", role: "reviewer", model: null, effort: "high", note: null });
await bridge.waitSession(started.name, 30_000);
// The QA owner waits for its user; the second developer has ended.
bridge.setWaitingFor(names.qa, "Allow Bash: npm test");
bridge.endSession(names.dev2);
await bridge.waitGone(names.dev2);

// ---- the shots ---------------------------------------------------------
const browser = await launch();
const p: any = await browser.page(await bridge.admin());
await p.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await p.visible(".tabs__tab");
const size = (width: number, height = 900) => p.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
const shot = async (name: string) => {
  await Bun.sleep(700);
  await p.screenshot(join(OUT, `${name}.png`));
  console.log("shot", name);
};
const tab = (t: string) => p.click(`.tabs__tab[data-tab="${t}"]`);
const nav = (t: string, key: string) => p.click(`[data-qa="nav:${t}:${key}"]`);
const until = async (what: string, fn: () => Promise<unknown>, ms = 20_000) => {
  const end = Date.now() + ms;
  for (;;) {
    if (await fn()) return;
    if (Date.now() > end) throw new Error(`timed out: ${what}`);
    await Bun.sleep(250);
  }
};
// Widen the page from `width` until the element's content fits its box, so
// no lane or state is cut off at the right edge.
const fitWidth = async (id: string, width: number, height = 900) => {
  const overflow = await p.evaluate((i: string) => {
    const box = document.getElementById(i)!;
    return box.scrollWidth - box.clientWidth;
  }, id);
  if (overflow > 0) await size(width + overflow + 24, height);
  await until(`#${id} to fit`, () => p.evaluate((i: string) => {
    const box = document.getElementById(i)!;
    return box.scrollWidth <= box.clientWidth;
  }, id));
};
// Settled: the summary reads "Trace as of ..." (not "Updating the trace...")
// and the gaps are drawn (a badge per gap, or "No gaps.").
const traceSettled = () => until("the trace", () => p.evaluate(() =>
  /^Trace /.test(document.getElementById("req-trace-state")?.textContent ?? "") &&
  (document.getElementById("req-trace-gaps")?.childElementCount ?? 0) > 0), 30_000);
// The Restart dialog names this run's scratch folder and the stand-in's pid,
// neither of them the demo's: show the folder as ~/work/shop, leave the pid out.
const scrubRestart = () => p.evaluate((dirs: string[]) => {
  const what = document.getElementById("restart-what");
  if (!what) return;
  let text = what.textContent ?? "";
  for (const d of dirs) text = text.split(d).join("~/work/shop");
  what.textContent = text.replace(/ \(pid \d+\)/, "");
}, [realpathSync(folder), folder]);
const openBoard = async () => {
  await tab("issues");
  await p.select("#issues-project", folder);
  await until("the board", () => p.evaluate((f: string) => document.getElementById("issues-board")?.dataset.project === f, folder));
  await nav("issues", "lane:defined");
};

try {
  if (want("issues")) {
    // Wide enough for every lane of the default workflow; as tall as the board.
    await size(1920, 560);
    await openBoard();
    // The chips show the waiting QA owner and the ended developer.
    await until("the chips", () => p.evaluate(() => !!document.querySelector('[data-qa="assignee:QA"][data-state="asking"]') && !!document.querySelector('[data-state="ended"]')));
    await fitWidth("issues-board", 1920, 560);
    await shot("issues");
    await size(1440);
  }
  if (want("issue")) {
    await openBoard();
    await p.click(`article[data-qa="issue:${cart}"] .issue__open`);
    await p.visible('[data-qa="issue-detail"]');
    await shot("issue");
    await p.click('[data-qa="issue-detail-close"]');
  }
  if (want("workflow")) {
    await openBoard();
    await nav("issues", "workflow");
    await p.visible('[data-qa="wf-graph"] svg', 10_000);
    await fitWidth("wf-graph", 1440);
    await shot("workflow");
    await size(1440);
  }
  if (want("requirements")) {
    await tab("requirements");
    await p.select("#requirements-project", folder);
    await traceSettled();
    await shot("requirements");
    await p.click(`[data-qa="req:${total}"]`);
    await Bun.sleep(500);
    await shot("trace");
  }
  if (want("restart")) {
    await tab("chats");
    await p.click(`[data-qa="chat:${(await bridge.waitSession(started.name)).session_id}"]`);
    await p.click('[data-qa="restart-session"]:not([aria-disabled])');
    await p.visible('[data-qa="restart-dialog"]');
    await until("the preview", async () => (await p.text('[data-qa="restart-args"]')).length > 0);
    await scrubRestart();
    await shot("restart");
    await p.click('[data-qa="restart-cancel"]');
  }

  if (recording) {
    // A short tour: the board, a card, the workflow, the requirements and
    // their trace, the Restart dialog. Frames at an even rate for ffmpeg.
    const FPS = 10;
    rmSync(FRAMES, { recursive: true, force: true });
    mkdirSync(FRAMES, { recursive: true });
    let latest: Buffer | null = null;
    p.cdp.on("Page.screencastFrame", (params: any, session: string) => {
      if (session !== p.sessionId) return;
      latest = Buffer.from(params.data, "base64");
      p.send("Page.screencastFrameAck", { sessionId: params.sessionId }).catch(() => {});
    });
    await p.send("Page.startScreencast", { format: "jpeg", quality: 85, maxWidth: 1440, maxHeight: 900 });
    let n = 0;
    // While paused no frames are kept: the tour cuts past a loading state.
    let paused = false;
    const ticker = setInterval(() => {
      if (latest && !paused) writeFileSync(join(FRAMES, `${String(n++).padStart(5, "0")}.jpg`), latest);
    }, 1000 / FPS);
    const wait = (s: number) => Bun.sleep(s * 1000);
    try {
      await openBoard();
      await wait(3);
      await p.click(`article[data-qa="issue:${cart}"] .issue__open`);
      await wait(3);
      await p.click('[data-qa="issue-detail-close"]');
      await nav("issues", "workflow");
      await p.visible('[data-qa="wf-graph"] svg', 10_000);
      // The tour stays 1440 wide: scroll the graph to show its right-hand states.
      await wait(2);
      await p.evaluate(() => document.getElementById("wf-graph")!.scrollTo({ left: 1e5, behavior: "smooth" }));
      await wait(2.5);
      paused = true;
      // The summary still reads "Trace as of ..." from the still; clear it so
      // only the reply to this visit (often "Updating the trace...") counts.
      await p.evaluate(() => { document.getElementById("req-trace-state")!.textContent = ""; });
      await tab("requirements");
      await nav("requirements", "all");
      await traceSettled();
      paused = false;
      await wait(2.5);
      await p.click(`[data-qa="req:${total}"]`);
      await wait(3);
      await tab("chats");
      await p.click(`[data-qa="chat:${(await bridge.waitSession(started.name)).session_id}"]`);
      await wait(1);
      // No frames until the dialog is scrubbed: it first shows this run's
      // scratch folder and the stand-in's pid.
      paused = true;
      await p.click('[data-qa="restart-session"]:not([aria-disabled])');
      await p.visible('[data-qa="restart-dialog"]');
      await until("the preview", async () => (await p.text('[data-qa="restart-args"]')).length > 0);
      await scrubRestart();
      // Drop the held frame and wait for a fresh one of the scrubbed dialog.
      latest = null;
      await until("a scrubbed frame", async () => {
        await p.evaluate(() => { document.body.style.opacity = document.body.style.opacity === "0.999" ? "1" : "0.999"; });
        await Bun.sleep(100);
        return latest !== null;
      });
      paused = false;
      await wait(3.5);
      await p.click('[data-qa="restart-cancel"]');
      await wait(1);
    } finally {
      clearInterval(ticker);
      await p.send("Page.stopScreencast").catch(() => {});
      console.log("frames", n);
    }
  }
} finally {
  await browser.close?.();
  await bridge.stop();
}
