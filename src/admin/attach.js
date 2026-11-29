// Images from the user (REQ-051): attach by the Image button, by paste or by
// dropping files on the composer; each is uploaded at once in chunks
// (attachment_begin, _chunk, _finish) and previewed with the bridge's own
// thumbnail. The conversation shows thumbnails that open the full image, and
// the Peers tab shows the space images take, with Delete all. Every image the
// page shows is a blob made from the bridge's bytes: no URL is ever loaded.
// Loaded after admin.js, whose helpers ($, call, element, selected, ...) it
// uses. The texts match the phone app's (src/phone/web/phone.js).
"use strict";

const IMAGE_TYPES = ["image/png", "image/jpeg", "image/gif", "image/webp"];
const IMAGE_MAX_BYTES = 10 * 1024 * 1024;
const IMAGES_MAX = 4;
// { key, name, state: "uploading" | "ready" | "failed", done, total, attachment, error }
let pendingImages = [];
const thumbUrls = new Map(); // attachment id -> blob URL, or null when it cannot be shown
const thumbErrors = new Map(); // attachment id -> why
const thumbLoads = new Map(); // attachment id -> Promise

function toBase64(bytes) {
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(text);
}
function fromBase64(text) {
  const raw = atob(text);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}
// The admin page is served from 127.0.0.1, a secure context: WebCrypto.
async function sha256Hex(bytes) {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return [...digest].map((b) => b.toString(16).padStart(2, "0")).join("");
}
// Binary units, labelled as such (KiB, MiB), as the bridge's reference lines.
function sizeText(bytes) {
  return bytes >= 1024 * 1024 ? `${(bytes / 1024 / 1024).toFixed(1)} MiB` : `${Math.max(1, Math.round(bytes / 1024))} KiB`;
}

/** The thumbnail of an attachment as a blob URL, fetched once. */
function loadThumb(id) {
  if (!thumbLoads.has(id)) {
    thumbLoads.set(id, call({ method: "attachment_thumb", id }).then((reply) => {
      const url = URL.createObjectURL(new Blob([fromBase64(reply.data)], { type: reply.mime }));
      thumbUrls.set(id, url);
      return url;
    }, (error) => {
      // No answer (a TypeError from fetch) may be tried again on the next
      // draw; only a refusal is kept and said.
      if (error instanceof TypeError) {
        thumbLoads.delete(id);
        return null;
      }
      thumbUrls.set(id, null);
      thumbErrors.set(id, error.message);
      return null;
    }));
  }
  return thumbLoads.get(id);
}
function forgetThumb(id) {
  const url = thumbUrls.get(id);
  if (url) URL.revokeObjectURL(url);
  thumbUrls.delete(id);
  thumbErrors.delete(id);
  thumbLoads.delete(id);
}

// Images go to local sessions only (REQ-051 S-2): a conversation with a
// paired laptop's session says so instead of offering them.
function attachBlocked() {
  if (selected?.kind !== "dm") return null;
  const host = sessions.find((s) => s.session_id === selected.address)?.host;
  return host ? `Images to sessions on ${host} are not supported yet.` : null;
}

// Drops an unfinished upload at the bridge (attachment_cancel), so a
// removed or failed image frees its slot of the 4 at once.
async function cancelUpload(item) {
  if (!item.uploadId || item.attachment) return;
  const id = item.uploadId;
  item.uploadId = null;
  try {
    await call({ method: "attachment_cancel", upload_id: id });
  } catch (error) {
    $("attach-state").textContent = `${item.name}: not cancelled at the bridge (${error.message}); it is dropped there within 10 minutes.`;
  }
}

