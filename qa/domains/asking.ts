// Sessions waiting for their user in their own terminal (REQ-042): the
// stand-in's session record says status "waiting" with a waitingFor label.
// The page marks the session and says where to answer; it never answers.
import type { Ctx, Domain } from "../framework/context";
import { openConversation } from "./chats";

/** A live stand-in in a new project, waiting for its user with `label`. */
async function waitingSession(ctx: Ctx, label: string, project = ctx.uid("askp")) {
  const name = ctx.uid("asks");
  const s = await ctx.bridge.addClaude(name, project);
  ctx.bridge.setWaitingFor(name, label);
  await ctx.eventually("the bridge lists the label", async () => (await ctx.bridge.waitSession(name)).waiting_for === label);
  return { name, id: s.session_id as string, project };
}

export const asking: Domain = {
  name: "asking",
  actions: {
    /** A DM: header badge, terminal hint and sidebar mark; all gone once answered. */
    dm: async (ctx) => {
      /* REQ-042: the admin page marks a waiting session and tells the user to answer in its terminal */
      const s = await ctx.step("a session waiting for input", () => waitingSession(ctx, "input needed"));
      await ctx.step("open its conversation", () => openConversation(ctx, s.name));
      await ctx.step("the header says what it waits for", () =>
        ctx.page.textContains('#thread-badges [data-qa="asking"]', "Waiting for your answer: input needed"));
      await ctx.step("the live region names the label and says to answer in the terminal", async () => {
        await ctx.page.textContains("#thread-asking", `${s.name} is waiting for your answer: input needed`);
        await ctx.page.textContains("#thread-asking", "own terminal");
        const role = await ctx.page.evaluate(() => document.getElementById("thread-asking")?.getAttribute("role"));
        ctx.expect(role === "status", `#thread-asking role is ${role}`);
      });
      await ctx.step("the sidebar marks it", () =>
        ctx.page.textContains(`[data-qa="chat:${s.id}"] [data-qa="asking"]`, "Needs you: input needed"));
      await ctx.step("the page offers no answer", async () => {
        const buttons = await ctx.page.evaluate(() => document.querySelectorAll("#thread-asking button, #thread-badges button").length);
        ctx.expect(buttons === 0, `${buttons} buttons next to the waiting mark`);
      });
      await ctx.step("answered in the terminal: the marks go", async () => {
        ctx.bridge.setWaitingFor(s.name, null);
        await ctx.page.hidden('#thread-badges [data-qa="asking"]', 15_000);
        await ctx.eventually("the live region empties", async () => (await ctx.page.text("#thread-asking")).trim() === "");
        await ctx.page.hidden(`[data-qa="chat:${s.id}"] [data-qa="asking"]`);
      });
    },

    /** A channel: one mark per waiting member, none for the others. */
    channel: async (ctx) => {
      const project = ctx.uid("askc");
      const other = ctx.uid("calm");
      await ctx.step("a member that does not wait", () => ctx.bridge.addClaude(other, project));
      const s = await ctx.step("a member waiting for approval", () => waitingSession(ctx, "approval", project));
      await ctx.step("open the channel", () => openConversation(ctx, `#${project}`));
      await ctx.step("the waiting member is marked", () =>
        ctx.page.textContains(`#thread-asking [data-qa="asking:${s.name}"]`, `${s.name} is waiting for your answer: approval`));
      await ctx.step("the other member is not", () => ctx.page.hidden(`#thread-asking [data-qa="asking:${other}"]`));
      await ctx.step("the page says to answer in each terminal", () =>
        ctx.page.textContains("#thread-asking", "Answer each in its own terminal"));
      await ctx.step("answered: the channel says nothing about waiting", async () => {
        ctx.bridge.setWaitingFor(s.name, null);
        await ctx.eventually("the live region empties", async () => (await ctx.page.text("#thread-asking")).trim() === "");
      });
      await ctx.step("a channel where no one waits says nothing either", async () => {
        const quiet = ctx.uid("quiet");
        await ctx.bridge.addClaude(ctx.uid("calm"), quiet);
        await openConversation(ctx, `#${quiet}`);
        await Bun.sleep(1000);
        const text = (await ctx.page.text("#thread-asking")).trim();
        ctx.expect(text === "", `#thread-asking says "${text}"`);
      });
    },

    /** The Projects tab marks the waiting session in its project's table. */
    projects: async (ctx) => {
      const s = await ctx.step("a session waiting on a dialog", () => waitingSession(ctx, "dialog open"));
      await ctx.step("open Projects", () => ctx.open("projects"));
      await ctx.step("its row carries the mark", () =>
        ctx.page.textContains(`[data-qa="project-session:${s.id}"] [data-qa="asking"]`, "Needs you: dialog open", 15_000));
    },

    /** Peers, This bridge: the waiting session's row in the sessions table carries the mark. */
    peers: async (ctx) => {
      const s = await ctx.step("a session waiting for approval", () => waitingSession(ctx, "approval"));
      await ctx.step("open Peers, This bridge", async () => {
        await ctx.open("peers");
        await ctx.nav("peers", "self");
      });
      await ctx.step("its row carries the mark", () =>
        ctx.page.textContains(`[data-qa="usage-session:${s.id}"] [data-qa="asking"]`, "Needs you: approval", 15_000));
    },

    /** The label is text, never markup. */
    text: async (ctx) => {
      const label = '<img src=x onerror="window.__asked=1">';
      const s = await ctx.step("a session whose label looks like markup", () => waitingSession(ctx, label));
      await ctx.step("open its conversation", () => openConversation(ctx, s.name));
      await ctx.step("the label shows as typed and builds no element", async () => {
        await ctx.page.textContains('#thread-badges [data-qa="asking"]', label);
        const built = await ctx.page.evaluate(() => document.querySelectorAll('[data-qa="asking"] img').length + ((window as any).__asked ? 1 : 0));
        ctx.expect(built === 0, "the label was rendered as markup");
      });
    },
  },
};
