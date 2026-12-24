# What is not built yet

> **Section A was worked through on 2026-09-05.** What shipped and what is still
> open is marked inline below.


Derived by diffing this app against qui's frontend and against rqbit's route
table, not from memory. Three separate kinds of gap, and they want different
responses.

---

## A. rqbit can do it, the UI just doesn't yet

Every item here is reachable through an endpoint that already exists. These are
the real backlog.

| Feature | rqbit surface | Notes |
|---|---|---|
| **Stream / play a file** | `GET /torrents/{id}/stream/{file_id}` | **DONE** - play buttons on media files in both details panes; `StreamDialog` with an inline player plus copy-URL and open-directly for IINA/VLC. Verified streaming a 2h film out of a live torrent. |
| **Global rate limits** | `GET`/`POST /torrents/limits` | **DONE** - Session page, MiB/s, empty means unlimited. |
| **Add peers manually** | `POST /torrents/{id}/add_peers` | still open — too niche to have earned UI yet |
| **Edit tags** | `POST /torrents/{id}/update_tags` | **DONE** - `TagEditor` from the context menu and the selection toolbar; on a multi-selection it starts from the tags every target already shares, so it cannot silently retag the others. Round-trip verified against the live session. |
| **Create a torrent** | `POST /torrents/create` | Not in `api.ts` at all. qui has `TorrentCreatorDialog`. |
| **Resolve a magnet before adding** | `POST /torrents/resolve_magnet` | **DONE** - the add dialog's *What is this?* lists the files without adding the torrent. |
| **Provisional add / commit** | `expire_after_secs` on add, `POST /torrents/{id}/update_expiry` | Not exposed. The inspect-then-commit lifecycle has no UI. |
| **DHT view** | `GET /dht/stats`, `GET /dht/table` | **DONE** - routing table v4/v6, outstanding requests and node id on the Session page. |
| **Live log stream** | `GET /stream_logs`, `POST /rust_log` | Not in `api.ts`. qui has a whole logs page; rqbit's own webui has `LogStream`. |
| **Raw availability bitfield** | `GET /torrents/{id}/haves` | Not in `api.ts`. `piece_map` supersedes it for display, but `haves` is cheaper for bulk checks. |
| **Session-wide playlist** | `GET /torrents/playlist` | **DONE** - linked from the Session page. |
| **Peek: multiple ranges at once** | `POST /torrents/{id}/peek` takes `ranges: [[off,len], …]` | **DONE** — head and tail arrive in one request, two 16 KiB chunks whatever the size in between. |

Smaller UI-only gaps, no new endpoint needed:

- ~~Sorting never persisted~~ — **DONE**, sort survives a reload like column order already did.
- **No column resize persistence** across reloads (the resize itself works).
- **No keyboard shortcuts** — qui has select-all, and a hotkey layer generally.
- ~~No drag-and-drop of `.torrent` files~~ — **DONE**, drop anywhere on the window.
- **No bulk selection on the phone card list** beyond long-press-free tapping; the checkbox mode exists but has no entry point.
- ~~Delete used `window.confirm`~~ — **DONE**, uses the copied alert-dialog and names Forget as the non-destructive alternative.
- ~~No error boundary~~ — **DONE**, a render error shows its message with retry and reload.
- ~~No empty/first-run state~~ — **DONE**, an empty session and an over-filtered list now say different things.

---

## B. Blocked on rqbit — needs the Part I §5 API work first

These cannot be built, in this app or any other, until rqbit exposes the data.
See `SURVEY-qui-port-2026-09-04.md` §5.

| Feature | Blocked on |
|---|---|
| **Trackers tab** — announce URLs, status, last announce, per-tracker peer counts | no tracker endpoint (the data is in `torrent_state`, unexposed) |
| **Sort by date added**, seed-time rules, torrent age | no `added_at` field |
| **Seeders / leechers columns** | rqbit does not classify peers; tracker announce counts are discarded |
| **Recheck / force-recheck** | no recheck path in the engine at all |
| **Reannounce** | announce loop cannot be poked |
| **Move / set location, rename file or folder** | not implemented |
| **Per-torrent speed limits** | `AddTorrentOptions::ratelimits` exists, no update endpoint |
| **File priorities (0–7)** | `only_files` is include/exclude only |
| **Queue position, force-start** | rqbit has no download queue |
| **Uptime / seeding-time / last-activity columns** | not accounted anywhere |

---

## C. Deliberately not carried over from qui

Not backlog. These are either qBittorrent-model features rqbit has no equivalent
for, or they belong to qui's Go backend rather than to a torrent client UI.

- **Multi-instance** — instance list, per-instance scoping, cross-instance
  torrent views. There is one rqbit session.
- **Categories** — rqbit has tags, not categories. See NOTICE.md.
- **Cross-seed** — matching, blocklist, season packs, manual apply. A backend
  service with its own database.
- **Automations** — rule engine, dry-run, activity log.
- **Backups / restore** — scheduled snapshots of instance state.
- **RSS** — feeds, folders, rules, article matching (14 qBittorrent endpoints).
- **Torznab / indexer search** — Jackett/Prowlarr integration, caps sync,
  search history.
- **Dir-scan and orphan-scan** — filesystem reconciliation; needs qui's `fsops`
  layer and the same mounts as the client.
- **Mediainfo** — reads media headers off local disk. Worth noting the *peek*
  inspector reaches the same conclusion without any filesystem access at all.
- **Auth, users, OIDC, API keys, themes marketplace, licensing, notifications,
  external programs, tracker icons/customizations, update banner.**
- **i18n** — qui ships 11 locales. Only its English strings are here, behind a
  30-line shim (see NOTICE.md).

---

## D. Known rough edges

- **The hinge path in `useFoldable.ts` has never run.** Viewport size can be
  emulated; posture cannot. Untested against a real device.
- **rqbit does not compress API responses.** A `tower-http` compression layer
  would cut the list payload ~10×; not added, it is a dependency decision.
- **`file_progress=false` needs a rqbit rebuild** to take effect. The deployed
  binary ignores the parameter and sends the fat payload, which still works.
- **Single JS chunk, 797 kB (246 kB gzipped).** No code splitting.
- **No tests.** qui's copied components arrived without their test files.