async function uploadImage(item, file) {
  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    const begun = await call({
      method: "attachment_begin",
      name: file.name || "image",
      mime: file.type,
      size: bytes.length,
      sha256: await sha256Hex(bytes),
      client_id: item.key,
    });
    item.uploadId = begun.upload_id;
    if (!pendingImages.includes(item)) return cancelUpload(item); // removed meanwhile
    item.total = Math.max(1, Math.ceil(bytes.length / begun.chunk_max));
    renderPendingImages();
    for (let index = 0; index < item.total; index++) {
      if (!pendingImages.includes(item)) return cancelUpload(item); // removed while uploading
      const chunk = bytes.subarray(index * begun.chunk_max, (index + 1) * begun.chunk_max);
      await call({ method: "attachment_chunk", upload_id: begun.upload_id, index, data: toBase64(chunk) });
      item.done = index + 1;
      updatePendingProgress(item);
    }
    const finished = await call({ method: "attachment_finish", upload_id: begun.upload_id });
    item.attachment = finished.attachment;
    item.uploadId = null;
    if (!pendingImages.includes(item)) return; // removed during the finish: never fetched
    item.state = "ready";
    await loadThumb(item.attachment.id);
    if (!pendingImages.includes(item)) forgetThumb(item.attachment.id);
  } catch (error) {
    item.state = "failed";
    item.error = error instanceof TypeError ? "No answer from the bridge. Remove it and pick it again." : error.message;
    void cancelUpload(item); // it says its own failure
  }
  renderPendingImages();
}

/** Adds picked, pasted or dropped files: images within the limits are
 * uploaded; the others are named with the reason. */
function addImages(files) {
  const blocked = attachBlocked();
  if (blocked) {
    $("attach-state").textContent = blocked;
    return;
  }
  const refused = [];
  for (const file of files) {
    const name = file.name || "image";
    if (!IMAGE_TYPES.includes(file.type)) refused.push(`${name}: not a PNG, JPEG, GIF or WebP image`);
    else if (file.size > IMAGE_MAX_BYTES) refused.push(`${name}: over 10 MiB`);
    else if (pendingImages.length >= IMAGES_MAX) refused.push(`${name}: at most ${IMAGES_MAX} images per message`);
    else {
      const item = { key: crypto.randomUUID(), name, state: "uploading", done: 0, total: 0 };
      pendingImages.push(item);
      uploadImage(item, file);
    }
  }
  $("attach-state").textContent = refused.join(". ");
  renderPendingImages();
}

function removePendingImage(item) {
  pendingImages = pendingImages.filter((i) => i !== item);
  if (item.attachment) forgetThumb(item.attachment.id);
  cancelUpload(item);
  renderPendingImages();
  $("composer-attach").focus();
}

function updatePendingProgress(item) {
  const bar = document.querySelector(`#attach-list [data-key="${item.key}"] progress`);
  if (bar) { bar.max = item.total; bar.value = item.done; }
}

function renderPendingImages() {
  const list = $("attach-list");
  list.replaceChildren(...pendingImages.map((item) => {
    const li = element("li", `attach-item attach-item--${item.state}`);
    li.dataset.key = item.key;
    li.dataset.qa = `attach-item:${item.state}`;
    if (item.state === "ready" && thumbUrls.get(item.attachment.id)) {
      const img = element("img", "attach-item__img");
      img.src = thumbUrls.get(item.attachment.id);
      img.alt = `${item.name}, ${item.attachment.width} by ${item.attachment.height}`;
      li.append(img, element("span", "attach-item__name", item.name));
    } else if (item.state === "uploading") {
      const bar = element("progress", "attach-item__progress");
      bar.setAttribute("aria-label", `Uploading ${item.name}`);
      if (item.total) { bar.max = item.total; bar.value = item.done; }
      li.append(bar, element("span", "attach-item__name", item.name));
    } else {
      li.append(element("span", "attach-item__name", item.state === "failed" ? `${item.name}: ${item.error}` : item.name));
    }
    const remove = element("button", "button button--quiet button--small attach-item__remove", "Remove");
    remove.type = "button";
    remove.dataset.qa = "attach-remove";
    remove.setAttribute("aria-label", `Remove ${item.name}`);
    remove.addEventListener("click", () => removePendingImage(item));
    li.append(remove);
    return li;
  }));
  list.hidden = !pendingImages.length;
  syncAttachControls();
}

