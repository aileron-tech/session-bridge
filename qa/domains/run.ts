// Run tab: how sessions the user starts run (REQ-034). Saved settings show
// as the previewed command; a flag that would cut the bridge is refused.
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Ctx, Domain } from "../framework/context";

async function openRun(ctx: Ctx, { imported = true } = {}) {
  // The tab imports the shell aliases once on its own; settle that first so it
  // does not overwrite the fields while the action fills them.
  if (imported) await ctx.pageOk({ method: "import_aliases" });
  await ctx.open("run");
  await ctx.nav("run", "all");
  await ctx.page.visible("#run-form");
  // The form fills once the settings arrive; typing earlier would stop that fill.
  await ctx.page.textContains("#run-claude-preview", "claude ");
}

export const run: Domain = {
  name: "run",
  actions: {
    /* REQ-028: The Run tab shows resource observation and saves thresholds. */
    headroom: async (ctx) => {
      await ctx.pageOk({ method: "import_aliases" });
      const previous = await ctx.pageOk({ method: "spawn_settings" });
      try {
        await ctx.step("save thresholds and observe a shortfall", async () => {
          await openRun(ctx, { imported: false });
          await ctx.page.visible("#run-headroom-current");
          await ctx.page.type("#run-headroom-load", "1.25");
          await ctx.page.type("#run-headroom-cpu", "80");
          await ctx.page.type("#run-headroom-memory", "3");
          await ctx.page.type("#run-headroom-disk", "1000000");
          await ctx.page.click("#run-save");
          await ctx.page.textContains("#run-note", "Saved.");
          await ctx.page.textContains("#run-headroom-current", "Observation only");
          const saved = await ctx.pageOk({ method: "spawn_settings" });
          ctx.expect(saved.headroom.load_percent === 125 && saved.headroom.cpu_percent === 80 && saved.headroom.memory_available === 3 * 1024 ** 3 && saved.headroom.disk_free === 1000000 * 1024 ** 3, "resource thresholds did not persist");
          ctx.expect(JSON.stringify(saved.claude) === JSON.stringify(previous.claude) && JSON.stringify(saved.codex) === JSON.stringify(previous.codex), "native Run settings changed");
        });
        const card = await ctx.step("preview the project observation", async () => {
          const project = ctx.uid("headroom");
          const session = await ctx.bridge.addClaude(ctx.uid("existing"), project);
          await ctx.open("projects");
          await ctx.nav("projects", `project:${project}`);
          const card = `article.project[data-project="${project}"]`;
          await ctx.page.visible(card);
          await ctx.page.select(`${card} [data-field="role"]`, "qa");
          await ctx.page.textContains(`${card} [data-qa="project-headroom"]`, "Observation only");
          await ctx.page.textContains(`${card} [data-qa="project-headroom"]`, session.cwd);
          return card;
        });
        await ctx.step("start despite the observed shortfall", async () => {
          await ctx.page.click(`${card} [data-qa="project-start"]`);
          await ctx.page.textContains("#projects-note", "Starting");
        });
      } finally {
        await ctx.pageOk({ method: "save_spawn_settings", headroom: previous.headroom });
      }
    },
    /* REQ-028: The Run form saves the agterm choice and keeps it after reload. */
    terminal: async (ctx) => {
      await ctx.pageOk({ method: "import_aliases" });
      const previous = await ctx.pageOk({ method: "spawn_settings" });
      try {
        await ctx.pageOk({ method: "save_spawn_settings", terminal: "iterm" });
        await ctx.step("open Run and choose agterm", async () => {
          await openRun(ctx, { imported: false });
          await ctx.page.waitFor(() => (document.getElementById("run-terminal") as HTMLSelectElement).value === "iterm", { message: "initial iterm choice" });
          await ctx.page.select("#run-terminal", "agterm");
          await ctx.page.click("#run-save");
          await ctx.page.textContains("#run-note", "Saved.");
          const saved = await ctx.pageOk({ method: "spawn_settings" });
          ctx.expect(saved.terminal === "agterm", `saved terminal: ${saved.terminal}`);
        });
        await ctx.step("reload and verify persisted option and navigation label", async () => {
          await openRun(ctx, { imported: false });
          await ctx.page.waitFor(() => (document.getElementById("run-terminal") as HTMLSelectElement).value === "agterm", { message: "persisted agterm choice" });
          await ctx.page.textContains('[data-qa="nav:run:terminal"]', "agterm");
        });
      } finally {
        await ctx.pageOk({ method: "save_spawn_settings", terminal: previous.terminal });
      }
    },

    /** Approvals for Claude are saved and appear in the preview. */
    setApprovals: async (ctx) => {
      await ctx.step("open the Run tab", () => openRun(ctx));
      await ctx.step("choose Accept edits and save", async () => {
        await ctx.page.select("#run-claude-approvals", "accept-edits");
        await ctx.page.click("#run-save");
        await ctx.page.textContains("#run-note", "Saved.");
      });
      await ctx.step("preview and bridge agree", async () => {
        await ctx.page.textContains("#run-claude-preview", "--permission-mode acceptEdits");
        const settings = await ctx.pageOk({ method: "spawn_settings" });
        ctx.expect(settings.claude.approvals === "accept-edits", `saved approvals: ${settings.claude.approvals}`);
      });
      await ctx.step("back to Ask", async () => {
        await ctx.page.select("#run-claude-approvals", "ask");
        await ctx.page.click("#run-save");
        await ctx.page.textContains("#run-note", "Saved.");
      });
    },

    /** Allowed flags are saved; a flag that would cut the bridge is refused and nothing changes. */
    setFlags: async (ctx) => {
      await ctx.step("open the Run tab", () => openRun(ctx));
      await ctx.step("an allowed flag is saved", async () => {
        await ctx.page.type("#run-codex-flags", "--model gpt-5");
        await ctx.page.click("#run-save");
        await ctx.page.textContains("#run-note", "Saved.");
        await ctx.page.textContains("#run-codex-preview", "--model gpt-5");
      });
      await ctx.step("a refused flag is not saved", async () => {
        await ctx.page.type("#run-codex-flags", "--config=mcp_servers.session-bridge.enabled=false");
        await ctx.page.click("#run-save");
        await ctx.page.textContains("#run-note", "Not saved");
        const settings = await ctx.pageOk({ method: "spawn_settings" });
        ctx.expect(settings.codex.flags === "--model gpt-5", `flags changed to ${settings.codex.flags}`);
      });
    },

    /** Import from my shell fills approvals and flags from the zsh aliases. */
    import: async (ctx) => {
      await ctx.step("open the Run tab", () => openRun(ctx, { imported: false }));
      await ctx.step("Import from my shell", async () => {
        await ctx.page.click("#run-import");
        await ctx.page.textContains("#run-note", /Imported from your shell aliases|Filled in from your shell aliases/);
      });
      await ctx.step("the test home's aliases are in the fields", async () => {
        await ctx.page.waitFor(() => (document.getElementById("run-claude-flags") as HTMLInputElement).value.includes("--model opus"), { message: "claude flags imported" });
        const settings = await ctx.pageOk({ method: "spawn_settings" });
        ctx.expect(settings.imported === true, "not marked imported");
      });
    },

    /* REQ-041: Codex runs on the user's app server (--remote) as the Run tab's checkbox says; without an app server the checkbox is kept as saved, disabled, with the reason. */
    codexRemote: async (ctx) => {
      // The bridge sees the app server by its control socket's path (codex_wake::control_socket).
      const socketDir = join(ctx.bridge.home, ".codex", "app-server-control");
      const socket = join(socketDir, "app-server-control.sock");
      const remoteBox = () => ctx.page.evaluate(() => {
        const box = document.getElementById("run-codex-remote") as HTMLInputElement;
        return { checked: box.checked, disabled: box.disabled };
      });
      try {
        rmSync(socket, { force: true });
        await ctx.step("no app server: the option is disabled with the reason", async () => {
          await ctx.pageOk({ method: "save_spawn_settings", codex: { approvals: "ask", flags: "", remote: true } });
          await openRun(ctx);
          await ctx.page.visible("#run-codex-remote-reason");
          const box = await remoteBox();
          const saved = await ctx.pageOk({ method: "spawn_settings" });
          ctx.expect(box.checked && box.disabled, `checkbox ${JSON.stringify(box)}, saved codex ${JSON.stringify(saved.codex)}`);
          ctx.expect(!(await ctx.page.text("#run-codex-preview")).includes("--remote"), "preview has --remote without an app server");
        });
        await ctx.step("a save without an app server keeps the choice", async () => {
          await ctx.page.click("#run-save");
          await ctx.page.textContains("#run-note", "Saved.");
          const settings = await ctx.pageOk({ method: "spawn_settings" });
          ctx.expect(settings.codex.remote === true && settings.app_server === false, `remote ${settings.codex.remote}, app_server ${settings.app_server}`);
        });
        await ctx.step("app server running: unchecked and saved, no --remote", async () => {
          mkdirSync(socketDir, { recursive: true });
          writeFileSync(socket, "");
          await openRun(ctx);
          await ctx.page.hidden("#run-codex-remote-reason");
          await ctx.page.click("#run-codex-remote");
          await ctx.page.click("#run-save");
          await ctx.page.textContains("#run-note", "Saved.");
          const settings = await ctx.pageOk({ method: "spawn_settings" });
          ctx.expect(settings.codex.remote === false && settings.app_server === true, `remote ${settings.codex.remote}, app_server ${settings.app_server}`);
          ctx.expect(!(await ctx.page.text("#run-codex-preview")).includes("--remote"), "preview kept --remote");
        });
        await ctx.step("checked again: the preview runs with --remote unix://", async () => {
          await ctx.page.click("#run-codex-remote");
          await ctx.page.click("#run-save");
          await ctx.page.textContains("#run-note", "Saved.");
          await ctx.page.textContains("#run-codex-preview", "--remote unix://");
        });
      } finally {
        rmSync(socket, { force: true });
      }
    },
  },
};
