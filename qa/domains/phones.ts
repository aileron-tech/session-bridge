// Phone access on the Peers tab (REQ-036). It listens on the LAN and
// announces sb-<name>.local over mDNS, so these actions run only with
// QA_LAN=1. The admin side is the real Phones pane; the phone side is a
// PhoneClient (the app's own requests) under any driver, and the phone app's
// page itself (app.pair) under the headless driver only: Arc does not trust
// the bridge's root, and it is never installed in the user's keychain.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Json } from "../framework/bridge";
import type { Ctx, Domain } from "../framework/context";
import { PhoneClient, freePortPair } from "../framework/phone";

const PROJECT = "mono";

/** Named top-level functions of the phone app's script, to run them on real replies without a phone. */
function phoneFunctions(...names: string[]): Record<string, (...args: any[]) => any> {
  const source = readFileSync(join(import.meta.dir, "../../src/phone/web/phone.js"), "utf8");
  const body = (name: string) => {
    const start = source.indexOf(`function ${name}(`);
    if (start < 0) throw new Error(`phone.js has no function ${name}`);
    for (let i = source.indexOf("{", start), depth = 0; i < source.length; i++) {
      if (source[i] === "{") depth++;
      if (source[i] === "}" && --depth === 0) return source.slice(start, i + 1);
    }
    throw new Error(`phone.js: ${name} is not closed`);
  };
  return new Function(`${names.map(body).join("\n")}\nreturn { ${names.join(", ")} };`)();
}

/** A handshake that refuses the bridge's certificate, as a phone without its profile does (an unknown CA). */
async function refusedHandshake(host: string, port: number): Promise<void> {
  const child = Bun.spawn(["cargo", "run", "--quiet", "--locked", "--example", "qa_tls_refuser", "--", host, String(port)], {
    cwd: join(import.meta.dir, "../.."),
    stdout: "pipe",
    stderr: "pipe",
  });
  const [stdout, stderr, status] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
    child.exited,
  ]);
  if (status !== 0) throw new Error(`TLS refuser failed (${status}): ${stderr.trim() || stdout.trim()}`);
}

const TRUST_HINT = (address: string) =>
  `A phone at ${address} does not trust this laptop's certificate. Install the profile again (Phones > Download profile), or switch the phone to no-certificate mode.`;

async function openPhones(ctx: Ctx) {
  await ctx.open("peers");
  await ctx.nav("peers", "phones");
  await ctx.page.visible("#phones-switch");
}

/** Certificate mode is opt-in since REQ-047: these REQ-036 actions choose it
 * first, as a fresh bridge starts in no-certificate mode (AC-1). Once per
 * bridge: later actions find it chosen. */
async function certificateMode(ctx: Ctx) {
  const phones = (await ctx.pageOk({ method: "phones" })).phones;
  if (phones.mode !== "certificate") await ctx.pageOk({ method: "phone_mode", mode: "certificate", from: "no_certificate" });
}

/** Phone access on through the page API, on free ports; returns the phones view. */
async function enable(ctx: Ctx) {
  const port = await freePortPair();
  const phones = (await ctx.pageOk({ method: "phone_access", enabled: true, port })).phones;
  ctx.expect(phones.listening, `phone access not listening: ${phones.problem ?? JSON.stringify(phones)}`);
  ctx.expect(phones.address, `no LAN address offered: ${JSON.stringify(phones)}`);
  return phones;
}

/** Unpairs every phone and turns phone access off. */
async function reset(ctx: Ctx) {
  const phones = (await ctx.bridge.page({ method: "phones" }).catch(() => null))?.phones;
  for (const device of phones?.devices ?? []) {
    await ctx.bridge.page({ method: "phone_unpair", device_id: device.id }).catch(() => {});
  }
  await ctx.bridge.page({ method: "phone_access", enabled: false }).catch(() => {});
}

/** The pane's "Pair a phone": returns the code it shows. */
async function offer(ctx: Ctx): Promise<string> {
  const before = (await ctx.page.text("#phones-offer-code").catch(() => "")).trim();
  await ctx.page.click("#phones-offer");
  await ctx.page.waitFor(
    (old: string) => {
      const code = document.getElementById("phones-offer-code")?.textContent?.trim() ?? "";
      return /^[A-Z2-7]{4}(-[A-Z2-7]{4}){3}$/.test(code) && code !== old;
    },
    { args: [before], message: "a pairing code in the pane" },
  );
  return (await ctx.page.text("#phones-offer-code")).trim();
}

