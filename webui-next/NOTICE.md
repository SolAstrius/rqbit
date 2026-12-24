# Provenance and licence

`webui-next` is a derivative work of **[autobrr/qui](https://github.com/autobrr/qui)**,
which is licensed **GPL-2.0-or-later**. This directory is therefore GPL-2.0-or-later
too, and ships qui's `LICENSE` verbatim. The rest of the rqbit repository remains
Apache-2.0; this directory is the exception.

## What was taken verbatim

Byte-for-byte copies from `qui/web/src`, still carrying their original SPDX headers:

- `src/index.css` — the whole design-token layer: the oklch palette in light and
  dark, `--ratio-*`, radius/shadow/typography scales, the `@theme inline` bridge.
- `src/components/ui/*` — 38 files. The full shadcn/Radix kit as qui styles it
  (button, badge, dialog, dropdown, context-menu, accordion, select, checkbox,
  progress, scroll-area, resizable, sheet, drawer, command, table, path-cell,
  truncated-text, SearchInput, …). Two carry small edits, noted at the top of
  each file: `dialog.tsx`/`sheet.tsx` had their one i18n call inlined, and
  `sonner.tsx` reads the theme from this app instead of `next-themes`.
- `src/components/torrents/DraggableTableHeader.tsx` — draggable, resizable,
  auto-fit-on-double-click column headers.
- `src/components/torrents/ColumnFilterPopover.tsx` — the per-column filter UI.
- `src/components/torrents/details/{StatRow,PieceBar}.tsx`
- `src/hooks/torrent-table/useColumnDnd.ts`, `src/hooks/useMediaQuery.ts`
- `src/lib/torrent-table/column-order.ts`
- `src/locales/{common,torrents}.json` — qui's English strings, so the copied
  components render the exact wording they were written for.

Layout, spacing and class vocabulary elsewhere (sidebar, filter rail, virtualized
table body, details panel) follow qui's components closely; those files say so at
the top.

## What was deliberately NOT taken

**qui's data model.** qui's frontend is built on qBittorrent's `Torrent` struct —
47 snake_case fields, nearly all required, many of which rqbit has no answer for
(`availability`, `popularity`, `priority`, `category`, `seen_complete`,
`auto_tmm`, per-torrent limits, session counters). Carrying that across would
have meant fabricating values to fill columns.

So `src/lib/derive.ts` defines `TorrentRow` from what rqbit actually reports, and
the table offers 17 columns instead of qui's 35. The missing ones are absent
rather than blank on purpose: a column that always reads "—" looks like a broken
client instead of an absent engine feature.

The same rule cuts the other way. Three views here have no qui or qBittorrent
equivalent, because the qBittorrent API cannot express them:

- **`PieceMap`** — four planes (have / partial-but-never-hash-checked / wanted /
  not selected). `torrents/pieceStates` has three values and no way to say
  "chunks are on disk but unverified", which is exactly what a peek leaves behind.
- **`PeekDialog`** — identify a file from its header without downloading it.
- **The Transport page and the peer `Via` column** — TCP / uTP / SOCKS split,
  which matters when peers are reached through a proxy.

`src/components/ui/tabs.tsx` is the one substantive fix rather than an
adaptation. Its active-tab highlight measured the trigger once on mount and
marked itself ready regardless of the result; mounted inside a sheet — which
this app does on phones and foldables — the triggers had not been laid out yet,
so it captured a 0px width and rendered as a 2px sliver at the left edge
forever. It now reaches the list through its own `parentElement` (the ref on
`TabsPrimitive.List` never arrived), retries while the width is 0, observes the
triggers rather than only their container, and slides with a CSS transition
instead of `motion`, which kept writing `width: 0px` regardless of its target.

Two small adaptations were needed to keep the copies otherwise verbatim:

1. `src/lib/i18n.ts` is a ~30-line stand-in for `react-i18next` that resolves the
   same keys against qui's English JSON, so no `t()` call site had to be edited.
2. `tanstackTableFeatures.ts` retypes qui's TanStack Table **v9** generics
   (`Table<Features, Data>`) to the **v8** form this app uses. That single type
   import is the only reason `DraggableTableHeader.tsx` is not byte-identical.

## Bundling caveat

Serving this from the rqbit binary (embedding `dist/` in the Rust build) creates a
combined work. Apache-2.0 is one-way compatible with **GPLv3**, not GPLv2, so such
a binary must be distributed under GPL-3.0 and cannot be upstreamed to
`ikatson/rqbit`. Running it privately triggers no obligation; distributing it does.
Serving `dist/` from any separate static server avoids the question entirely.
