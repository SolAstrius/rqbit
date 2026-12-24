# rqbit webui-next

A web UI for [rqbit](https://github.com/ikatson/rqbit) wearing
[autobrr/qui](https://github.com/autobrr/qui)'s design, driving rqbit's own HTTP
API directly. No Go backend, no qBittorrent compatibility shim, no server-side
companion of any kind — the browser talks to rqbit.

See [NOTICE.md](./NOTICE.md) for exactly what was copied from qui and what was not.

## Run it

```bash
npm install
# point at a local rqbit, or forward a remote one first:
#   kubectl -n media port-forward deploy/rqbit 3030:3030
RQBIT_URL=http://127.0.0.1:3030 RQBIT_AUTH=user:pass npm run dev
```

Then open http://localhost:3033. `RQBIT_AUTH` is only needed when rqbit runs with
`--http-api-basic-auth`; the dev proxy injects the header so the browser never
sees a credential prompt.

`npm run build` emits a static `dist/` that any server can host, including rqbit
itself — but read the bundling caveat in NOTICE.md before embedding it.

## What it does

- Virtualized table over the whole session — ~925 torrents render and sort in the
  browser with no server-side paging, because rqbit returns the full list with
  stats in one read.
- Filter rail by state and tag. There is no Categories section (rqbit has no
  categories) and no Trackers section (rqbit holds the tracker list internally but
  does not expose it).
- Details panel: General, Files (with include/exclude driving
  `update_only_files`), Peers (with the transport each peer arrived over), Pieces.
- **Inspect without downloading** — reads the head of any file through
  `POST /torrents/{id}/peek` and identifies it: DjVu, PDF, EPUB/ZIP, Matroska,
  MP4, FLAC, SQLite, text (UTF-8 or windows-1251), and so on, with a readable
  preview where one exists. rqbit fetches only the 16 KiB chunks covering the
  range, so this costs nothing and works on a torrent at 0%.
- Session and Transport pages: session counters, and connection outcomes split by
  TCP / uTP / SOCKS × v4 / v6.

## Layout by screen width

Three layouts, switched on two breakpoints (`src/hooks/useMediaQuery.ts`).

| Shape | Nav | List | Filters | Details |
|---|---|---|---|---|
| **< 768px** — phone, or a Fold's cover screen | bottom bar | cards | sheet | sheet from the bottom |
| **near-square, 768–1400px** — unfolded Pixel Fold (~950 × 980), squarish windows | 56px icon rail | full-width table | sheet from the rail | **pane below the table** |
| **768–1279px, wide** — small landscape windows | left sidebar | table | sheet from a header button | sheet from the right |
| **≥ 1280px, wide** — desktop | left sidebar | table | permanent left rail | resizable right panel |

A 17-column table is unreadable on a phone, so below 768px it becomes qui's card
layout: name, status, progress, ratio, live speeds, tags.

### The foldable layout

A ~1:1 screen is the interesting case, and it gets its own layout rather than a
squeezed desktop one. Splitting it left/right leaves the table ~500px — not
enough for a torrent name — while wasting 980px of height. So it splits
**top/bottom** instead: both panes keep the full width, and height, the abundant
dimension, is what gets divided. The details pane is a different component for
this (`DetailsHorizontal`), laying the stat groups out in four columns after
qui's `GeneralTabHorizontal` rather than the single column the side panel uses.

The 256px sidebar also becomes a 56px icon rail, which is 200px handed back to
torrent names on a screen where horizontal space is contested and vertical space
is not.

`useFoldable.ts` reads two platform features beyond the aspect-ratio query:
`(vertical-viewport-segments: 2)` reports that the viewport is genuinely split
across a hinge (tabletop posture), and `env(viewport-segment-*)` — measured off
a probe element, since env() is not readable from JS — gives the geometry. When
a hinge is present the split is pinned to it so no pane straddles the crease.
Both degrade silently: without them the aspect-ratio query alone still selects
this layout.

**Untested:** the hinge path. I could only emulate viewport sizes, not posture,
so the tabletop snapping has never run against a real device.

One trap worth recording: the filter rail carried `flex` in its own base class
list while the caller passed `hidden`. Both set `display`, tailwind-merge keeps
the last one, and the caller's class was not last — so the rail rendered at every
width and pushed the table off screen entirely. Components that expect the caller
to control visibility must not put a display utility in their own base classes.

## Tags are records, not labels

Worth knowing before touching anything tag-related. On a real session the tags
are a composite key written by tools, and a multi-tag torrent carries three
parts:

```
annas-dl              who added it     (owner label)
aa:a8a78289cb86       what it serves   (Anna's Archive record md5)
aa-used:1788547272    when last used   (lease / GC marker, mutable)

torrent-mcp + rt:6495721 + on-demand    the same shape, for RuTracker
```

Two consequences, both handled in `lib/tags.ts`:

**`POST /update_tags` replaces the whole set.** The obvious bulk-edit — show the
tags a selection has in common, write that set to all of them — therefore
*destroys* every tag not shared by all targets. On this session that silently
strips `aa:<md5>` and `aa-used:<ts>` off Anna's Archive collection torrents,
which is how annas-dl finds them again and how anything reaps them. So the
editor tracks additions and removals separately, re-reads each torrent's own
tags at save time, and applies only that difference. A tag the dialog never
showed is left exactly where it was, and a tool that retagged something while
the dialog was open is not clobbered either. Machine tags render locked, with a
tooltip saying what keys on them.

**`aa-used:<timestamp>` mints a new distinct tag per download,** so the tag list
grows without bound. The filter rail groups by namespace — Labels open by
default, `aa:` / `aa-used:` / `rt:` collapsed — so five real labels are not
buried under a hundred timestamps, and timestamps render as dates.

## Performance notes

Two things were measured and fixed rather than assumed, on a live 925-torrent
session:

1. **Main-thread jank.** Naively re-deriving the list on each 2 s poll cost a
   ~140 ms block per poll — one freeze every two seconds. `useTorrents` now keeps
   row objects (and the array itself) referentially stable when nothing display-
   relevant changed; since most torrents in a real session are idle, almost every
   row keeps its identity and the memoized row skips re-rendering. Measured
   long-task time over a 12 s window went from **465 ms to 0 ms**.

2. **Payload size.** `GET /torrents?with_stats=true` was 1.2 MB, and ~40% of it
   was `stats.file_progress` — one entry per file, 82k numbers across the session,
   which no list view reads. rqbit gained a `file_progress=false` query parameter
   (see `crates/librqbit/src/api.rs`) and this client passes it. Older rqbit
   builds ignore the unknown parameter and still work.

rqbit does not compress its API responses; adding a `tower-http` compression
layer would cut what remains by roughly an order of magnitude.
