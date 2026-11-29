// Images from the user on the admin page (REQ-051, AC-11, AC-13, R-2): attach
// by the picker and by paste, previews with Remove, the note, a send with
// images, thumbnails that open the full image, removed images, and Delete
// all on the Peers tab. Skipped while the bridge has no `attachment_begin`,
// unless QA_ATTACH_STUB=1, which answers the attachment calls in the page as
// architect-1's REQ-051 design (section 1) says, and forwards the rest.
import type { Ctx, Domain } from "../framework/context";
import { Skip } from "../framework/context";
import { openConversation, send } from "./chats";

type Json = Record<string, any>;

const stubbed = process.env.QA_ATTACH_STUB === "1";
const NOTE = "Agents read what an image shows as your words.";

async function probe(ctx: Ctx) {
  if (stubbed) return;
  const reply = await ctx.bridge.page({ method: "attachments_usage" }).catch((e: Error) => ({ result: "error", message: e.message }));
  if (reply.result !== "attachments_usage") throw new Skip(`the bridge has no attachments yet (QA_ATTACH_STUB=1 checks the page)`);
}

/** The page stand-in for the attachment calls (QA_ATTACH_STUB=1): uploads
 * are checked for size, digest and chunk count; a send with images is
 * forwarded without them and the message is given them back in the view. */
