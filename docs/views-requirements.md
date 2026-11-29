# REQ-054: Consistent, cross-referenced Issues and Requirements views

Status: master's spec (2026-11-29); D-1..D-5 confirmed by master as
recommended; architect-1 designs it with REQ-043 A-1 (Issues List),
REQ-044 A-1 (labels) and A-2 (Requirements Board and filters) as one shared
view module of the admin page. Register entry:
[requirements.md](requirements.md) REQ-054. The user asked: "requirements and
issues view should be constant and cross referenced" (read as consistent).

A separate requirement, not an amendment, because it binds two tabs that
belong to two requirements (REQ-043, REQ-044) and holds the rules neither
owns alone.

## Consistent

- C-1 View switcher: both tabs offer Board and List with the same control,
  in the same place, with the same keyboard behaviour; the Requirements tab's
  tree is a mode of its List (D-1).
- C-2 Filter bar: one component with the same order and look: search (each
  tab's BM25 search), issue, requirement, release, state (Issues) or lane
  (Requirements), owner (Issues; on the Requirements tab, the owner of a
  linked issue, D-2), status and level (Requirements only). A filter that
  does not apply to a tab is absent there, not disabled.
- C-3 Address: the view and every filter live in the page URL's hash in one
  shared format (`#issues?view=list&q=...&release=0.7.0`), so any filtered
  view reloads, can be shared, and the browser's back and forward step
  through views.
- C-4 Cards and rows: one card design and one row design (number or label
  first, title or summary, state or lane chip, assignee chips, linked items
  of the other kind), the same sizes, the same text-only rendering.
- C-5 Detail panel: one panel design for an issue (REQ-043 AC-21) and a
  requirement (REQ-044's detail): header with the number or label and the
  state or lane, the fields, the linked items of the other kind, then the
  history oldest first.

## Cross-referenced

- X-1 Every issue number shown on the Requirements tab, and every REQ id
  shown on the Issues tab, is a link: activating it opens the other tab with
  that item's detail open and the item selected in the current view.
- X-2 Back (the browser's, or the panel's own Back) returns to the previous
  tab with its view, filters, scroll position and selection.
- X-3 An issue's detail lists its requirements with their labels and lanes;
  a requirement's detail lists its issues with their state labels; each is a
  link as X-1.
- X-4 A link to an item that no longer exists or is filtered out still opens
  its detail (filters are not changed silently); a deleted or unknown item
  shows "not found" in the panel.
- X-5 Links never change data: following one moves no issue and edits no
  requirement.

## Acceptance criteria (qa/ e2e, headless; the shared module unit-tested)

1. AC-1: Both tabs render the switcher, filter bar, card, row and detail
   panel from the same module; a qa check compares their structure (same
   classes and order) on both tabs.
2. AC-2: Each filter in C-2 narrows the views of the tab it applies to and
   is absent on the other; filters combine with the search.
3. AC-3: The hash round-trips: for random filter sets (property test of the
   pure encoder), decode(encode(f)) = f; reloading and opening a copied URL
   restore the view.
4. AC-4: Activating an issue number on the Requirements tab opens the
   Issues tab with that card's detail open; a REQ id on the Issues tab opens
   that requirement's detail; Back restores the previous tab's view,
   filters, scroll and selection.
5. AC-5: Each detail panel lists the linked items of the other kind with
   their state or lane, and their links work as AC-4.
6. AC-6: A link to a filtered-out item opens its detail without changing the
   filters; an unknown id or number shows "not found".
7. AC-7: Following links changes no issue or requirement (history unchanged).
8. AC-8: All texts, including those carried in the hash, are shown as text
   only; a hash with markup or an unknown key is ignored, not rendered.

## Decisions (confirmed as recommended)

- D-1 The Requirements tree stays, as a mode of List (List or Tree toggle
  inside List), so both tabs share Board and List.
- D-2 The owner filter on the Requirements tab means "a linked issue is
  owned by", so the same filter answers "what is this session working on"
  on both tabs.
- D-3 One shared module in the admin page's own script, no framework or
  library (the admin page's CSP and the bridge's no-third-party rule).
- D-4 Order of delivery: the shared module comes with the first of the view
  specs to be built (#19's labels or #20's List), and the later ones use it;
  the release filter waits for REQ-052 (#10) on both tabs.
- D-5 Out of scope: the phone, paired laptops, other tabs, saved views.
