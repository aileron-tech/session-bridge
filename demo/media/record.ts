// README screencast from the Docker demo, in headless Chrome: CDP screencast
// frames sampled at a fixed rate into $MEDIA_OUT/frames; run-all.sh assembles
// them with ffmpeg into demo.mp4 and demo.gif.
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { launch } from "../../qa/framework/browser";

const DEMO = join(import.meta.dir, "..");
const FRAMES = join(process.env.MEDIA_OUT ?? "/tmp/session-bridge-media", "frames");
const FPS = 10;
rmSync(FRAMES, { recursive: true, force: true });
mkdirSync(FRAMES, { recursive: true });

const sh = (cmd: string) => {
  const r = Bun.spawnSync(["sh", "-c", cmd], { cwd: DEMO });
  if (r.exitCode !== 0) throw new Error(`${cmd}: ${r.stderr.toString()}`);
  return r.stdout.toString();
};
const url = sh("docker compose -f compose.yml exec -T -u dev laptop-a cat /home/dev/admin-url.txt").trim().replace(/:7100\//, ":7101/");
const browser = await launch();
const p: any = await browser.page(url);
await p.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await p.visible(".tabs__tab");
await p.click('.tabs__tab[data-tab="chats"]');
await p.click('[data-qa="channel:shop"]');
await p.visible("#composer-text");
await Bun.sleep(800);

// The latest frame, written FPS times a second: an even rate for ffmpeg.
let latest: Buffer | null = null;
p.cdp.on("Page.screencastFrame", (params: any, session: string) => {
  if (session !== p.sessionId) return;
  latest = Buffer.from(params.data, "base64");
  p.send("Page.screencastFrameAck", { sessionId: params.sessionId }).catch(() => {});
});
await p.send("Page.startScreencast", { format: "jpeg", quality: 85, maxWidth: 1440, maxHeight: 900 });
let n = 0;
const ticker = setInterval(() => {
  if (latest) writeFileSync(join(FRAMES, `${String(n++).padStart(5, "0")}.jpg`), latest);
}, 1000 / FPS);

const wait = (s: number) => Bun.sleep(s * 1000);
const typeSlowly = async (text: string) => {
  for (const ch of text) {
    await p.send("Input.insertText", { text: ch });
    await Bun.sleep(45);
  }
};
const tab = async (t: string, key?: string) => {
  await p.click(`.tabs__tab[data-tab="${t}"]`);
  if (key) await p.click(`[data-qa="nav:${t}:${key}"]`);
};

try {
  await wait(3); // the #shop channel as it is
  await p.click("#composer-text");
  await wait(1.5); // the mention groups under the thread: everyone, roles, sessions
  await p.click('[data-qa="mention:session:lead"]');
  await typeSlowly("please share the checkout v2 status");
  await wait(1);
  await p.click('[data-qa="composer-send"]');
  await p.textContains("#thread", "Standup", 30_000); // the lead's answer
  await wait(4);
  await tab("projects", "all");
  await wait(4.5);
  await tab("run", "all");
  await wait(4.5);
  await tab("roles", "role:reviewer"); // a preset whose text is the project's own
  await wait(4.5);
  await tab("peers", "hosts");
  await wait(4);
  await p.click('[data-qa="nav:peers:self"]');
  await wait(5);
  await tab("chats");
  await p.click('[data-qa="channel:shop"]');
  await wait(3);
} finally {
  clearInterval(ticker);
  await p.send("Page.stopScreencast").catch(() => {});
  await browser.close();
}
console.log(`frames: ${n} (${(n / FPS).toFixed(1)} s)`);