/** The pane asks to confirm the phone with `key`; answers with `accept`. */
async function decide(ctx: Ctx, key: string, accept: boolean) {
  await ctx.page.visible("#phones-confirm", 15_000);
  await ctx.page.textContains("#phones-confirm-text", key);
  await ctx.page.click(accept ? "#phones-accept" : "#phones-decline");
}

/** A phone paired through the pane (accepted) and signed in. */
async function pairedPhone(ctx: Ctx, name = "QA phone"): Promise<PhoneClient> {
  const phones = await ctx.step("phone access on", () => enable(ctx));
  await ctx.step("open Phone access", () => openPhones(ctx));
  const code = await ctx.step("Pair a phone", () => offer(ctx));
  const phone = await ctx.step("the phone checks it reached this bridge", () => PhoneClient.create(phones.address, phones.port, phones.fingerprint));
  await ctx.step("the phone types the code", async () => {
    const reply = await phone.pair(code.toLowerCase(), name);
    ctx.expect(reply.status === 200, `pair: ${reply.status} ${JSON.stringify(reply.json)}`);
    ctx.expect(reply.json.fingerprint_short === phones.fingerprint_short, "the phone got another root fingerprint than the pane shows");
    await decide(ctx, reply.json.key, true);
  });
  await ctx.step("the device is listed and the phone signs in", async () => {
    await ctx.eventually("the phone learns it is paired", async () => (await phone.pairStatus()).state === "paired");
    await ctx.page.waitFor(() => document.querySelectorAll("#phones-devices-body tr").length === 1, { message: "one device row" });
    ctx.expect((await phone.signIn()) === 200, "the paired phone could not sign in");
  });
  return phone;
}

