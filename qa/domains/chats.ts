// Chats tab: conversations with sessions and channel posts (REQ-019, REQ-020,
// REQ-031). Every send is checked twice: on the page (the hint and the thread)
// and at the stand-in session (what it received).
import type { Ctx, Domain } from "../framework/context";
import { Skip } from "../framework/context";

/** Opens the Chats tab on a session (by name) or a channel ("#project"), by its data-qa hook. */
export async function openConversation(ctx: Ctx, label: string) {
  const hook = label.startsWith("#")
    ? `[data-qa="channel:${label.slice(1)}"]`
    : `[data-qa="chat:${(await ctx.bridge.waitSession(label)).session_id}"]`;
  await ctx.open("chats");
  await ctx.page.click(hook);
  await ctx.page.visible("#composer-text");
}

/** Types `text` and presses Send. */
export async function send(ctx: Ctx, text: string) {
  await ctx.page.type("#composer-text", text);
  await ctx.page.click('[data-qa="composer-send"]');
}

/** The thread selector of the user's message with `text`, by its data-message key. */
async function myMessage(ctx: Ctx, text: string): Promise<string> {
  const key = await ctx.eventually(`the message "${text}"`, async () => ctx.page.evaluate((t: string) => {
    const li = [...document.querySelectorAll("#thread li.msg")].find((x) => x.textContent!.includes(t)) as HTMLElement | undefined;
    return li?.dataset.message ?? null;
  }, text));
  return `#thread li.msg[data-message="${key}"]`;
}

/** A user's message as the bridge has it now. */
async function stored(ctx: Ctx, id: string) {
  return (await ctx.pageOk({ method: "messages" })).messages.find((m: any) => m.message_id === id);
}

/** Sends as the user and returns the message; skips without REQ-046's fields. */
async function sendAsUser(ctx: Ctx, session_id: string, message: string) {
  const reply = await ctx.pageOk({ method: "user_send", session_id, message, team_report: false, client_id: crypto.randomUUID() });
  const id = reply.receipt.message_id;
  const m = await stored(ctx, id);
  if (!m?.change) throw new Skip("the bridge has no message edit yet (REQ-046)");
  return m;
}