// The Image button and the S-2 note for the open conversation; cheap, so
// the thread's redraw calls it (the list itself is left alone).
function syncAttachControls() {
  const blocked = attachBlocked();
  // Images picked for one conversation and now shown in a paired laptop's:
  // say why they cannot go there (S-2).
  if (blocked && pendingImages.length) $("attach-state").textContent = `${blocked} Remove the images or open a local session.`;
  else if (!blocked && /are not supported yet/.test($("attach-state").textContent)) $("attach-state").textContent = "";
  $("composer-attach").disabled = Boolean(blocked) || pendingImages.length >= IMAGES_MAX;
  $("composer-attach").title = blocked ?? "Attach up to 4 images (PNG, JPEG, GIF, WebP); you can also paste or drop them here";
}

// What sendMessage (admin.js) needs: the ids of the ready images, and
// whether one is still uploading (the send waits for it).
function readyAttachments() {
  return pendingImages.filter((i) => i.state === "ready").map((i) => i.attachment.id);
}
function imagesUploading() {
  return pendingImages.some((i) => i.state === "uploading");
}
// Why the images cannot go with a send now, or null: one failed, or the
// conversation is a paired laptop's (S-2).
function imagesProblem() {
  if (pendingImages.some((i) => i.state === "failed")) return "Remove the failed image or pick it again, then send.";
  const blocked = pendingImages.length ? attachBlocked() : null;
  return blocked ? `${blocked} Remove the images or open a local session.` : null;
}
function clearPendingImages() {
  // Sent: the thumbnails stay cached for the thread.
  pendingImages = [];
  $("attach-state").textContent = "";
  renderPendingImages();
}

/** The images of a message in the conversation: thumbnails that open the
 * full image. A removed image keeps its place and is never fetched. */
function messageImages(attachments) {
  const box = element("div", "msg__images");
  box.dataset.qa = "msg-images";
  for (const att of attachments) {
    if (att.removed) {
      box.append(element("p", "msg__image-removed", att.removed === "expired" ? "Image removed after 30 days." : "Image removed."));
      continue;
    }
    const button = element("button", "image-thumb");
    button.type = "button";
    button.dataset.qa = "image-thumb";
    button.setAttribute("aria-label", `Open image ${att.name}, ${att.width} by ${att.height}`);
    const img = element("img", "image-thumb__img");
    img.alt = "";
    // The space the thumbnail will take, so the thread does not jump.
    const scale = Math.min(1, 160 / Math.max(att.width, att.height));
    img.width = Math.max(1, Math.round(att.width * scale));
    img.height = Math.max(1, Math.round(att.height * scale));
    const shown = (url) => {
      if (url) img.src = url;
      else button.replaceWith(element("p", "msg__image-removed", `Image not shown: ${thumbErrors.get(att.id) || "unavailable"}`));
    };
    if (thumbUrls.has(att.id)) shown(thumbUrls.get(att.id));
    else loadThumb(att.id).then((url) => { if (button.isConnected) shown(url); });
    button.append(img);
    button.addEventListener("click", () => openImage(att));
    box.append(button);
  }
  return box;
}

let viewerUrl = null;
let viewerAsk = 0;
async function openImage(att) {
  const dialog = $("image-viewer");
  const img = $("image-viewer-img");
  const state = $("image-viewer-state");
  const ask = ++viewerAsk;
  $("image-viewer-title").textContent = `${att.name} (${att.width} x ${att.height}, ${sizeText(att.bytes)})`;
  img.hidden = true;
  state.textContent = "Loading the image...";
  if (!dialog.open) dialog.showModal();
  try {
    const parts = [];
    let mime = att.mime;
    for (let index = 0, total = 1; index < total; index++) {
      const reply = await call({ method: "attachment_read", id: att.id, index });
      if (ask !== viewerAsk || !dialog.open) return;
      total = reply.total;
      mime = reply.mime;
      parts.push(fromBase64(reply.data));
    }
    viewerUrl = URL.createObjectURL(new Blob(parts, { type: mime }));
    img.src = viewerUrl;
    img.alt = att.name;
    img.hidden = false;
    state.textContent = "";
  } catch (error) {
    if (ask === viewerAsk) state.textContent = error instanceof TypeError ? "No answer from the bridge." : error.message;
  }
}
function closeImage() {
  viewerAsk += 1;
  const img = $("image-viewer-img");
  img.removeAttribute("src");
  img.hidden = true;
  if (viewerUrl) URL.revokeObjectURL(viewerUrl);
  viewerUrl = null;
}

