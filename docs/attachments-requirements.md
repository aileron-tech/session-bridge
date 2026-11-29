# REQ-051: Images from the user, requirements detail

Status: spec locked; D-1..D-7 confirmed by master as recommended (architect-1, in the requirements role). Tracked as
#17. Register entry: [requirements.md](requirements.md) REQ-051. Extends
REQ-019 (the user's messages), REQ-020 (channel posts), REQ-036 and REQ-047
(phone).

## Problem

The user asked: "user should be able to attach image from UI admin; user
should be able to attach image from UI phone connected".

## What the agents accept (installed versions, 2026-11-28)

- Claude Code 2.1.332: a peer message over the UDS inbox may carry
  `file_attachments`, but that path is behind a feature flag that is off by
  default (`tengu_send_file`, 30 MiB limit), so the bridge cannot rely on it.
  Claude reads an image file named by path with its own Read tool, under its
  own permission checks (a file outside the project asks, unless the user's
  settings allow it).
- codex-cli 0.172.0: `codex queue` takes `--message <TEXT>` only. The app
  server's experimental `thread/queue/add` takes `UserInput` items including
  `localImage { path }`; Codex also has a `view_image` tool for a path named
  in text.
- So one path works for both agents today: the image saved as a local file,
  named in the message text, opened by the agent with its own tools and
  permissions.

## Scope (v1)

- The user attaches up to 4 images to a direct message or a channel post, on
  the admin page and on a paired phone (both phone modes).
- The bridge checks, re-encodes and stores each image, delivers a reference
  line per image in the message text, and shows thumbnails in the chat.

Out of scope v1: agents sending images, images to a paired laptop's sessions
(refused with a reason), files other than images, native image items
(`thread/queue/add`, Claude file transfers), editing an attachment.

## Requirements by part

Upload
- U-1 An upload is begun, sent in chunks and finished: `attachment_begin`
  (name, type, size, SHA-256), `attachment_chunk` (index, bytes), then
  `attachment_finish`. Chunks fit the request limits (the phone's 64 KiB body,
  the sealed call in no-certificate mode). The same calls serve the admin
  page and the phone.
- U-2 Accepted: PNG, JPEG, GIF (first frame), WebP; at most 10 MiB uploaded,
  at most 40 megapixels and 8192 pixels per side. The bytes must match the
  declared size and SHA-256, and decode.
- U-3 The bridge stores only a re-encoded copy (PNG, or JPEG for a JPEG
  upload), so metadata such as a phone's location (EXIF) never reaches an
  agent; the stored file is owner-only in the data folder
  (`attachments/<id>.<ext>`). An unfinished upload is dropped after 10
  minutes; at most 4 unfinished per client.
- U-4 Only the admin page and a paired phone allowed to send as the user
  (REQ-047's per-phone switch in no-certificate mode) may upload; the control
  socket and MCP are refused.

Sending
- S-1 `user_send` and `channel_send` take `attachments` (up to 4 finished
  upload ids, each used by one message only). The message text gets one line
  per image: `Attached image: <absolute path> (<type>, <width>x<height>,
  <size>)`, after the user's text.
- S-2 A message with attachments to a paired laptop's session is refused:
  "Images to sessions on <host> are not supported yet; nothing was sent."
- S-3 A channel post with images reaches every recipient with the same
  reference lines (one stored copy).
- S-4 Edit and delete (REQ-046) keep the attachments with the message; a
  deleted message's images are deleted with it.

Viewing
- V-1 The chat shows each image as a thumbnail (at most 320 pixels per side,
  JPEG, at most 48 KiB) that the page fetches from the bridge
  (`attachment_thumb`), not by URL; a click shows the full image
  (`attachment_read`, in chunks). No remote URL is ever loaded.
- V-2 The phone shows the same thumbnails through its own calls (sealed in
  no-certificate mode).

Retention
- R-1 Images are kept 30 days after their message was created, then their
  files are deleted; the message keeps its reference lines and the chat says
  "image removed after 30 days".
- R-2 The admin page shows the space attachments take and deletes them all
  on request (the messages keep their text).

Status of the content
- C-1 An image is the user's content, like their text (REQ-019): never
  approval of an action. Text inside an image (including text the user did
  not notice, such as hidden instructions in a picture from the web) reaches
  the agent as if the user had written it; this is stated in README and next
  to the attach button ("Agents read what an image shows as your words").

## Acceptance criteria

Pure (unit and property tests):

1. AC-1: The type, size, pixel and side limits refuse the first value outside
   each with the limit named; a wrong SHA-256 or size is refused.
2. AC-2: A re-encoded image keeps its pixels (dimensions equal, content equal
   for PNG) and carries no EXIF or other metadata (checked on a JPEG with a
   GPS tag).
3. AC-3: The reference line format, for each type.
4. AC-4: A decompression bomb (a small PNG declaring 30000x30000) is refused
   before decoding its pixels.

Daemon and interfaces:

5. AC-5: An upload in chunks out of order, a duplicate chunk, a missing
   chunk, or a finish before every chunk is refused; a good upload gives an id
   with type, size and dimensions; an unfinished upload is gone after 10
   minutes.
6. AC-6: A direct message with two images delivers once, with two reference
   lines whose paths exist, are owner-only and decode; a channel post gives
   every recipient the same lines.
7. AC-7: The control socket and MCP cannot upload or attach; a phone without
   send-as-user cannot; an upload id used twice is refused.
8. AC-8: A message with an image to a paired laptop's session is refused with
   S-2's reason and nothing is sent.
9. AC-9: Deleting a message (REQ-046) deletes its images; after 30 days
   (injected clock) the files are gone and the view says so.
10. AC-10: Through the phone in no-certificate mode, an upload of 1 MiB in
    sealed chunks gives the same stored file as through the admin page.

Pages (qa/ e2e, headless):

11. AC-11: The admin page attaches images by picker and by paste, shows
    previews with remove before sending, shows the C-1 note, and shows
    thumbnails in the conversation; a click opens the full image.
12. AC-12: The phone app attaches from the photo picker and shows thumbnails.
13. AC-13: No page loads an image from a URL other than a blob it made from
    the bridge's bytes.

## Decisions (confirmed as recommended)

- D-1 Delivery. Recommend: a local path in the text, read by the agent with
  its own tools and permissions, the one path both installed agents support.
  Alternative: native items (Codex `thread/queue/add` with `localImage`,
  Claude file transfers); rejected for v1 (experimental API, feature flag
  off, and a second delivery path).
- D-2 Storage. Recommend: the data folder, never the project folder (source
  and runtime data stay separate); the agent's own permission check applies
  when it reads outside its project.
- D-3 Re-encode. Recommend: yes, with the `image` crate pinned exactly (pure
  Rust decoders, limits set before decoding), to strip metadata and refuse
  malformed files. Alternative: store the upload as it is after a header
  check; rejected (location metadata, polyglot files).
- D-4 Chunked upload for every client, so the phone's 64 KiB body and the
  sealed call need no change.
- D-5 Paired laptops: refused in v1 (S-2); sending bytes across bridges is a
  new peer request.
- D-6 Retention 30 days, and a "delete all" on the admin page.
- D-7 Thumbnails made by the bridge (small, one call), the full image in
  chunks only on request.

## Trace

No test covers REQ-051 yet. Planned:

| AC | Test (to write, annotated `/* REQ-051: ... */`) |
|---|---|
| AC-1..AC-4 | `src/attachments_tests.rs` |
| AC-5..AC-9 | `tests/attachments.rs` |
| AC-10 | `tests/phone_plain.rs` |
| AC-11..AC-13 | `qa/domains/attachments.ts`, phone qa |