async function stub(ctx: Ctx) {
  if (!stubbed) return;
  await ctx.page.evaluate(() => {
    const W = window as any;
    W.__realCall ??= W.call;
    const real = W.__realCall;
    const CHUNK = 32768;
    const b64 = (bytes: Uint8Array) => { let t = ""; for (let i = 0; i < bytes.length; i += 0x8000) t += String.fromCharCode(...bytes.subarray(i, i + 0x8000)); return btoa(t); };
    const unb64 = (t: string) => Uint8Array.from(atob(t), (c) => c.charCodeAt(0));
    const hex = async (bytes: Uint8Array) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("");
    const fail = (text: string, status = 400) => Object.assign(new Error(text), { status });
    const state = (W.__attach = { uploads: new Map<string, Json>(), files: new Map<string, Json>(), byMessage: new Map<string, string[]>(), calls: [] as Json[], removed: null as null | string });
    const view = (a: Json) => ({ id: a.id, mime: a.mime, width: a.width, height: a.height, bytes: a.bytes, name: a.name, ...(state.removed ? { removed: state.removed } : {}) });
    W.call = async (body: Json) => {
      const m = body.method;
      if (m.startsWith("attachment")) state.calls.push(m === "attachment_chunk" ? { method: m, upload_id: body.upload_id, index: body.index, size: unb64(body.data).length } : body);
      if (m === "attachment_begin") {
        if (!["image/png", "image/jpeg", "image/gif", "image/webp"].includes(body.mime)) throw fail(`${body.mime} is not an image type the bridge takes`);
        const id = crypto.randomUUID();
        state.uploads.set(id, { ...body, parts: new Map<number, Uint8Array>(), total: Math.ceil(body.size / CHUNK) });
        return { result: "attachment_begin", upload_id: id, chunk_max: CHUNK, expires_in: 600 };
      }
      if (m === "attachment_cancel") {
        state.uploads.delete(body.upload_id);
        return { result: "attachment_cancel" };
      }
      if (m === "attachment_chunk") {
        // A chunk takes a moment, as over the network, so a Remove can come
        // while an image uploads.
        await new Promise((r) => setTimeout(r, 40));
        const u = state.uploads.get(body.upload_id);
        if (!u) throw fail("No such upload");
        const data = unb64(body.data);
        if (body.index < u.total - 1 && data.length !== CHUNK) throw fail(`chunk ${body.index} is ${data.length} bytes, not ${CHUNK}`);
        u.parts.set(body.index, data);
        return { result: "attachment_chunk", received: u.parts.size, total: u.total };
      }
      if (m === "attachment_finish") {
        const u = state.uploads.get(body.upload_id);
        if (!u) throw fail("No such upload");
        const missing = [...Array(u.total).keys()].filter((i) => !u.parts.has(i));
        if (missing.length) throw fail(`Chunks missing: ${missing.join(", ")}`);
        const bytes = new Uint8Array(u.size);
        for (const [i, part] of u.parts) bytes.set(part, i * CHUNK);
        if ((await hex(bytes)) !== u.sha256) throw fail("The image's SHA-256 does not match");
        const bitmap = await createImageBitmap(new Blob([bytes], { type: u.mime })).catch(() => { throw fail(`${u.name} does not decode as ${u.mime}`); });
        const id = crypto.randomUUID();
        const a = { id, mime: u.mime === "image/jpeg" ? "image/jpeg" : "image/png", width: bitmap.width, height: bitmap.height, bytes: u.size, name: String(u.name).replace(/[^A-Za-z0-9._-]/g, "_").slice(0, 80), data: bytes, sent: false };
        state.files.set(id, a);
        state.uploads.delete(body.upload_id);
        return { result: "attachment", attachment: view(a) };
      }
      if (m === "attachment_thumb" || m === "attachment_read") {
        const a = state.files.get(body.id);
        if (!a || state.removed) throw fail(state.removed === "deleted" ? "image removed" : "No such image", 404);
        if (m === "attachment_thumb") return { result: "attachment_thumb", mime: a.mime, data: b64(a.data), width: a.width, height: a.height };
        const total = Math.max(1, Math.ceil(a.data.length / CHUNK));
        return { result: "attachment_read", mime: a.mime, data: b64(a.data.subarray(body.index * CHUNK, (body.index + 1) * CHUNK)), index: body.index, total };
      }
      if (m === "attachments_usage") {
        const kept = state.removed ? [] : [...state.files.values()].filter((a) => a.sent);
        return { result: "attachments_usage", count: kept.length, bytes: kept.reduce((n, a) => n + a.bytes, 0) };
      }
      if (m === "attachments_delete_all") {
        state.calls.push(body);
        state.removed = "deleted";
        return { result: "attachments_usage", count: 0, bytes: 0 };
      }
      if ((m === "user_send" || m === "channel_send") && body.attachments) {
        state.calls.push(body);
        for (const id of body.attachments) {
          const a = state.files.get(id);
          if (!a || a.sent) throw fail(`Image ${id} is not a finished upload of yours, or was used`);
          a.sent = true;
        }
        const { attachments, ...rest } = body;
        // The real bridge here takes no empty message yet: a stand-in text.
        const reply = await real({ ...rest, message: rest.message || "(images)" });
        const ids = m === "user_send" ? [reply.receipt.message_id] : reply.receipts.map((r: Json) => r.message_id);
        for (const id of ids) state.byMessage.set(id, attachments);
        return reply;
      }
      if (m === "messages") {
        const reply = await real(body);
        for (const msg of reply.messages ?? []) {
          const ids = state.byMessage.get(msg.message_id);
          if (ids) msg.attachments = ids.map((id: string) => view(state.files.get(id)));
        }
        return reply;
      }
      return real(body);
    };
  });
}

