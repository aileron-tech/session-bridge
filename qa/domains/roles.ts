// Roles tab: role texts, assignment (sent to the session as the user's
// message), and deletion (REQ-026, REQ-028: root stays built in).
import type { Ctx, Domain } from "../framework/context";
import { openConversation } from "./chats";

async function createRole(ctx: Ctx, name: string, prompt: string) {
  await ctx.open("roles");
  await ctx.nav("roles", "new");
  await ctx.page.type("#role-name", name);
  await ctx.page.type("#role-prompt", prompt);
  await ctx.page.click("#role-save");
  await ctx.nav("roles", "all");
  await ctx.page.textContains("#roles-body", name);
}

const roleButton = (name: string, action: "edit" | "delete") => `tr[data-qa="role:${name}"] [data-qa="role-${action}"]`;

async function roleOf(ctx: Ctx, name: string) {
  return (await ctx.pageOk({ method: "roles" })).roles.find((r: any) => r.name === name);
}

export const roles: Domain = {
  name: "roles",
  actions: {
    /** A new role is listed (before root) with its text. */
    create: async (ctx) => {
      const name = ctx.uid("tester");
      await ctx.step("add the role", () => createRole(ctx, name, `You test ${name}.`));
      await ctx.step("the bridge has it, root stays last", async () => {
        const book = await ctx.pageOk({ method: "roles" });
        const names = book.roles.map((r: any) => r.name);
        ctx.expect(names.includes(name), "role not saved");
        ctx.expect(names[names.length - 1] === "root", `root is not last: ${names}`);
      });
    },

    /** Editing from the sidebar changes the text. */
    edit: async (ctx) => {
      const name = ctx.uid("editor");
      await ctx.step("a role", () => createRole(ctx, name, "First text."));
      await ctx.step("open it from the sidebar and change the text", async () => {
        await ctx.nav("roles", `role:${name}`);
        await ctx.page.visible("#role-form");
        await ctx.page.type("#role-prompt", "Second text.");
        await ctx.page.click("#role-save");
      });
      await ctx.step("saved", () => ctx.eventually("new text", async () => (await roleOf(ctx, name))?.prompt === "Second text."));
    },

    /** Edit in the table opens the role's form (the same as its sidebar item). */
    editFromTable: async (ctx) => {
      const name = ctx.uid("tbl");
      await ctx.step("a role", () => createRole(ctx, name, "Table text."));
      await ctx.step("Edit in its row shows the form", async () => {
        await ctx.page.click(roleButton(name, "edit"));
        await ctx.page.visible("#role-form", 5_000);
        ctx.expect((await ctx.page.value("#role-name")) === name, "the form is not filled with the role");
      });
    },

    /** Assigning sends the instructions to the session and shows the holder. */
    assign: async (ctx) => {
      const role = ctx.uid("rev");
      const session = ctx.uid("as");
      await ctx.step("a role and a live session", async () => {
        await ctx.bridge.addClaude(session, ctx.uid("asp"));
        await createRole(ctx, role, `You review as ${role}.`);
      });
      await ctx.step("Assign a role", async () => {
        await ctx.nav("roles", "assign");
        await ctx.page.select("#assign-session", session);
        await ctx.page.select("#assign-role", role);
        await ctx.page.click('[data-qa="assign-submit"]');
        await ctx.page.textContains("#roles-note", `Sent the ${role} instructions to ${session}`);
      });
      await ctx.step("the session got them; the table names the holder", async () => {
        await ctx.bridge.waitReceived(session, `You review as ${role}.`);
        await ctx.nav("roles", "all");
        await ctx.page.textContains("#roles-body", session);
      });
    },

    /** Delete asks and removes the role; root cannot be deleted. */
    delete: async (ctx) => {
      const name = ctx.uid("temp");
      await ctx.step("a role", () => createRole(ctx, name, "Short-lived."));
      await ctx.step("Delete, confirmed", async () => {
        await ctx.page.click(roleButton(name, "delete"));
        await ctx.dialog(`Delete the role ${name}?`);
        await ctx.eventually("deleted", async () => !(await roleOf(ctx, name)));
      });
      await ctx.step("root refuses deletion", async () => {
        await ctx.page.click(roleButton("root", "delete"));
        await ctx.page.textContains("#error", /built in/i);
        ctx.expect(await roleOf(ctx, "root"), "root was deleted");
      });
    },

    /** REQ-045 AC-1: a role's start defaults are saved apart from its
     * instructions, refused values are named, and they show again later. */
    defaults: async (ctx) => {
      const name = ctx.uid("dflt");
      await ctx.step("a role, opened for editing", async () => {
        await createRole(ctx, name, "Defaults text.");
        await ctx.nav("roles", `role:${name}`);
        await ctx.page.visible('[data-qa="role-defaults"]');
      });
      await ctx.step("each agent offers only its own efforts", async () => {
        const efforts = await ctx.page.evaluate(() => ({
          claude: [...(document.getElementById("role-defaults-claude-effort") as HTMLSelectElement).options].map((o) => o.value),
          codex: [...(document.getElementById("role-defaults-codex-effort") as HTMLSelectElement).options].map((o) => o.value),
        }));
        ctx.expect(efforts.claude.join() === ",low,medium,high,xhigh,max", `claude: ${efforts.claude}`);
        ctx.expect(efforts.codex.includes("persistent") && !efforts.claude.includes("ultra"), `codex: ${efforts.codex}`);
      });
      await ctx.step("a refused model is named, nothing saved", async () => {
        await ctx.pageOk({ method: "save_role_defaults", role: name, claude_model: "opus" });
        const refused = await ctx.bridge.page({ method: "save_role_defaults", role: name, claude_model: "-x" }).catch((e: Error) => ({ error: e.message }));
        ctx.expect(JSON.stringify(refused).includes("starting with a letter or digit"), `not refused: ${JSON.stringify(refused)}`);
        const kept = (await ctx.pageOk({ method: "roles" })).defaults?.[name];
        ctx.expect(kept?.claude?.model === "opus", `defaults changed: ${JSON.stringify(kept)}`);
      });
      await ctx.step("set agent, model and effort in the form and save", async () => {
        await ctx.nav("roles", "all");
        await ctx.nav("roles", `role:${name}`);
        await ctx.page.select("#role-defaults-agent", "claude");
        await ctx.page.type("#role-defaults-claude-model", "qa-model-1");
        await ctx.page.select("#role-defaults-claude-effort", "low");
        await ctx.page.click('[data-qa="role-defaults-save"]');
        await ctx.page.textContains("#role-defaults-status", "saved");
      });
      await ctx.step("the bridge keeps them; the form shows them again", async () => {
        const kept = (await ctx.pageOk({ method: "roles" })).defaults?.[name];
        ctx.expect(kept?.agent === "claude" && kept?.claude?.model === "qa-model-1" && kept?.claude?.effort === "low", JSON.stringify(kept));
        await ctx.nav("roles", "all");
        await ctx.nav("roles", `role:${name}`);
        ctx.expect((await ctx.page.value("#role-defaults-claude-model")) === "qa-model-1", "model not shown");
        ctx.expect((await ctx.page.value("#role-defaults-claude-effort")) === "low", "effort not shown");
      });
    },

    /** REQ-045 AC-14: the start form preselects the role's defaults, says
     * which are the role's, shows the command, and starts with them. */
    startWithDefaults: async (ctx) => {
      const project = ctx.uid("dfp");
      const role = ctx.uid("dfr");
      await ctx.step("a project with a live session, and a role with Claude defaults", async () => {
        await ctx.bridge.addClaude(ctx.uid("lead"), project);
        await ctx.pageOk({ method: "save_role", name: role, prompt: `You are the ${role}.`, previous: null });
        await ctx.pageOk({ method: "save_role_defaults", role, agent: "claude", claude_model: "qa-model-2", claude_effort: "high", codex_effort: "minimal" });
        await ctx.pageOk({ method: "roles" });
      });
      await ctx.step("open New session in the channel and pick the role", async () => {
        await openConversation(ctx, `#${project}`);
        await ctx.page.click("#spawn-open");
        await ctx.page.visible("#spawn-form");
        await ctx.page.select("#spawn-agent", "codex");
        await ctx.page.select("#spawn-role", role);
      });
      await ctx.step("the role's defaults are preselected and named", async () => {
        const form = await ctx.page.evaluate(() => {
          const agent = document.getElementById("spawn-agent") as HTMLSelectElement;
          const effort = document.getElementById("spawn-effort") as HTMLSelectElement;
          return {
            agent: agent.value,
            agentText: agent.selectedOptions[0].text,
            effortText: effort.selectedOptions[0].text,
            efforts: [...effort.options].map((o) => o.value),
            model: (document.getElementById("spawn-model") as HTMLInputElement).placeholder,
          };
        });
        ctx.expect(form.agent === "claude" && form.agentText === "Claude (role default)", JSON.stringify(form));
        ctx.expect(form.effortText === "high (role default)" && !form.efforts.includes("minimal"), JSON.stringify(form));
        ctx.expect(form.model === "qa-model-2 (role default)", JSON.stringify(form));
        await ctx.page.textContains("#spawn-command", "--model qa-model-2 --effort high");
      });
      await ctx.step("another agent: its own efforts and the agent default", async () => {
        await ctx.page.select("#spawn-agent", "codex");
        await ctx.page.textContains("#spawn-effort", "minimal (role default)");
        await ctx.page.select("#spawn-agent", "claude");
      });
      await ctx.step("a model chosen here wins; start", async () => {
        await ctx.page.type("#spawn-model", "qa-model-3");
        await ctx.page.textContains("#spawn-command", "--model qa-model-3 --effort high");
        await ctx.page.click("#spawn-start");
        await ctx.page.textContains("#composer-hint", "model qa-model-3, effort high (role default)");
      });
      await ctx.step("the session runs with them", async () => {
        const hint = await ctx.page.text("#composer-hint");
        const name = hint.match(/Starting (\S+)/)?.[1]!;
        await ctx.bridge.waitSession(name);
        const args = JSON.parse(await Bun.file(`${ctx.bridge.dir}/received/${name}.args`).text());
        const at = args.indexOf("--model");
        ctx.expect(at >= 0 && args[at + 1] === "qa-model-3" && args.includes("--effort") && args[args.indexOf("--effort") + 1] === "high", `args: ${args}`);
      });
    },
  },
};