export const chats: Domain = {
  name: "chats",
  actions: {
    /* REQ-019: Issue #77 shows delivery failures as readable text, without interpreting reason HTML. */
    "delivery.reasons": async (ctx) => {
      const name = ctx.uid("reason");
      const session = await ctx.bridge.addClaude(name, ctx.uid("reason-project"));
      const text = ctx.uid("failure-message");
      const message = await sendAsUser(ctx, session.session_id, text);
      await openConversation(ctx, name);
      const selector = await myMessage(ctx, text);
      const page = ctx.page as unknown as { send(method: string, params: object): Promise<unknown> };
      if (typeof page.send !== "function") throw new Skip("delivery reflow needs QA_DRIVER=cdp");
      // Only the delivery response is simulated; the real page renders and updates it.
      type Delivery = { state: string; reason?: string };
      type Reply = { messages?: { message_id: string; delivery: Delivery }[] };
      type TestWindow = Window & {
        call: (request: { method: string }) => Promise<Reply>;
        __reasonOriginal?: TestWindow["call"];
        __reasonDelivery?: Delivery;
      };
      await ctx.page.evaluate((id: string) => {
        const view = window as TestWindow;
        const original = view.call;
        view.__reasonOriginal = original;
        view.call = async (request) => {
          const reply = await original(request);
          if (request.method === "messages" && view.__reasonDelivery) {
            for (const item of reply.messages ?? []) {
              if (item.message_id === id) item.delivery = { ...view.__reasonDelivery };
            }
          }
          return reply;
        };
      }, message.message_id);
      try {
        for (const state of ["refused", "uncertain"]) {
          await page.send("Emulation.setDeviceMetricsOverride", { width: state === "refused" ? 1440 : 390, height: 900, deviceScaleFactor: 1, mobile: false });
          const reason = `${state}: <img src=x onerror=alert(1)> delivery cannot be confirmed`;
          await ctx.step(`${state} reason is visible below the message without hover`, async () => {
            await ctx.page.evaluate((state: string, reason: string) => {
              (window as TestWindow).__reasonDelivery = { state, reason };
            }, state, reason);
            await ctx.page.textContains(`${selector} .msg__delivery-reason`, reason);
            await ctx.page.visible(`${selector} .msg__delivery-reason`);
            const result = await ctx.page.evaluate((selector: string) => {
              const item = document.querySelector(selector)!;
              const body = item.querySelector(".msg__body")!;
              const reason = item.querySelector(".msg__delivery-reason")!;
              return {
                title: item.querySelector(".msg__state")?.getAttribute("title"),
                children: reason.children.length,
                after: Boolean(body.compareDocumentPosition(reason) & Node.DOCUMENT_POSITION_FOLLOWING),
                hidden: reason.closest('[hidden], [aria-hidden="true"]') !== null,
                fits: reason.getBoundingClientRect().right <= item.getBoundingClientRect().right + 1,
              };
            }, selector);
            ctx.expect(result.title === reason, "the badge keeps its reason tooltip");
            ctx.expect(result.children === 0 && result.after && !result.hidden, "reason is plain accessible text after the body");
            ctx.expect(result.fits, "reason wraps within the message at desktop and phone widths");
          });
        }
        await ctx.step("a subsequent delivered receipt removes the failure reason", async () => {
          await ctx.page.evaluate(() => { (window as TestWindow).__reasonDelivery = { state: "delivered" }; });
          await ctx.page.textContains(`${selector} .msg__state`, "delivered");
          ctx.expect(await ctx.page.evaluate((selector: string) => !document.querySelector(`${selector} .msg__delivery-reason`), selector), "stale failure reason was removed");
        });
      } finally {
        await page.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
        await ctx.page.evaluate(() => {
          const view = window as TestWindow;
          if (view.__reasonOriginal) view.call = view.__reasonOriginal;
          delete view.__reasonOriginal;
          delete view.__reasonDelivery;
        });
      }
    },

    /** The tab opens with a session listed and its conversation selectable. */
    open: async (ctx) => {
      const name = ctx.uid("open");
      await ctx.step("start a stand-in session", () => ctx.bridge.addClaude(name, "qa-chat"));
      await ctx.step("open the conversation", () => openConversation(ctx, name));
      await ctx.step("thread header names the session", () => ctx.page.textContains("#thread-title", name));
    },

    /* REQ-019: a chat table fits its bubble: long cells wrap, the header stays on one line, a short first column stays narrow (no horizontal scroll at 1280 px). */
    "table.wide": async (ctx) => {
      const name = ctx.uid("tbl");
      const s = await ctx.step("a session", () => ctx.bridge.addClaude(name, ctx.uid("tbp")));
      const long = "a long cell that keeps going with words and a path/that/has/no/spaces/at/all/to/break/on";
      const table = [
        "| # | Issue | Owner | Next step | Blocker | Notes |",
        "|---|---|---|---|---|---|",
        `| 1 | ${long} | developer-1 | ${long} | none | ${long} |`,
        `| 12 | Board lanes | ui-ux-1 | ${long} | ${long} | short |`,
      ].join("\n");
      await ctx.step("the user posts a 6-column table", () =>
        ctx.pageOk({ method: "user_send", session_id: s.session_id, message: `Board update\n\n${table}`, team_report: false, client_id: crypto.randomUUID() }));
      // The width is set through CDP; the Arc driver has no such call.
      const page = ctx.page as any;
      if (typeof page.send !== "function") throw new Skip("sets the page width: run with QA_DRIVER=cdp");
      await page.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
      try {
        await ctx.step("open the conversation", () => openConversation(ctx, name));
        await ctx.page.visible("#thread .md__table td", 10_000);
        const fit = await ctx.page.evaluate(() => {
          const wrap = document.querySelector("#thread .md__table") as HTMLElement;
          const bubble = wrap.closest("li.msg") as HTMLElement;
          const heads = [...wrap.querySelectorAll("th")] as HTMLElement[];
          return {
            scroll: wrap.scrollWidth - wrap.clientWidth,
            inside: wrap.getBoundingClientRect().right <= bubble.getBoundingClientRect().right + 1,
            first: heads[0].getBoundingClientRect().width,
            headHeights: heads.map((h) => Math.round(h.getBoundingClientRect().height)),
            // The narrowest column that holds long cells.
            longMin: Math.min(...heads.filter((h) => !h.classList.contains("md__cell--short")).map((h) => h.getBoundingClientRect().width)),
            shortClass: heads[0].classList.contains("md__cell--short"),
            // A table that fits is no extra tab stop.
            tabStop: wrap.hasAttribute("tabindex") || wrap.hasAttribute("role"),
          };
        });
        ctx.expect(fit.scroll <= 1, `the table scrolls sideways by ${fit.scroll} px`);
        ctx.expect(fit.inside, "the table stays inside its bubble");
        ctx.expect(fit.shortClass && fit.first < 60, `the "#" column is ${fit.first} px wide`);
        ctx.expect(new Set(fit.headHeights).size === 1, `the header wraps: ${fit.headHeights.join(", ")}`);
        ctx.expect(fit.longMin >= 100, `a column with long cells is squeezed to ${fit.longMin} px`);
        ctx.expect(!fit.tabStop, "a table that fits adds no tab stop or landmark");
      } finally {
        // Back to the harness's own size (browser.ts).
        await page.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
      }
    },

    /** A direct message reaches the session and shows as delivered. */
    "dm.send": async (ctx) => {
      const name = ctx.uid("dm");
      const text = `hello ${ctx.uid("msg")}`;
      await ctx.step("start a stand-in session", () => ctx.bridge.addClaude(name, "qa-chat"));
      await ctx.step("open the conversation", () => openConversation(ctx, name));
      await ctx.step("send", () => send(ctx, text));
      await ctx.step("hint says delivered", () => ctx.page.textContains("#composer-hint", /Sent: (delivered|queued)/));
      await ctx.step("thread shows the message", () => ctx.page.textContains("#thread", text));
      await ctx.step("the session received it as the user's words", async () => {
        const got = await ctx.bridge.waitReceived(name, text);
        ctx.expect(got.message.includes("it is not an approval"), "message lacks the not-an-approval header");
      });
    },

    /* REQ-019: messages sent in quick succession, many within one second, read in the order they were sent. */
    "dm.order": async (ctx) => {
      const name = ctx.uid("ord");
      const tag = ctx.uid("o");
      const count = 25;
      await ctx.step("start a stand-in session", () => ctx.bridge.addClaude(name, "qa-chat"));
      await ctx.step("open the conversation", () => openConversation(ctx, name));
      await ctx.step(`send ${count} messages quickly`, async () => {
        for (let i = 1; i <= count; i++) {
          await send(ctx, `${tag} burst ${i}`);
          // The page clears the composer once the bridge accepted the send;
          // the thread itself shows it only on the page's next refresh.
          await ctx.page.waitFor(() => (document.getElementById("composer-text") as HTMLTextAreaElement).value === "", { message: `send ${i} accepted`, timeout: 15_000 });
        }
      });
      await ctx.step(`the bridge saved all ${count}`, () =>
        ctx.eventually(`${count} messages saved`, async () =>
          (await ctx.pageOk({ method: "messages" })).messages.filter((m: { message: string }) => m.message.includes(`${tag} burst `)).length === count, 30_000),
      );
      await ctx.step("opened again, the thread shows them in send order, also after the next refresh", async () => {
        await openConversation(ctx, name);
        const shown = () => ctx.page.evaluate((t: string) =>
          [...document.querySelectorAll("#thread .msg__body")].map((b) => b.textContent ?? "").filter((s) => s.startsWith(t)).map((s) => Number(s.split(" ").pop())), `${tag} burst`);
        await ctx.page.waitFor((t: string, n: number) =>
          [...document.querySelectorAll("#thread .msg__body")].filter((b) => (b.textContent ?? "").startsWith(t)).length === n, { args: [`${tag} burst`, count], message: `all ${count} shown`, timeout: 15_000 });
        const want = JSON.stringify(Array.from({ length: count }, (_, i) => i + 1));
        ctx.expect(JSON.stringify(await shown()) === want, `order ${JSON.stringify(await shown())}`);
        await Bun.sleep(3000);
        ctx.expect(JSON.stringify(await shown()) === want, `order after refresh ${JSON.stringify(await shown())}`);
      });
    },

    /* REQ-019: within one second the thread follows the bridge's first-seen order (seq), whatever order the reply lists them in. */
    "order.ties": async (ctx) => {
      await ctx.step("open the page", () => ctx.open("chats"));
      const order = (reply: object[]) => ctx.page.evaluate((r: any[]) => {
        const page = window as any; // admin.js is a classic script: its functions are globals
        return page.groupPosts(r.slice().sort(page.chronological)).map((m: any) => m.message);
      }, reply);
      const id = (provider: string, name: string) => ({ provider, id: name });
      const msg = (seq: number | undefined, from: string, text: string, extra: object = {}) => ({
        message_id: `m${seq}-${text}`, sender: from === "you" ? id("user", "u1") : id("claude", from), sender_label: from,
        recipient: id("claude", "s1"), recipient_label: "s1", message: text, delivery: { state: "delivered" }, created_at: 100, seq, ...extra,
      });
      const shuffle = <T>(xs: T[]) => xs.map((x) => [Math.random(), x] as const).sort((a, b) => a[0] - b[0]).map(([, x]) => x);
      const same = async (what: string, reply: object[], want: string[]) => {
        for (const listed of [reply, reply.slice().reverse(), shuffle(reply)]) {
          const got = await order(listed);
          ctx.expect(JSON.stringify(got) === JSON.stringify(want), `${what}: ${JSON.stringify(got)}`);
        }
      };
      await ctx.step("a question and its answer in one second, in both reply orders", () =>
        same("question/answer", [msg(1, "you", "question"), msg(2, "s1", "answer")], ["question", "answer"]));
      await ctx.step("two agents in one second", () =>
        same("two agents", [msg(3, "a1", "first"), msg(4, "a2", "second")], ["first", "second"]));
      await ctx.step("a channel post's copies, shuffled, then an answer: one post, then the answer", () =>
        same("channel", [
          ...["s1", "s2", "s3"].map((to, i) => msg(5 + i, "you", "post", { channel: "p", recipient: id("claude", to), recipient_label: to })),
          msg(8, "s2", "reply", { channel: "p" }),
        ], ["post", "reply"]));
      await ctx.step("the user's message comes first in its second, even if an answer was seen before it", () =>
        same("user first", [msg(9, "s1", "earlier answer"), msg(10, "you", "later question")], ["later question", "earlier answer"]));
      await ctx.step("the user's own messages in one second keep their first-seen order", () =>
        same("user burst", [msg(11, "you", "one"), msg(12, "you", "two"), msg(13, "s1", "answer")], ["one", "two", "answer"]));
      await ctx.step("from a bridge without seq the user's message comes first", () =>
        same("no seq", [msg(undefined, "s1", "answer"), msg(undefined, "you", "question")], ["question", "answer"]));
    },

    /** REQ-038: a session that ends leaves the sidebar, and so does its project's channel once no session is live. */
    "ended.leaves": async (ctx) => {
      const project = ctx.uid("endp");
      const name = ctx.uid("end");
      const text = `before the end ${ctx.uid("msg")}`;
      const id = await ctx.step("a session with a conversation", async () => {
        const s = await ctx.bridge.addClaude(name, project);
        await openConversation(ctx, name);
        await send(ctx, text);
        await ctx.bridge.waitReceived(name, text);
        await openConversation(ctx, `#${project}`);
        await send(ctx, `@channel posted ${ctx.uid("p")}`);
        await ctx.bridge.waitReceived(name, "posted");
        await ctx.page.click(`[data-qa="chat:${s.session_id}"]`);
        await ctx.page.textContains("#thread-title", name);
        return s.session_id as string;
      });
      await ctx.step("the session ends", async () => {
        ctx.bridge.endSession(name);
        await ctx.bridge.waitGone(name);
      });
      await ctx.step("its chat leaves the sidebar and the thread closes", async () => {
        await ctx.page.waitFor((hook: string) => !document.querySelector(hook), { args: [`[data-qa="chat:${id}"]`], timeout: 15_000, message: "chat removed" });
        await ctx.page.waitFor((t: string) => !document.getElementById("thread-title")?.textContent?.includes(t), { args: [name], timeout: 5_000, message: "thread closed" });
      });
      await ctx.step("the project's channel leaves too: no session is live there", () =>
        ctx.page.waitFor((hook: string) => !document.querySelector(hook), { args: [`[data-qa="channel:${project}"]`], timeout: 10_000, message: "channel removed" }),
      );
    },

    /** A channel post with @channel reaches every session of the project. */
    "channel.post": async (ctx) => {
      const project = ctx.uid("chan");
      const [a, b] = [ctx.uid("ca"), ctx.uid("cb")];
      await ctx.step("start two sessions in one project", async () => {
        await ctx.bridge.addClaude(a, project);
        await ctx.bridge.addClaude(b, project);
      });
      const text = `@channel standup ${ctx.uid("p")}`;
      await ctx.step("open the channel", () => openConversation(ctx, `#${project}`));
      await ctx.step("post", () => send(ctx, text));
      await ctx.step("hint counts two sessions", () => ctx.page.textContains("#composer-hint", "Posted to 2 sessions"));
      await ctx.step("both received it", async () => {
        await ctx.bridge.waitReceived(a, "standup");
        await ctx.bridge.waitReceived(b, "standup");
      });
    },

    /** An @name mention reaches only that session; the mention list offers it. */
    mention: async (ctx) => {
      const project = ctx.uid("men");
      const [a, b] = [ctx.uid("ma"), ctx.uid("mb")];
      await ctx.step("start two sessions", async () => {
        await ctx.bridge.addClaude(a, project);
        await ctx.bridge.addClaude(b, project);
      });
      await ctx.step("open the channel", () => openConversation(ctx, `#${project}`));
      await ctx.step("typing @ offers the sessions", async () => {
        await ctx.page.type("#composer-text", "@");
        await ctx.page.textContains("#composer-mentions", a);
      });
      const text = `@${a} only you ${ctx.uid("m")}`;
      await ctx.step("post the mention", () => send(ctx, text));
      await ctx.step("only the mentioned session got it", async () => {
        await ctx.bridge.waitReceived(a, "only you");
        await Bun.sleep(1500);
        ctx.expect(!ctx.bridge.received(b).some((r) => (r.message ?? "").includes("only you")), `${b} received a post not meant for it`);
      });
    },

    /* REQ-020, REQ-026: Issue #81 routes mixed-case Unicode names and roles through the real channel API. */
    "mention.unicode": async (ctx) => {
      const project = ctx.uid("unicode");
      const name = "\u00dcber Team";
      const holder = ctx.uid("unicode-holder");
      const role = `\u00c9quipe-QA-${ctx.uid("role")}`;
      await ctx.bridge.addClaude(name, project);
      const target = await ctx.bridge.addClaude(holder, project);
      await ctx.pageOk({ method: "save_role", name: role, prompt: "Review this isolated test project.", previous: null, version: null });
      await ctx.pageOk({ method: "assign_role", session_id: target.session_id, role });
      await openConversation(ctx, `#${project}`);
      for (const [mention, recipient, excluded] of [["\u00fcBER tEAM", name, holder], [role.toLowerCase(), holder, name]]) {
        const marker = ctx.uid("unicode-delivery");
        await ctx.step(`Unicode mention reaches ${recipient} only`, async () => {
          await send(ctx, `@${mention} ${marker}`);
          await ctx.page.textContains("#composer-hint", "Posted to 1 session");
          await ctx.bridge.waitReceived(recipient, marker);
          ctx.expect(!ctx.bridge.received(excluded).some((receipt) => (receipt.message ?? "").includes(marker)), "message reached an unmentioned session");
        });
      }
      for (const [spelling, recipient] of [["\u00fcber team", name], [role.toLowerCase(), holder]]) {
        const marker = ctx.uid("unicode-default");
        await ctx.step(`Unicode default recipient resolves to ${recipient}`, async () => {
          await ctx.pageOk({ method: "channel_default", project, name: spelling });
          await send(ctx, marker);
          await ctx.page.textContains("#composer-hint", "Posted to 1 session");
          await ctx.bridge.waitReceived(recipient, marker);
        });
      }
    },

    /* REQ-026: the channel composer offers roles apart from sessions, only roles a live session holds, and @role reaches every holder. */
    "mention.role": async (ctx) => {
      const project = ctx.uid("mrole");
      const [holder, plain, ended] = [ctx.uid("rh"), ctx.uid("rp"), ctx.uid("re")];
      const [role, goneRole] = [ctx.uid("arch"), ctx.uid("gone")];
      await ctx.step("a role holder, a plain session, and a holder that ended", async () => {
        const h = await ctx.bridge.addClaude(holder, project);
        await ctx.bridge.addClaude(plain, project);
        const e = await ctx.bridge.addClaude(ended, project);
        for (const name of [role, goneRole]) await ctx.pageOk({ method: "save_role", name, prompt: `You are ${name}.`, previous: null, version: null });
        await ctx.pageOk({ method: "assign_role", session_id: h.session_id, role });
        await ctx.pageOk({ method: "assign_role", session_id: e.session_id, role: goneRole });
        ctx.bridge.endSession(ended);
        await ctx.bridge.waitGone(ended);
      });
      await ctx.step("open the channel", () => openConversation(ctx, `#${project}`));
      await ctx.step("roles and sessions are separate groups; a role without a live holder is not offered", async () => {
        await ctx.page.visible(`[data-qa="mention:role:${role}"]`);
        const chips = await ctx.page.evaluate(() => Object.fromEntries(
          [...document.querySelectorAll("#composer-mentions [role=group]")].map((g) => [document.getElementById(g.getAttribute("aria-labelledby") ?? "")?.textContent, [...g.querySelectorAll(".chip")].map((c) => c.textContent)]),
        ));
        ctx.expect(JSON.stringify(chips.Roles) === JSON.stringify([`@${role}`]), `role chips ${JSON.stringify(chips)}`);
        ctx.expect(chips.Sessions?.includes(`@${holder}`) && chips.Sessions?.includes(`@${plain}`) && !chips.Sessions?.includes(`@${role}`), `session chips ${JSON.stringify(chips)}`);
        ctx.expect(!JSON.stringify(chips).includes(goneRole) && !JSON.stringify(chips).includes(ended), `offered an ended holder or its role: ${JSON.stringify(chips)}`);
        const title = await ctx.page.evaluate((sel: string) => document.querySelector(sel)?.getAttribute("title") ?? "", `[data-qa="mention:role:${role}"]`);
        ctx.expect(title.includes(`every session with the role ${role}`) && title.includes(holder), `role chip title: ${title}`);
      });
      await ctx.step("the role chip posts to its holder only", async () => {
        await ctx.page.click(`[data-qa="mention:role:${role}"]`);
        const inserted = await ctx.page.value("#composer-text");
        ctx.expect(inserted === `@${role} `, `the chip inserted "${inserted}"`);
        await send(ctx, `${inserted}review the plan ${ctx.uid("m")}`);
        await ctx.page.textContains("#composer-hint", "Posted to 1 session");
        await ctx.bridge.waitReceived(holder, "review the plan");
        await Bun.sleep(1500);
        ctx.expect(!ctx.bridge.received(plain).some((r) => (r.message ?? "").includes("review the plan")), `${plain} received a post for @${role}`);
      });
    },

    /* REQ-020: a mention chip completes a mention typed before the caret ("@", "@le"); otherwise it adds the mention after the text. */
    "mention.partial": async (ctx) => {
      const project = ctx.uid("mpart");
      const name = ctx.uid("mp");
      await ctx.step("a session", () => ctx.bridge.addClaude(name, project));
      await ctx.step("open the channel", () => openConversation(ctx, `#${project}`));
      const start = name.slice(0, 3);
      const cases: [string, string][] = [
        ["@", `@${name} `],
        [`@${start}`, `@${name} `],
        [`hi @${start}`, `hi @${name} `],
        ["hello", `hello @${name} `],
        ["hello ", `hello @${name} `],
        ["mail me@ex", `mail me@ex @${name} `], // an address, not a mention
        [`hi @${start}|${name.slice(3)} there`, `hi @${name} there`], // "|": the caret, inside the mention
      ];
      for (const [typed, want] of cases) {
        await ctx.step(`"${typed}" then the chip gives "${want}"`, async () => {
          await ctx.page.type("#composer-text", typed.replace("|", ""));
          const caret = typed.indexOf("|");
          if (caret >= 0) await ctx.page.evaluate((at: number) => { (document.getElementById("composer-text") as HTMLTextAreaElement).setSelectionRange(at, at); return true; }, caret);
          await ctx.page.click(`[data-qa="mention:session:${name}"]`);
          const got = await ctx.page.value("#composer-text");
          ctx.expect(got === want, `"${typed}" gave "${got}"`);
        });
      }
    },

    /* REQ-020 (#75): a session whose name has spaces: its chip completes "@My Se" to the whole name, and the post reaches that session only. */
    "mention.spaces": async (ctx) => {
      const project = ctx.uid("mspace");
      const first = ctx.uid("ms");
      const [spaced, plain] = [`${first} Session`, ctx.uid("mo")];
      await ctx.step("a session named with a space and another", async () => {
        await ctx.bridge.addClaude(spaced, project);
        await ctx.bridge.addClaude(plain, project);
      });
      await ctx.step("open the channel", () => openConversation(ctx, `#${project}`));
      let inserted = "";
      await ctx.step(`"@${first} Se" then the chip gives the whole name`, async () => {
        await ctx.page.type("#composer-text", `hi @${first} Se`);
        await ctx.page.click(`[data-qa="mention:session:${spaced}"]`);
        inserted = await ctx.page.value("#composer-text");
        ctx.expect(inserted === `hi @${spaced} `, `the chip gave "${inserted}"`);
      });
      const word = ctx.uid("sp");
      await ctx.step("post the mention", async () => {
        await send(ctx, `${inserted}please look ${word}`);
        await ctx.page.textContains("#composer-hint", "Posted to 1 session");
      });
      await ctx.step("only the spaced session got it", async () => {
        await ctx.bridge.waitReceived(spaced, word);
        await Bun.sleep(1500);
        ctx.expect(!ctx.bridge.received(plain).some((r) => (r.message ?? "").includes(word)), `${plain} received a post for @${spaced}`);
      });
    },

    /** Kickoff fills the composer and the post carries the team table. */
    kickoff: async (ctx) => {
      const project = ctx.uid("kick");
      const a = ctx.uid("ka");
      await ctx.step("start a session", () => ctx.bridge.addClaude(a, project));
      await ctx.step("open the channel", () => openConversation(ctx, `#${project}`));
      await ctx.step("Kickoff fills the composer", async () => {
        await ctx.page.click("#composer-kickoff");
        await ctx.page.waitFor(() => (document.getElementById("composer-text") as HTMLTextAreaElement).value.startsWith("Kick off"), { message: "kickoff text" });
      });
      await ctx.step("post @channel with the table", async () => {
        const value = await ctx.page.value("#composer-text");
        await ctx.page.type("#composer-text", `@channel ${value}`);
        await ctx.page.click('[data-qa="composer-send"]');
        await ctx.page.textContains("#composer-hint", "with the team table");
      });
      await ctx.step("the session got the team snapshot", async () => {
        const got = await ctx.bridge.waitReceived(a, "Kick off");
        ctx.expect(got.message.includes("Bridge-generated team snapshot"), "no team snapshot in the kickoff");
      });
    },

    /** Rebalance fills the composer with its instructions and sends with the table. */
    rebalance: async (ctx) => {
      const name = ctx.uid("reb");
      await ctx.step("start a session", () => ctx.bridge.addClaude(name, ctx.uid("rebp")));
      await ctx.step("open the conversation", () => openConversation(ctx, name));
      await ctx.step("Rebalance fills the composer", async () => {
        await ctx.page.click("#composer-rebalance");
        await ctx.page.waitFor(() => (document.getElementById("composer-text") as HTMLTextAreaElement).value.startsWith("Rebalance"), { message: "rebalance text" });
      });
      await ctx.step("send", () => ctx.page.click('[data-qa="composer-send"]'));
      await ctx.step("the session got it with the table", async () => {
        const got = await ctx.bridge.waitReceived(name, "Rebalance");
        ctx.expect(got.message.includes("Bridge-generated team snapshot"), "no team snapshot in the rebalance");
      });
    },

    /** Send role re-sends the session's role instructions. */
    sendRole: async (ctx) => {
      const name = ctx.uid("sr");
      const role = ctx.uid("role");
      await ctx.step("a session with a role", async () => {
        const s = await ctx.bridge.addClaude(name, ctx.uid("srp"));
        await ctx.pageOk({ method: "save_role", name: role, prompt: `You are ${role}.`, previous: null });
        await ctx.pageOk({ method: "assign_role", session_id: s.session_id, role });
        await ctx.bridge.waitReceived(name, `You are ${role}.`);
      });
      await ctx.step("open the conversation", () => openConversation(ctx, name));
      const before = ctx.bridge.received(name).length;
      await ctx.step("Send role", async () => {
        await ctx.page.click("#send-role");
        await ctx.page.textContains("#composer-hint", `Sent the ${role} instructions`);
      });
      await ctx.step("the session got the instructions again", () =>
        ctx.eventually("second role message", async () => ctx.bridge.received(name).length > before),
      );
    },

    /** REQ-046 AC-15: a waiting message offers Edit; editing pauses it,
     * saving changes its text and marks it edited; a delivered message says
     * why it cannot change instead. */
    "edit.message": async (ctx) => {
      const waiting = ctx.uid("held");
      const live = ctx.uid("live");
      const project = ctx.uid("edp");
      const { pending, delivered } = await ctx.step("a waiting and a delivered message", async () => {
        const w = await ctx.bridge.addClaude(waiting, project, { mute: true });
        const l = await ctx.bridge.addClaude(live, project);
        const pending = await sendAsUser(ctx, w.session_id, "Please review the cart");
        const sent = await sendAsUser(ctx, l.session_id, "Hello there");
        // Its reason as delivered (it was "in Claude's inbox" while queued).
        const delivered = await ctx.eventually("delivered", async () => {
          const m = await stored(ctx, sent.message_id);
          return m?.delivery.state === "delivered" ? m : null;
        });
        return { pending, delivered };
      });
      await ctx.step("Edit pauses it", async () => {
        await openConversation(ctx, waiting);
        const msg = await myMessage(ctx, "Please review the cart");
        await ctx.page.click(`${msg} [data-qa="msg-edit"]`);
        await ctx.page.visible('[data-qa="msg-editor"]');
        await ctx.page.textContains("#thread", "paused while you edit");
        await ctx.eventually("paused", async () => (await stored(ctx, pending.message_id))?.delivery.state === "paused");
      });
      await ctx.step("Save: new text, edited, waiting again", async () => {
        await ctx.page.evaluate(() => {
          const area = document.querySelector('[data-qa="msg-edit-text"]') as HTMLTextAreaElement;
          area.value = "Please review the cart and the checkout";
          area.dispatchEvent(new Event("input", { bubbles: true }));
        });
        await ctx.page.click('[data-qa="msg-edit-save"]');
        await ctx.page.hidden('[data-qa="msg-editor"]');
        const msg = await myMessage(ctx, "and the checkout");
        await ctx.page.textContains(`${msg} .msg__head`, "edited");
        const m = await stored(ctx, pending.message_id);
        ctx.expect(m.message === "Please review the cart and the checkout" && m.edited && m.delivery.state === "pending", JSON.stringify({ state: m.delivery.state, edited: m.edited }));
      });
      await ctx.step("a delivered message says why instead of Edit", async () => {
        await openConversation(ctx, live);
        const msg = await myMessage(ctx, "Hello there");
        await ctx.page.textContains(`${msg} [data-qa="msg-why"]`, delivered.change.reason ?? "delivered");
        ctx.expect(!(await ctx.page.isVisible(`${msg} [data-qa="msg-edit"]`)), "a delivered message offers Edit");
      });
    },

    /** REQ-046 AC-15, AC-16: Delete asks on the page (no browser dialog);
     * the message shows "removed by you" and is never delivered. */
    "edit.delete": async (ctx) => {
      const name = ctx.uid("held");
      const m = await ctx.step("a waiting message", async () => {
        const s = await ctx.bridge.addClaude(name, ctx.uid("dlp"), { mute: true });
        return sendAsUser(ctx, s.session_id, "Drop this one");
      });
      await ctx.step("Delete asks on the page", async () => {
        await openConversation(ctx, name);
        const msg = await myMessage(ctx, "Drop this one");
        await ctx.page.click(`${msg} [data-qa="msg-delete"]`);
        await ctx.page.visible('[data-qa="msg-delete-confirm"]');
        ctx.expect((await ctx.page.dialogs()).length === 0, "a browser dialog opened");
      });
      await ctx.step("confirmed: removed by you, refused at the bridge", async () => {
        await ctx.page.click('[data-qa="msg-delete-confirm"]');
        await ctx.page.textContains("#thread", "removed by you");
        const now = await stored(ctx, m.message_id);
        ctx.expect(now.delivery.state === "refused", JSON.stringify(now.delivery));
      });
    },
  },
};