// The space images take, and Delete all (REQ-051 R-2), on the Peers tab.
let imagesUsage = null;
let confirmingDeleteAll = false;
async function refreshImagesUsage() {
  try {
    imagesUsage = await call({ method: "attachments_usage" });
  } catch (error) {
    imagesUsage = { error: error.message };
  }
  renderImagesUsage();
}
function imagesUsageText() {
  if (!imagesUsage) return "";
  if (imagesUsage.error) return imagesUsage.error;
  return imagesUsage.count ? `${imagesUsage.count} image${imagesUsage.count === 1 ? "" : "s"}, ${sizeText(imagesUsage.bytes)}` : "No images";
}
function renderImagesUsage() {
  $("images-usage").textContent = imagesUsage?.error ? imagesUsage.error
    : imagesUsage ? `${imagesUsageText()} kept for your messages. Images are deleted with their message and 30 days after it was sent.` : "";
  const none = !imagesUsage?.count;
  $("images-delete").hidden = confirmingDeleteAll;
  $("images-delete").disabled = none;
  $("images-confirm").hidden = !confirmingDeleteAll;
  $("images-confirm-text").textContent = confirmingDeleteAll && imagesUsage?.count
    ? `Delete all ${imagesUsage.count} image${imagesUsage.count === 1 ? "" : "s"} (${sizeText(imagesUsage.bytes)})? The messages keep their text; the images are gone for you and for the agents.` : "";
  if (typeof renderPeersNav === "function" && !$("tab-peers").hidden) renderPeersNav();
}
async function deleteAllImages() {
  try {
    imagesUsage = await call({ method: "attachments_delete_all" });
    confirmingDeleteAll = false;
    $("images-note").textContent = "All images were deleted.";
    for (const id of [...thumbUrls.keys()]) forgetThumb(id);
    // Images not yet sent are gone too: the composer drops them.
    for (const item of pendingImages) cancelUpload(item);
    pendingImages = [];
    renderPendingImages();
    shownThread = "";
    showError(null);
  } catch (error) {
    $("images-note").textContent = error.message;
  }
  renderImagesUsage();
}

document.addEventListener("DOMContentLoaded", () => {
  const composer = $("composer");
  $("composer-attach").addEventListener("click", () => $("attach-input").click());
  $("attach-input").addEventListener("change", () => {
    const files = [...$("attach-input").files];
    $("attach-input").value = "";
    addImages(files);
  });
  // A pasted image (a screenshot) is attached; pasted text stays text.
  $("composer-text").addEventListener("paste", (event) => {
    const files = [...(event.clipboardData?.files ?? [])].filter((f) => f.type.startsWith("image/"));
    if (!files.length) return;
    event.preventDefault();
    addImages(files);
  });
  composer.addEventListener("dragover", (event) => {
    if (![...(event.dataTransfer?.types ?? [])].includes("Files")) return;
    event.preventDefault();
    composer.classList.add("composer--drop");
  });
  composer.addEventListener("dragleave", (event) => {
    if (!composer.contains(event.relatedTarget)) composer.classList.remove("composer--drop");
  });
  composer.addEventListener("drop", (event) => {
    composer.classList.remove("composer--drop");
    const files = [...(event.dataTransfer?.files ?? [])];
    if (!files.length) return;
    event.preventDefault();
    addImages(files);
  });
  $("image-viewer").addEventListener("close", closeImage);
  $("images-delete").addEventListener("click", () => {
    confirmingDeleteAll = true;
    $("images-note").textContent = "";
    renderImagesUsage();
    $("images-confirm-cancel").focus();
  });
  $("images-confirm-cancel").addEventListener("click", () => {
    confirmingDeleteAll = false;
    renderImagesUsage();
    $("images-delete").focus();
  });
  $("images-confirm-delete").addEventListener("click", deleteAllImages);
  renderPendingImages();
  refreshImagesUsage();
  setInterval(() => { if (!$("tab-peers").hidden) refreshImagesUsage(); }, 10000);
});