/** Image files made in the page: a PNG of `w` x `h` and a text file. */
const makeFiles = (ctx: Ctx, specs: { name: string; type: string; w?: number; h?: number; fake?: boolean; noise?: boolean }[]) => ctx.page.evaluate(async (specs: Json[]) => {
  const W = window as any;
  W.__files = [];
  for (const s of specs) {
    if (s.type.startsWith("image/") && !s.fake) {
      const canvas = new OffscreenCanvas(s.w, s.h);
      const g = canvas.getContext("2d")!;
      g.fillStyle = "#3a7"; g.fillRect(0, 0, s.w, s.h);
      g.fillStyle = "#fff"; g.fillRect(s.w / 4, s.h / 4, s.w / 2, s.h / 2);
      if (s.noise) {
        // Noise does not compress: a file of many chunks.
        const data = g.createImageData(s.w, s.h);
        for (let i = 0; i < data.data.length; i++) data.data[i] = (i % 4 === 3) ? 255 : (Math.random() * 256) | 0;
        g.putImageData(data, 0, 0);
      }
      const blob = await canvas.convertToBlob({ type: s.type });
      W.__files.push(new File([blob], s.name, { type: s.type }));
    } else {
      // A text file, or one that claims an image type its bytes are not.
      W.__files.push(new File(["not an image"], s.name, { type: s.type.replace("fake/", "") }));
    }
  }
  return W.__files.length;
}, specs);

const pick = (ctx: Ctx, which: number[]) => ctx.page.evaluate((which: number[]) => {
  const W = window as any;
  const dt = new DataTransfer();
  for (const i of which) dt.items.add(W.__files[i]);
  const input = document.getElementById("attach-input") as HTMLInputElement;
  input.files = dt.files;
  input.dispatchEvent(new Event("change", { bubbles: true }));
}, which);

const paste = (ctx: Ctx, which: number) => ctx.page.evaluate((which: number) => {
  const W = window as any;
  const dt = new DataTransfer();
  dt.items.add(W.__files[which]);
  document.getElementById("composer-text")!.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
}, which);

const previews = (ctx: Ctx) => ctx.page.evaluate(() => [...document.querySelectorAll("#attach-list .attach-item")].map((li) => ({
  state: (li as HTMLElement).dataset.qa,
  src: li.querySelector("img")?.getAttribute("src") ?? "",
  text: li.textContent ?? "",
})));

/** AC-13: every image on the page is a blob it made; the policy allows no other. */
async function onlyBlobs(ctx: Ctx) {
  const found = await ctx.page.evaluate(async () => {
    const srcs = [...document.images].map((i) => i.getAttribute("src")).filter((s): s is string => !!s);
    const policy = (await fetch(location.pathname)).headers.get("content-security-policy") ?? "";
    return { srcs, policy };
  });
  ctx.expect(found.srcs.every((s) => s.startsWith("blob:") || s.startsWith("/")), `an image from ${found.srcs.find((s) => !s.startsWith("blob:"))}`);
  ctx.expect(/img-src 'self' blob:;/.test(found.policy), `policy: ${found.policy}`);
}

