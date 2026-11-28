// README screenshots from the Docker demo (invented names only), in headless
// Chrome. Run by run-all.sh after pair.sh, remote.sh and seed.sh; writes PNGs
// to $MEDIA_OUT/shots.   bun capture.ts [only...]   e.g. bun capture.ts run roles
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { launch } from "../../qa/framework/browser";

const DEMO = join(import.meta.dir, "..");
const OUT = join(process.env.MEDIA_OUT ?? "/tmp/session-bridge-media", "shots");
mkdirSync(OUT, { recursive: true });
const only = process.argv.slice(2);
const want = (name: string) => only.length === 0 || only.includes(name);

const sh = (cmd: string) => {
  const r = Bun.spawnSync(["sh", "-c", cmd], { cwd: DEMO });
  if (r.exitCode !== 0) throw new Error(`${cmd}: ${r.stderr.toString()}`);
  return r.stdout.toString();
};
const exec = (svc: string, cmd: string) => sh(`docker compose -f compose.yml exec -T -u dev ${svc} sh -c '${cmd.replace(/'/g, `'"'"'`)}'`);
const page = (json: object) => JSON.parse(exec("laptop-a", `/demo/bin/page '${JSON.stringify(json)}'`));
// A Claude stand-in waits for its user (REQ-042): its own session record.
const setWaiting = (svc: string, name: string, label: string | null) => exec(svc, `python3 - <<'PY'
import glob, json, os
for path in glob.glob(os.path.expanduser("~/.claude/sessions/*.json")):
    record = json.load(open(path))
    if record.get("name") != ${JSON.stringify(name)}: continue
    record.pop("waitingFor", None)
    record["status"] = ${label === null ? '"idle"' : '"waiting"'}
    ${label === null ? "" : `record["waitingFor"] = ${JSON.stringify(label)}`}
    json.dump(record, open(path, "w"))
PY`);

const url = exec("laptop-a", "cat ~/admin-url.txt").trim().replace(/^http:\/\/127\.0\.0\.1:7100\//, "http://127.0.0.1:7101/");
const browser = await launch();
const p: any = await browser.page(url);
const shot = async (name: string) => {
  await Bun.sleep(600);
  await p.screenshot(`${OUT}/${name}.png`);
  console.log("shot", name);
};
const tab = (t: string) => p.click(`.tabs__tab[data-tab="${t}"]`);
const nav = (t: string, key: string) => p.click(`[data-qa="nav:${t}:${key}"]`);
const sessionId = (name: string) => page({ method: "list", sender: null, project: null }).sessions.find((s: any) => s.name === name)?.session_id;

try {
  await p.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await p.visible(".tabs__tab");
  // The Run tab's Codex choice reads the app server's control socket.
  exec("laptop-a", "mkdir -p ~/.codex/app-server-control && touch ~/.codex/app-server-control/app-server-control.sock");

  if (want("channel")) {
    await tab("chats");
    await p.click('[data-qa="channel:shop"]');
    await p.visible('[data-qa^="mention:role:"]');
    await p.click("#composer-text");
    await shot("channel");
  }
  if (want("peers-chats")) {
    await tab("chats");
    await p.select("#group-by", "Peer");
    await p.click('[data-qa="channel:shop"]');
    await shot("chats-peers");
    await p.select("#group-by", "Project");
  }
  if (want("session")) {
    await tab("chats");
    await p.click(`[data-qa="chat:${sessionId("lead")}"]`);
    await p.visible("#composer-text");
    await shot("session");
  }
  if (want("waiting")) {
    setWaiting("laptop-a", "lead", "Allow Bash: npm run build");
    await tab("chats");
    await p.click(`[data-qa="chat:${sessionId("lead")}"]`);
    await p.visible('#thread-badges [data-qa="asking"]', 20_000);
    await shot("waiting");
    setWaiting("laptop-a", "lead", null);
    await p.hidden('#thread-badges [data-qa="asking"]', 20_000);
  }
  if (want("projects")) {
    await tab("projects");
    await nav("projects", "all");
    const star = '[data-qa="project-star"]';
    await p.visible(star);
    if ((await p.evaluate((s: string) => document.querySelector(s)?.getAttribute("aria-pressed"), star)) !== "true") await p.click(star);
    await p.waitFor((s: string) => document.querySelector(s)?.getAttribute("aria-pressed") === "true", { args: [star], message: "starred" });
    await shot("projects");
  }
  if (want("run")) {
    await tab("run");
    await nav("run", "all");
    await shot("run");
  }
  if (want("roles")) {
    // A preset whose text is the project's own (the others are the user's words).
    await tab("roles");
    await nav("roles", "role:reviewer");
    await p.visible("#role-form-title");
    await shot("roles");
  }
  if (want("peers")) {
    await tab("peers");
    await nav("peers", "hosts");
    await shot("peers");
    await nav("peers", "self");
    await Bun.sleep(5500); // one usage poll
    await shot("usage");
  }
  if (want("cron")) {
    await tab("cron");
    await nav("cron", "all");
    await shot("cron");
  }
  if (want("phone")) {
    // No shot of the Phone access pane: it shows the root fingerprint and QR codes.
    if (!page({ method: "phones" }).phones.listening) page({ method: "phone_access", enabled: true, port: 7120 });
    for (const d of page({ method: "phones" }).phones.devices ?? []) page({ method: "phone_unpair", device_id: d.id });
    await tab("peers");
    await nav("peers", "phones");
    await p.click("#phones-offer");
    await p.waitFor(() => /^[A-Z2-7]{4}(-[A-Z2-7]{4}){3}$/.test(document.getElementById("phones-offer-code")?.textContent?.trim() ?? ""), { message: "code" });
    const code = (await p.text("#phones-offer-code")).trim();
    const app: any = await browser.secondPage();
    await app.send("Emulation.setUserAgentOverride", { userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1" });
    await app.send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 2, mobile: true });
    await app.goto("http://sb-laptop-a.local:7121/install");
    await Bun.sleep(800);
    await app.screenshot(`${OUT}/phone-install.png`);
    console.log("shot phone-install");
    await app.goto("https://sb-laptop-a.local:7120/");
    await app.visible("#pair");
    await app.type("#pair-code", code);
    await app.type("#pair-name", "Demo iPhone");
    // Like a user: the bridge's sign-in limit may answer "wait N s".
    for (let tries = 0; ; tries++) {
      await app.evaluate(() => { const e = document.getElementById("error"); if (e) { e.textContent = ""; e.hidden = true; } return true; });
      await app.click("#pair-form button");
      const outcome = await app.waitFor(
        () => (!document.getElementById("confirm")?.hidden ? "confirm" : /wait (\d+) s/.exec(document.getElementById("error")?.textContent ?? "")?.[1]),
        { message: "confirm screen or a wait", timeout: 15_000 },
      );
      if (outcome === "confirm") break;
      if (tries > 6) throw new Error("pairing kept being refused");
      await Bun.sleep(Number(outcome) * 1000 + 300);
    }
    await p.visible("#phones-confirm", 20_000);
    await p.click("#phones-accept");
    await app.visible("#chats", 90_000);
    await app.textContains("#chat-list", "#shop", 90_000);
    await app.evaluate(() => { [...document.querySelectorAll("#chat-list .list__item")].find((b) => b.textContent?.startsWith("#shop"))?.dispatchEvent(new MouseEvent("click", { bubbles: true })); return true; });
    await Bun.sleep(1500);
    await app.screenshot(`${OUT}/phone-app.png`);
    console.log("shot phone-app");
  }
  const errors = await p.takeErrors();
  if (errors.length) throw new Error(`page errors: ${errors.join("; ")}`);
} finally {
  await browser.close();
}