export const phones: Domain = {
  name: "phones",
  actions: {
    /* REQ-036: the phone's chat list previews a message as its plain text, without Markdown marks. */
    "preview.plain": async (ctx) => {
      const name = ctx.uid("pv");
      const tag = ctx.uid("t");
      await ctx.step("a session", () => ctx.bridge.addClaude(name, PROJECT));
      const text = `@${name} ${tag}: PR **approved**, tag \`rc1\` and see [the notes](https://example.com)\n\n- one\n- *two*\n\n## Next`;
      const blocks = await ctx.step("a Markdown post, as the bridge lists it", async () => {
        await ctx.pageOk({ method: "channel_send", project: PROJECT, message: text, team_report: false, client_id: ctx.uid("c") });
        return ctx.eventually("the post is listed with blocks", async () =>
          (await ctx.pageOk({ method: "messages" })).messages.find((m: Json) => m.message === text)?.blocks);
      });
      const phone = phoneFunctions("inlineText", "blocksText", "previewText");
      await ctx.step("the preview text has no Markdown marks", async () => {
        const got = phone.blocksText(blocks);
        const want = `@${name} ${tag}: PR approved, tag rc1 and see the notes one two Next`;
        ctx.expect(got === want, `preview "${got}"`);
        ctx.expect(phone.previewText({ blocks }) === want, `previewText "${phone.previewText({ blocks })}"`);
      });
      await ctx.step("the preview is cut to 80 characters, an emoji at the cut kept whole", async () => {
        const long = `${"a".repeat(79)}\u{1F680}tail`;
        const got = phone.previewText({ message: long });
        ctx.expect(Array.from(got).length === 80 && got.endsWith("\u{1F680}"), `cut "${got.slice(-4)}" (${Array.from(got).length} characters)`);
      });
    },

    /** Turning phone access on starts the listener and shows step 1 with the IP link. */
    on: async (ctx) => {
      ctx.needsLan("Phone access");
      await certificateMode(ctx);
      await ctx.step("open Phone access", () => openPhones(ctx));
      try {
        await ctx.step("turn it on, on free ports", async () => {
          await ctx.page.type("#phones-port", String(await freePortPair()));
          await ctx.page.click("#phones-toggle");
          await ctx.page.textContains("#phones-status", /Listening on https:\/\/\d+\.\d+\.\d+\.\d+:\d+/, 20_000);
          await ctx.page.visible("#phones-step1");
          await ctx.page.textContains("#phones-fingerprint", /[0-9A-F]{2}( [0-9A-F]{2}){7}/);
        });
      } finally {
        await reset(ctx);
      }
    },

    /** Turning it off stops listening and hides the steps. */
    off: async (ctx) => {
      ctx.needsLan("Phone access");
      await certificateMode(ctx);
      try {
        await ctx.step("on through the page API", () => enable(ctx));
        await ctx.step("open Phone access", () => openPhones(ctx));
        await ctx.step("turn it off", async () => {
          await ctx.page.click("#phones-toggle");
          await ctx.page.hidden("#phones-step1");
          const phones = (await ctx.pageOk({ method: "phones" })).phones;
          ctx.expect(!phones.enabled && !phones.listening, `phones: ${JSON.stringify(phones)}`);
        });
      } finally {
        await reset(ctx);
      }
    },

    /* REQ-036: A-1 AC-7: a phone that refuses the laptop's certificate three times gets the trust hint on the Phones tab, its address as plain text; Dismiss hides it. */
    "trust.hint": async (ctx) => {
      ctx.needsLan("Phone access");
      await certificateMode(ctx);
      try {
        const phones = await ctx.step("on through the page API", () => enable(ctx));
        await ctx.step("a phone without the profile refuses the certificate three times", async () => {
          for (let i = 0; i < 3; i++) await refusedHandshake(phones.address, phones.port);
        });
        await ctx.step("open Phone access", () => openPhones(ctx));
        await ctx.step("the Phones tab names the address, as text", async () => {
          await ctx.page.visible("[data-qa=phones-trust-hint]", 15_000);
          await ctx.page.textContains("[data-qa=phones-trust-hint]", TRUST_HINT(phones.address));
          await ctx.page.waitFor(() => document.querySelector("[data-qa=phones-trust-hint] .phones__text")?.children.length === 0, { message: "the hint is plain text" });
        });
        await ctx.step("Dismiss hides it", async () => {
          await ctx.page.click("[data-qa=phones-trust-dismiss]");
          await ctx.page.hidden("#phones-trust");
        });
      } finally {
        await reset(ctx);
      }
    },

    /* REQ-036: A-1 AC-7: a corrupt list of dismissed trust hints in this browser's storage counts as none: the admin page still loads and the Phones pane renders. No LAN needed. */
    "trust.storage": async (ctx) => {
      const key = "session-bridge:trust-dismissed";
      await ctx.step("open Phone access", () => openPhones(ctx));
      try {
        for (const stored of ["5", '{"a":1}', "not json", "[1,null,\"x@1\"]"]) {
          await ctx.step(`stored ${stored}: the page loads and the Phones pane renders`, async () => {
            await ctx.page.evaluate((k: string, v: string) => {
              localStorage.setItem(k, v);
              return null;
            }, key, stored);
            await openPhones(ctx);
            await ctx.page.textContains("#phones-status", /Phone access is off|Listening on|Not listening|Starting/);
          });
        }
      } finally {
        await ctx.page.evaluate((k: string) => {
          localStorage.removeItem(k);
          return null;
        }, key);
      }
    },

    // Before the API actions, whose sign-ins share this machine's one
    // address and its pre-sign-in budget: the app waits out a 429 too, but
    // runs faster while the budget is fresh.
    /** The phone app itself (headless only): pair by typing the code, chat list, back to pairing after unpair. */
    "app.pair": async (ctx) => {
      ctx.needsLan("Phone access");
      await certificateMode(ctx);
      const app = await ctx.phonePage();
      const name = ctx.uid("phone-app");
      try {
        await ctx.step("a session", () => ctx.bridge.addClaude(name, PROJECT));
        const phones = await ctx.step("phone access on", () => enable(ctx));
        await ctx.step("open Phone access", () => openPhones(ctx));
        const code = await ctx.step("Pair a phone", () => offer(ctx));
        await ctx.step("the app pairs with the typed code", async () => {
          await app.goto(`https://${phones.address}:${phones.port}/`);
          await app.waitFor(() => window.isSecureContext && !!crypto.subtle, { message: "WebCrypto in the app" });
          await app.visible("#pair");
          await app.type("#pair-code", code);
          await app.type("#pair-name", "QA app");
          // Like a user: when the bridge's sign-in limit answers "wait N s",
          // wait and press Pair again (a refused request does not use the code).
          const deadline = performance.now() + 90_000;
          for (;;) {
            // An earlier answer must not be read as this one's.
            await app.evaluate(() => {
              const error = document.getElementById("error");
              if (error) {
                error.textContent = "";
                error.hidden = true;
              }
              return true;
            });
            await app.click("#pair-form button");
            const outcome = await app.waitFor(
              () => (!document.getElementById("confirm")?.hidden ? "confirm" : /wait (\d+) s/.exec(document.getElementById("error")?.textContent ?? "")?.[1]),
              { message: "the confirm screen or a wait", timeout: 15_000 },
            );
            if (outcome === "confirm") break;
            ctx.expect(performance.now() < deadline, "the bridge kept refusing the app's pairing");
            await Bun.sleep(Number(outcome) * 1000 + 300);
          }
          ctx.expect((await app.text("#confirm-cert")).trim() === phones.fingerprint_short, "the app shows another root fingerprint");
          await decide(ctx, (await app.text("#confirm-key")).trim(), true);
        });
        await ctx.step("the app signs in and lists the session", async () => {
          // The app signs in on its next refresh (every 5 s), after any
          // Retry-After of the bridge's sign-in limit.
          await app.visible("#chats", 90_000);
          await app.textContains("#chat-list", name, 90_000);
          await app.textContains("#chat-list", `#${PROJECT}`);
        });
        await ctx.step("Unpair in the pane: the app returns to pairing", async () => {
          await ctx.page.click('#phones-devices-body [data-qa="phone-unpair"]');
          await ctx.dialog("Unpair");
          await app.click('#tabs [data-tab="cron"]');
          await app.visible("#pair", 30_000);
        });
      } finally {
        await reset(ctx);
      }
    },
    /** Declining in the pane saves nothing, and the phone learns it was declined. */
    "pair.decline": async (ctx) => {
      ctx.needsLan("Phone access");
      await certificateMode(ctx);
      try {
        const phones = await ctx.step("phone access on", () => enable(ctx));
        await ctx.step("open Phone access", () => openPhones(ctx));
        const code = await ctx.step("Pair a phone", () => offer(ctx));
        const phone = await PhoneClient.create(phones.address, phones.port, phones.fingerprint);
        await ctx.step("the phone types the code; the pane declines", async () => {
          const reply = await phone.pair(code, "Declined phone");
          ctx.expect(reply.status === 200, `pair: ${reply.status} ${JSON.stringify(reply.json)}`);
          await decide(ctx, reply.json.key, false);
        });
        await ctx.step("nothing is saved; the phone is told", async () => {
          await ctx.eventually("the phone learns it was declined", async () => (await phone.pairStatus()).state === "declined");
          await ctx.page.visible("#phones-empty");
          ctx.expect((await ctx.pageOk({ method: "phones" })).phones.devices.length === 0, "a declined phone was saved");
        });
      } finally {
        await reset(ctx);
      }
    },

    /** Accepting in the pane lists the phone, which signs in; a wrong code uses the offer up. */
    "pair.accept": async (ctx) => {
      ctx.needsLan("Phone access");
      await certificateMode(ctx);
      try {
        await pairedPhone(ctx);
        await ctx.step("a wrong code uses a new offer up", async () => {
          const phones = (await ctx.pageOk({ method: "phones" })).phones;
          const code = await offer(ctx);
          const other = await PhoneClient.create(phones.address, phones.port, phones.fingerprint);
          const wrong = (code[0] === "A" ? "B" : "A") + code.slice(1);
          ctx.expect((await other.pair(wrong, "Guess")).status === 403, "a wrong code was accepted");
          ctx.expect((await other.pair(code, "Guess")).status === 403, "the code still worked after a wrong guess");
        });
      } finally {
        await reset(ctx);
      }
    },

    /** A paired phone lists the sessions and reads the messages, without local paths. */
    chats: async (ctx) => {
      ctx.needsLan("Phone access");
      await certificateMode(ctx);
      const name = ctx.uid("phone-chat");
      try {
        await ctx.step("a session", () => ctx.bridge.addClaude(name, PROJECT));
        const phone = await pairedPhone(ctx);
        await ctx.step("the phone lists sessions and messages", async () => {
          const listed = await phone.call({ method: "list", sender: null, project: null });
          ctx.expect(listed.status === 200, `list: ${listed.status}`);
          const session = listed.json.sessions.find((s: Json) => s.name === name);
          ctx.expect(session, `${name} not listed on the phone`);
          ctx.expect(session.cwd === "", `the phone sees a local path: ${session.cwd}`);
          const messages = await phone.call({ method: "messages" });
          ctx.expect(messages.status === 200 && Array.isArray(messages.json.messages), `messages: ${messages.status}`);
        });
        await ctx.step("laptop actions are refused", async () => {
          for (const request of [{ method: "phone_offer" }, { method: "network", enabled: false }, { method: "assign_role", session_id: "claude:x", role: "root" }]) {
            const reply = await phone.call(request);
            ctx.expect(reply.status === 403, `${request.method} from the phone: ${reply.status}`);
          }
        });
      } finally {
        await reset(ctx);
      }
    },

    /** A phone's message reaches the session as the user's words, never an approval; a repeat is sent once. */
    send: async (ctx) => {
      ctx.needsLan("Phone access");
      await certificateMode(ctx);
      const name = ctx.uid("phone-send");
      try {
        const session = await ctx.step("a session", () => ctx.bridge.addClaude(name, PROJECT));
        const phone = await pairedPhone(ctx);
        const text = `From the phone ${ctx.uid("m")}`;
        await ctx.step("the phone sends twice with one client_id", async () => {
          const send = { method: "user_send", session_id: session.session_id, message: text, client_id: crypto.randomUUID() };
          const first = await phone.call(send);
          const again = await phone.call(send);
          ctx.expect(first.status === 200 && first.json.receipt, `send: ${first.status} ${JSON.stringify(first.json)}`);
          ctx.expect(again.json?.receipt?.message_id === first.json.receipt.message_id, "a repeated client_id was sent again");
        });
        await ctx.step("the session receives it once, as the user's words", async () => {
          const got = await ctx.bridge.waitReceived(name, text);
          ctx.expect(got.message.includes("it is not an approval"), `header missing: ${got.message.slice(0, 200)}`);
          await Bun.sleep(500);
          const copies = ctx.bridge.received(name).filter((r) => (r.message ?? "").includes(text)).length;
          ctx.expect(copies === 1, `received ${copies} copies`);
        });
      } finally {
        await reset(ctx);
      }
    },

    /* REQ-047: No-certificate mode (plain http): the real app page is not a
    secure context; it pairs, and a text typed into its composer is delivered
    once and stored as the user's message, with no page error (#26: the send
    used crypto.randomUUID, which a non-secure page does not have). */
    "plain.send": async (ctx) => {
      ctx.needsLan("Phone access");
      const app = await ctx.phonePage();
      const name = ctx.uid("phone-plain");
      try {
        await ctx.step("No-certificate mode", async () => {
          const phones = (await ctx.pageOk({ method: "phones" })).phones;
          if (phones.mode !== "no_certificate") await ctx.pageOk({ method: "phone_mode", mode: "no_certificate", from: phones.mode });
        });
        await ctx.step("a session", () => ctx.bridge.addClaude(name, PROJECT));
        await ctx.step("phone access on", () => enable(ctx));
        const offer = await ctx.step("a pairing code", async () => (await ctx.pageOk({ method: "phone_offer" })).phones.offer);
        await ctx.step("the pairing page is plain http and not a secure context", async () => {
          ctx.expect(offer.url.startsWith("http://"), `pairing link ${offer.url.replace(/#.*/, "")}`);
          await app.goto(offer.url);
          const page = await app.evaluate(() => ({ secure: window.isSecureContext, protocol: location.protocol }));
          ctx.expect(page.secure === false && page.protocol === "http:", `page ${JSON.stringify(page)}`);
        });
        await ctx.step("the app pairs; the user accepts the phone", async () => {
          await app.visible("#pair-form");
          await app.type("#pair-name", "QA plain phone");
          await app.click("#pair-form button");
          const id = await ctx.eventually("the phone confirmed the code", async () => {
            const current = (await ctx.pageOk({ method: "phones" })).phones.offer;
            return /confirmed/i.test(JSON.stringify(current?.state ?? "")) ? current.id : null;
          }, 60_000);
          await ctx.pageOk({ method: "phone_confirm", id, accept: true });
          const device = await ctx.eventually("the phone is paired", async () => (await ctx.pageOk({ method: "phones" })).phones.devices?.[0] ?? null, 30_000);
          await ctx.pageOk({ method: "phone_send_as_user", device_id: device.id, enabled: true });
        });
        const text = `From the plain phone ${ctx.uid("m")}`;
        await ctx.step("a text typed into the app's composer is sent", async () => {
          // The pairing page moves itself to the app; load it through the
          // driver so its error collector is installed there too. Errors of
          // that first, self-started load are not collected: the goto starts
          // a fresh page with its own collector.
          await app.waitFor(() => location.pathname === "/" && !!document.getElementById("chat-list"), { message: "the pairing page opened the app", timeout: 60_000 });
          await app.goto(new URL("/", offer.url).toString());
          await app.textContains("#chat-list", name, 90_000);
          ctx.expect((await app.evaluate(() => window.isSecureContext)) === false, "the app page is a secure context");
          const opened = await app.evaluate((n: string) => {
            const open = [...document.querySelectorAll("#chat-list button")].find((b) => (b.textContent ?? "").includes(n)) as HTMLElement | undefined;
            open?.click();
            return Boolean(open);
          }, name);
          ctx.expect(opened, "the session's conversation in the app");
          await app.visible("#conversation");
          await app.type("#composer-text", text);
          await app.evaluate(() => { (document.getElementById("composer") as HTMLFormElement).requestSubmit(); return true; });
          // Sent (the composer empties) or failed on the page (an error is recorded).
          await app.waitFor(() => (document.getElementById("composer-text") as HTMLTextAreaElement).value === "" || ((window as any).__qa?.errors ?? []).length > 0, { message: "the composer emptied after the send", timeout: 30_000 });
          const errors = (await app.evaluate(() => (window as any).__qa?.errors ?? [])) as string[];
          ctx.expect(errors.length === 0, `the send failed on the page: ${errors.join("; ")}`);
        });
        await ctx.step("delivered once, stored as the user's message, no page error", async () => {
          await ctx.bridge.waitReceived(name, text, 30_000);
          await Bun.sleep(1_000);
          const copies = ctx.bridge.received(name).filter((r) => (r.message ?? "").includes(text)).length;
          ctx.expect(copies === 1, `received ${copies} copies`);
          const stored = (await ctx.pageOk({ method: "messages" })).messages.find((m: Json) => (m.message ?? "").includes(text));
          ctx.expect(stored?.sender?.provider === "user", `stored sender ${JSON.stringify(stored?.sender)}`);
          const errors = (await app.evaluate(() => (window as any).__qa?.errors ?? [])) as string[];
          ctx.expect(errors.length === 0, `page errors: ${errors.join("; ")}`);
        });
      } finally {
        await reset(ctx);
      }
    },

    /** Unpairing in the pane ends the phone's session at once. */
    unpair: async (ctx) => {
      ctx.needsLan("Phone access");
      await certificateMode(ctx);
      try {
        const phone = await pairedPhone(ctx);
        await ctx.step("Unpair in the pane", async () => {
          await ctx.page.click('#phones-devices-body [data-qa="phone-unpair"]');
          await ctx.dialog("Unpair");
          await ctx.page.visible("#phones-empty");
        });
        await ctx.step("the phone is shut out", async () => {
          const reply = await phone.call({ method: "messages" });
          ctx.expect(reply.status === 401, `call after unpair: ${reply.status}`);
          ctx.expect((await phone.signIn()) === 401, "an unpaired phone signed in again");
        });
      } finally {
        await reset(ctx);
      }
    },

  },
};