export const attach: Domain = {
  name: "attach",
  actions: {
    /** AC-11: attach by the picker and by paste; previews with Remove; the
     * refusals named; the C-1 note; a send with images and no text. */
    compose: async (ctx) => {
      await probe(ctx);
      const name = ctx.uid("img");
      const s = await ctx.step("a session", () => ctx.bridge.addClaude(name, ctx.uid("imgp")));
      await ctx.step("the conversation shows the note beside Image", async () => {
        await openConversation(ctx, name);
        await stub(ctx);
        await ctx.page.visible('[data-qa="composer-attach"]');
        await ctx.page.textContains("#attach-note", NOTE);
        await makeFiles(ctx, [
          { name: "one.png", type: "image/png", w: 640, h: 360 },
          { name: "two.jpg", type: "image/jpeg", w: 300, h: 500 },
          { name: "notes.txt", type: "text/plain" },
          { name: "shot.png", type: "image/png", w: 200, h: 120 },
          { name: "big.png", type: "image/png", w: 1800, h: 1200 },
        ]);
      });
      await ctx.step("the picker uploads images and names a file it refuses", async () => {
        await pick(ctx, [0, 1, 2]);
        await ctx.page.textContains('[data-qa="attach-state"]', "notes.txt: not a PNG, JPEG, GIF or WebP image");
        const ready = await ctx.eventually("two previews", async () => {
          const p = await previews(ctx);
          return p.length === 2 && p.every((i) => i.state === "attach-item:ready" && i.src.startsWith("blob:")) ? p : null;
        });
        ctx.expect(ready[0].text.includes("one.png"), JSON.stringify(ready));
      });
      await ctx.step("a pasted screenshot is attached; a fifth image is refused", async () => {
        await paste(ctx, 3);
        await ctx.eventually("three previews", async () => (await previews(ctx)).filter((i) => i.state === "attach-item:ready").length === 3);
        await pick(ctx, [4, 4]);
        await ctx.page.textContains('[data-qa="attach-state"]', "big.png: at most 4 images per message");
        ctx.expect((await ctx.page.value("#composer-text")) === "", "the paste put text in the box");
      });
      if (stubbed) {
        await ctx.step("a large image goes in full chunks", async () => {
          // big.png is still uploading (the stub takes 40 ms a chunk).
          await ctx.eventually("four ready", async () => (await previews(ctx)).filter((i) => i.state === "attach-item:ready").length === 4);
          const chunks: Json[] = await ctx.page.evaluate(() => (window as any).__attach.calls.filter((c: any) => c.method === "attachment_chunk"));
          const byUpload = new Map<string, Json[]>();
          for (const c of chunks) byUpload.set(c.upload_id, [...(byUpload.get(c.upload_id) ?? []), c]);
          const multi = [...byUpload.values()].find((list) => list.length > 1);
          ctx.expect(!!multi && multi.slice(0, -1).every((c) => c.size === 32768), `chunks: ${JSON.stringify([...byUpload.values()].map((l) => l.map((c) => c.size)))}`);
        });
      }
      await ctx.step("Remove takes one off before sending", async () => {
        await ctx.page.click('#attach-list .attach-item:last-child [data-qa="attach-remove"]');
        await ctx.eventually("three left", async () => (await previews(ctx)).length === 3);
        await ctx.page.click('#attach-list .attach-item:last-child [data-qa="attach-remove"]');
        await ctx.eventually("two left", async () => (await previews(ctx)).length === 2);
      });
      if (stubbed) {
        await ctx.step("an image removed while it uploads is cancelled at the bridge", async () => {
          await makeFiles(ctx, [{ name: "huge.png", type: "image/png", w: 900, h: 700, noise: true }, { name: "broken.png", type: "image/png", fake: true }]);
          await pick(ctx, [0]);
          await ctx.eventually("its upload", async () => (await previews(ctx)).some((i) => i.state === "attach-item:uploading" && i.text.includes("huge.png")));
          await ctx.page.click('#attach-list .attach-item:last-child [data-qa="attach-remove"]');
          await ctx.eventually("the cancel", async () => ctx.page.evaluate(() => (window as any).__attach.calls.some((c: any) => c.method === "attachment_cancel")));
          ctx.expect((await previews(ctx)).length === 2, "the removed image stayed");
        });
        await ctx.step("a failed image blocks Send until it is removed", async () => {
          await pick(ctx, [1]);
          await ctx.eventually("the failure", async () => (await previews(ctx)).some((i) => i.state === "attach-item:failed" && i.text.includes("does not decode")));
          await ctx.page.click('[data-qa="composer-send"]');
          await ctx.page.textContains('[data-qa="attach-state"]', "Remove the failed image");
          ctx.expect(!(await ctx.page.evaluate(() => (window as any).__attach.calls.some((c: any) => c.method === "user_send"))), "it was sent");
          await ctx.page.click('#attach-list .attach-item--failed [data-qa="attach-remove"]');
        });
      }
      await ctx.step("Send with images and no text: the ids go, the previews clear", async () => {
        await ctx.page.click('[data-qa="composer-send"]');
        await ctx.page.hidden('[data-qa="attach-list"]', 10_000);
        if (stubbed) {
          const sent = await ctx.page.evaluate(() => (window as any).__attach.calls.find((c: any) => c.method === "user_send"));
          ctx.expect(sent?.attachments?.length === 2 && sent.message === "" && sent.session_id === s.session_id, JSON.stringify(sent));
        }
        await ctx.page.textContains("#composer-hint", "Sent");
      });
      await ctx.step("no image from a URL", () => onlyBlobs(ctx));
    },

    /** AC-11, R-1, R-2: thumbnails in the conversation open the full image;
     * Delete all on the Peers tab leaves the messages with "Image removed." */
    view: async (ctx) => {
      await probe(ctx);
      const name = ctx.uid("imv");
      await ctx.step("a session", () => ctx.bridge.addClaude(name, ctx.uid("imvp")));
      await ctx.step("send it a message with an image", async () => {
        await openConversation(ctx, name);
        await stub(ctx);
        await makeFiles(ctx, [{ name: "diagram.png", type: "image/png", w: 900, h: 500 }]);
        await pick(ctx, [0]);
        await ctx.eventually("the preview", async () => (await previews(ctx)).some((i) => i.state === "attach-item:ready"));
        await send(ctx, "Here is the diagram.");
        await ctx.page.hidden('[data-qa="attach-list"]', 10_000);
      });
      await ctx.step("the conversation shows its thumbnail under the text", async () => {
        const thumb = await ctx.eventually("the thumbnail", async () => ctx.page.evaluate(() => {
          const img = document.querySelector('#thread [data-qa="image-thumb"] img') as HTMLImageElement | null;
          return img?.getAttribute("src")?.startsWith("blob:") && img.complete && img.naturalWidth > 0 ? { w: img.getBoundingClientRect().width, label: img.parentElement!.getAttribute("aria-label") } : null;
        }), 15_000);
        ctx.expect(thumb.w <= 161 && thumb.label!.includes("diagram.png, 900 by 500"), JSON.stringify(thumb));
        await ctx.page.textContains("#thread", "Here is the diagram.");
      });
      await ctx.step("a click opens the full image in the page", async () => {
        await ctx.page.click('#thread [data-qa="image-thumb"]');
        await ctx.page.visible('[data-qa="image-viewer"]');
        const full = await ctx.eventually("the full image", async () => ctx.page.evaluate(() => {
          const img = document.getElementById("image-viewer-img") as HTMLImageElement;
          return !img.hidden && img.complete && img.naturalWidth === 900 ? { modal: document.getElementById("image-viewer")!.matches(":modal"), title: document.getElementById("image-viewer-title")!.textContent } : null;
        }));
        ctx.expect(full.modal && full.title!.startsWith("diagram.png (900 x 500"), JSON.stringify(full));
        await onlyBlobs(ctx);
        await ctx.page.click('[data-qa="image-viewer-close"]');
        await ctx.page.hidden('[data-qa="image-viewer"]');
        ctx.expect((await ctx.page.dialogs()).length === 0, "a browser dialog opened");
      });
      await ctx.step("Peers > Images: the space they take; Delete all asks in the page", async () => {
        await ctx.page.click('.tabs__tab[data-tab="peers"]');
        await ctx.nav("peers", "images");
        await ctx.page.textContains('[data-qa="images-usage"]', /\d+ images?, \d/);
        await ctx.page.click('[data-qa="images-delete"]');
        await ctx.page.textContains("#images-confirm-text", "The messages keep their text");
        await ctx.page.click('[data-qa="images-confirm-delete"]');
        await ctx.page.textContains('[data-qa="images-note"]', "All images were deleted.");
        await ctx.page.textContains('[data-qa="images-usage"]', "No images");
        ctx.expect((await ctx.page.dialogs()).length === 0, "a browser dialog opened");
      });
      await ctx.step("the message keeps its text and says the image was removed", async () => {
        await ctx.page.click('.tabs__tab[data-tab="chats"]');
        await ctx.page.textContains("#thread", "Image removed.", 10_000);
        await ctx.page.textContains("#thread", "Here is the diagram.");
      });
    },
  },
};
