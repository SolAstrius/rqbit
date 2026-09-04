# SURVEY — porting autobrr/qui onto rqbit

*2026-09-04. Sources read: `~/repos/contrib/qui` @ `0f457e6`, `~/repos/own/tools/rqbit` @ `b52eb563` (+ working tree), upstream `ikatson/rqbit` @ `a499d2f2` (v9.0.1), and the live `media/flood-adapter` ConfigMap.*

## 0. What is on disk now

| Path | What | Notes |
|---|---|---|
| `~/repos/contrib/qui` | autobrr/qui, `--depth 50`, tip `0f457e6` (2026-09-03) | Go 1.27 backend + React frontend |
| `~/repos/contrib/qui/vendor` | `go mod vendor`, 176 MB | Go is **not** installed on this Mac; ran it under `nix shell nixpkgs#go` (1.26.5, which auto-downloads the go1.27.0 toolchain `go.mod` pins) |
| `~/repos/contrib/qui/vendor/github.com/autobrr/go-qbittorrent` | 8 498 lines | The authoritative statement of the qBittorrent WebAPI surface qui can reach |
| `~/repos/own/tools/rqbit` | the live fork, tip `b52eb563` + uncommitted work | `~/repos/contrib/rqbit` is a **stale July checkout of the same fork** — ignore it |

## 1. The structural fact that picks the approach

`internal/qbittorrent/client.go`:

```go
type Client struct {
    *qbt.Client
    instanceID  int
    webAPIVersion string
    supportsSetTags bool
    ...
}
```

qui **embeds** the qBittorrent client. There is no backend interface anywhere: the interfaces that do exist (`mainDataProvider`, `torrentFilesClient`, `bulkActionTorrentSyncer`, …) are narrow seams cut for tests, all of them typed in terms of `qbt.*` structs. `internal/qbittorrent` alone is 19 679 lines, and `internal/services/{crossseed,automations,dirscan,reannounce,filesmanager}` call the qbt client directly on top of that.

So there are two ports, not one:

**A. qBittorrent-WebAPI shim in front of rqbit.** qui is left completely unmodified and keeps tracking upstream. The shim speaks `/api/v2/*` and translates to rqbit's JSON API. Everything else in the house that speaks qBittorrent (Sonarr/Radarr's qBittorrent client, autobrr, cross-seed tooling, Prowlarr) gets it for free.

**B. Native rqbit backend inside qui.** Requires first inventing the backend abstraction qui does not have, then reworking ~20k lines plus five service packages, and then carrying that as a permanent fork of a repo that ships several commits a day.

**Recommendation: A.** It is also the approach already proven here — see §7.

A useful lever for A: qui gates ~18 features on the reported **Web API version** (`setTagsMinVersion` 2.11.4, `torrentCreationMinVersion` 2.11.2, `renameFolderMinVersion` 2.7.0, `pathAutocompleteMinVersion` 2.11.2, …). A shim that reports a deliberately low version (say `2.0.0`) makes qui hide most of what rqbit cannot do, without any qui-side change. Everything at or below 2.0.0 — categories, recheck, set-location, per-torrent limits, trackers, priorities — is **not** gated and must be answered somehow.

## 2. rqbit's API as it stands

`GET /` self-describes. Full route table (`crates/librqbit/src/http_api/handlers/mod.rs`):

**Read** — `/`, `/stats`, `/stream_logs`, `/dht/stats`, `/dht/table`, `/torrents`, `/torrents/{id}`, `/torrents/{id}/metadata`, `/torrents/{id}/stats`, `/torrents/{id}/stats/v1`, `/torrents/{id}/haves`, `/torrents/{id}/piece_map`, `/torrents/{id}/peer_stats`, `/torrents/{id}/peer_stats/prometheus`, `/torrents/{id}/playlist`, `/torrents/playlist`, `/torrents/{id}/stream/{file_id}[/{*filename}]`, `/torrents/limits`

**Write** (absent when `read_only`) — `POST /torrents`, `/torrents/create`, `/torrents/limits`, `/torrents/resolve_magnet`, `/torrents/{id}/{pause,start,forget,delete,update_only_files,update_tags,add_peers,peek}`, `POST /rust_log`

**Fork-only, not upstream:** `/torrents/{id}/peek`, `/torrents/{id}/piece_map`, `/torrents/{id}/update_tags`, plus the `TorrentStats` fields `ratio`, `eta_seconds`, `finished_at`, `torrent_bytes`, `nothing_selected`, `peek_pieces` and per-torrent `tags` (commit `e67d595d`, added for the Flood adapter).

The one-shot list read is `GET /torrents?with_stats=true` — every torrent with its full `TorrentStats` in a single call. That is the natural backing for a `sync/maindata` response.

**Bug found in passing:** `TorrentAddQueryParams::expire_after_secs` and `AddTorrentOptions::expires_at` both document `POST /torrents/{id}/update_expiry` as the way to commit a provisional torrent. **That route does not exist** in the router — so today a provisional torrent cannot be committed through the HTTP API at all, only through the Rust `Session::update_expiry`. Worth fixing independently of this port.

## 3. What qui asks qBittorrent for

127 of the 230 methods on `go-qbittorrent`'s `Client` are referenced from qui's non-vendor tree (`.Foo(` / `.FooCtx(` pairs collapse to roughly 65 distinct operations). Grouped by endpoint family, against rqbit:

| qBittorrent family | qui uses | rqbit today | Verdict |
|---|---|---|---|
| `auth/login` | yes, cookie SID | HTTP Basic only | **Shim fakes it.** Trivial — the Flood adapter already does the equivalent |
| `app/version`, `app/webapiVersion`, `app/buildInfo` | yes, on every health check | none | **Shim synthesises.** This is the capability lever from §1 |
| `sync/maindata` (rid deltas) | **the hot path** — `SyncManager`, 2 s loop | none; `GET /torrents?with_stats=true` is a full read | **Shim computes deltas.** Diff consecutive full reads and keep `rid` state |
| `torrents/info` | yes | `GET /torrents` | maps |
| `torrents/properties` | yes | partial (`/torrents/{id}` + `/stats/v1`) | ~60 % of fields; see §4 |
| `torrents/files` | yes | `/torrents/{id}` files + `stats.file_progress` | maps |
| `torrents/pieceStates` | yes | **`/torrents/{id}/piece_map`** (fork) | maps, and better than qBittorrent's — it distinguishes have / read-unverified / wanted / not-selected |
| `torrents/{pause,resume,stop,start}` | yes | `/pause`, `/start` | maps |
| `torrents/delete` (with/without files) | yes | `/forget` (keep files) and `/delete` (with files) | maps exactly |
| `torrents/add` (file, URL, magnet) | yes | `POST /torrents` | maps; qBittorrent's `category`/`savepath`/`paused`/`tags` params partly map onto `output_folder`/`tags`/`paused` |
| `torrents/{tags,addTags,removeTags,createTags,deleteTags}` | yes | `/update_tags` (fork) + `tags` on list/details | maps, but rqbit has no *session-level* tag registry — a tag with no torrents does not exist |
| `torrents/{categories,createCategory,editCategory,removeCategories,setCategory}` | yes, heavily (crossseed, automations, dirscan all key on category) | **nothing** | **Shim owns it**, or model category as a reserved tag prefix |
| `torrents/trackers`, `addTrackers`, `removeTrackers`, `editTracker` | yes — tracker health, tracker icons, per-tracker filtering are headline qui features | trackers are held internally (`torrent_state/mod.rs:231`) but **never exposed**, and there is no per-tracker status/peer count | **rqbit gap.** The single biggest one |
| `torrents/recheck` | yes (bulk action, and in the post-add path) | **nothing** | **rqbit gap** |
| `torrents/reannounce` | yes (bulk action + a whole `reannounce` service) | **nothing** | **rqbit gap** |
| `torrents/{increase,decrease,top,bottom}Prio` | yes (4 bulk actions) | **nothing** — rqbit has no download queue | Hide via capability gating; queueing is a real design absence, not an API one |
| `torrents/filePrio` | yes | `/update_only_files` is include/exclude only, no 0–7 priority | Degrade to two-valued |
| `torrents/{setLocation,rename,renameFile,renameFolder}` | yes | **nothing** | **rqbit gap** |
| `torrents/{setDownloadLimit,setUploadLimit,setShareLimits}` per torrent | yes | per-torrent `ratelimits` exist in `AddTorrentOptions` but there is **no update endpoint** | **rqbit gap**, and a cheap one to close |
| `torrents/toggleSequentialDownload`, `toggleFirstLastPiecePrio` | yes | nothing | Gate off |
| `torrents/{export,pieceHashes,webseeds}` | yes | `/torrents/{id}/metadata` covers export | mostly maps |
| `torrentcreator/*` | yes | `POST /torrents/create` (no task/status model) | partial; gate off via `torrentCreationMinVersion` |
| `transfer/info`, `transfer/{up,down}loadLimit`, `speedLimitsMode` | yes | `GET /stats` + `GET|POST /torrents/limits` | maps; no alt-speed (scheduler) concept |
| `transfer/banPeers` | yes | nothing | Gate off |
| `sync/torrentPeers` | yes (`PeerSyncManager`) | `/torrents/{id}/peer_stats` | maps, different shape; no client/flags/country |
| `app/preferences`, `setPreferences` | yes | nothing (rqbit config is CLI flags) | **Shim synthesises** a read-mostly preferences blob |
| `app/getDirectoryContent`, `defaultSavePath` | yes (path autocomplete) | `default_output_folder` on `GET /` only | Partial; gate autocomplete off |
| `rss/*` (14 methods) | yes, a whole feature | nothing, and out of scope for a torrent engine | **Shim owns it** or the feature is dropped |
| `app/shutdown`, `processInfo`, `cookies` | yes | nothing | Gate off |

## 4. Field gap on the hot path

qui's entire list view, sorting, filtering and sidebar counts are driven by `qbt.Torrent` (62 fields). What rqbit can fill today from `GET /torrents?with_stats=true`:

**Direct** — `hash`, `name`, `size`/`total_size` (`stats.torrent_bytes`), `completed`/`downloaded` (`progress_bytes`), `amount_left`, `uploaded`, `progress`, `ratio`, `eta` (`eta_seconds`), `state` (from `stats.state` + `finished` + `nothing_selected`), `dlspeed`/`upspeed` (`stats.live.{download,upload}_speed.mbps` × 1 MiB), `save_path`/`content_path` (`output_folder`), `tags`, `completion_on` (`finished_at`), `infohash_v1`.

**Derivable from `peer_stats`** — `num_seeds`/`num_leechs` approximately, from the `live` / `seen` / `dead` / `not_needed` aggregate counters. No seed-vs-leech split exists; rqbit does not classify peers that way.

**Not available at all** — `added_on`, `time_active`, `seeding_time`, `last_activity`, `seen_complete`, `category`, `tracker`, `trackers_count`, `num_complete`, `num_incomplete`, `priority`, `availability`, `popularity`, `dl_limit`/`up_limit`, `downloaded_session`/`uploaded_session`, `max_ratio`/`ratio_limit`/`max_seeding_time`, `auto_tmm`, `f_l_piece_prio`, `seq_dl`, `super_seeding`, `force_start`, `private`, `magnet_uri`, `comment`, `created_by`, `download_path`, `infohash_v2`.

`added_on` is the one that hurts most: qui sorts by it by default, and the Flood adapter already had to leave `dateAdded` empty for exactly this reason. rqbit's `SerializedTorrent` persists `info_hash / trackers / output_folder / only_files / is_paused / tags / finished_at / expires_at` — adding `added_at` there is a one-field change that fixes it permanently.

## 5. Ranked rqbit-side additions

Ordered by (qui blast radius) ÷ (rqbit effort). 1–4 are worth doing whatever else happens; they are engine-level facts rqbit genuinely should expose.

1. **`added_at` on `SerializedTorrent`** + surface on list/details. One field; unblocks default sort ordering and every seed-time rule. Cannot be reconstructed by a shim after the fact.
2. **`GET /torrents/{id}/trackers`** — announce URL, last announce, interval, status, and (if the tracker reported them) seeders/leechers. Data already exists in `torrent_state`; unblocks qui's tracker health, tracker icons, per-tracker filtering, and fills `tracker`, `trackers_count`, `num_complete`, `num_incomplete`.
3. **`POST /torrents/{id}/recheck`** — no equivalent exists at all, and qui's post-add path calls it. Also generally missing from rqbit.
4. **`POST /torrents/{id}/reannounce`** — cheap given the announce loop already exists; qui ships a whole reannounce service on it.
5. **`POST /torrents/{id}/limits`** — per-torrent rate limits are already in `AddTorrentOptions::ratelimits`, with no way to change them afterwards. Pure plumbing.
6. **`POST /torrents/{id}/set_location`** (move on disk) and **`/rename_file`** — real work, but they are baseline qBittorrent operations, ungated by version.
7. **Uptime/activity counters per torrent** — `added_at` + `finished_at` gets most of it; `time_active`, `seeding_time` and `last_activity` need actual accounting.
8. **`POST /torrents/{id}/update_expiry`** — the route the existing doc comments already promise (§2).

Not recommended for rqbit: categories, priorities/queueing, RSS, alt-speed scheduling, super-seeding, auto-TMM. These are download-manager policy, not engine concerns; a shim (or qui itself) should own them.

## 6. What the shim must own no matter what

Even with all eight additions:

- **`rid` delta bookkeeping** for `sync/maindata` — snapshot the last full read per client and diff.
- **Cookie auth** (`auth/login` → `SID`), and Basic on the rqbit side.
- **Version/preferences synthesis**, including the deliberate version choice from §1.
- **Categories** — a name → save-path map plus per-torrent assignment. Cheapest honest implementation is a reserved tag prefix (`cat:movies`) so it round-trips through rqbit's existing tag persistence instead of a second database.
- **Session totals** (`alltime_dl`/`alltime_ul`) — rqbit's counters are per-process; `GET /stats` resets on restart.

## 7. Precedent: the Flood adapter

`kubectl -n media get cm flood-adapter-script` is a 444-line single-file Python shim doing exactly this shape of job — Flood's API on the front so Sonarr/Radarr can use their built-in Flood client, rqbit on the back, cookie auth in front and Basic behind. It is the reason `stats.ratio`, `eta_seconds`, `finished_at`, per-torrent `tags`, `/update_tags` and `default_output_folder` exist in this fork at all (its own docstring says so).

Two things to carry forward from it:

- Its status mapping already encodes the traps: `total_bytes` is the **selected** bytes and `torrent_bytes` the real size, so "size" must come from the latter; and `nothing_selected` must not be reported as complete, or a 1.5 GB torrent shows as *Done, 0 bytes*.
- **It exists only as a ConfigMap.** There is no copy in any repo. Whatever gets built for qui should not repeat that, and the Flood adapter itself should be moved into a repo while it is still readable.

## 8. Suggested next step

Stand the shim up as a Rust crate in this workspace (`crates/librqbit-qbit-compat`, mounted by `rqbit server` behind `/api/v2`) rather than as another out-of-tree Python service. In-process it can read session state directly, it can persist categories and `rid` snapshots through rqbit's existing session-persistence path instead of a new store, and every gap in §5 becomes a normal change in one repo instead of a cross-service negotiation.

---

# Part II — the gap read from both ends

§3–§5 asked one question: *what does qui want that rqbit cannot give?* That is only half the port. The other half is *what does rqbit do that the qBittorrent API has no way to say?* — because a shim that only answers the first question quietly throws the second away.

## 9. Direction A — qui asks, rqbit cannot answer

Three different kinds of "cannot", and they want three different responses.

### A1. rqbit lacks the capability, not just the endpoint

Adding a route is not enough; the engine has to learn to do the thing.

| Want | State in rqbit | Cost |
|---|---|---|
| `torrents/recheck` | no re-verify path exists at all outside initial checking | medium — the file-ops machinery is there, it needs to be re-entrant on a running torrent |
| `torrents/reannounce` | announce loop exists, cannot be poked | small |
| `{increase,decrease,top,bottom}Prio` | **rqbit has no download queue.** Every torrent runs concurrently | large; a design addition, not an API one |
| `torrents/setLocation` (move on disk) | nothing | medium |
| `torrents/{rename,renameFile,renameFolder}` | nothing | medium |
| `filePrio` 0–7 | `only_files` is a two-valued selection | medium; the chunk picker has no notion of relative priority |
| `time_active`, `seeding_time`, `last_activity` | not accounted anywhere | small-medium, needs a counter per torrent |
| per-torrent limit updates | `AddTorrentOptions::ratelimits` exists, no way to change it after add | **small — pure plumbing** |

### A2. rqbit has the data, does not expose it

These are the cheap wins; nothing new has to be computed.

- **Trackers.** `torrent_state/mod.rs:231` holds `pub trackers: HashSet<url::Url>`, and `SerializedTorrent` persists them. There is no endpoint. This one gap takes out qui's tracker health view, tracker icons, per-tracker filtering, and the `tracker` / `trackers_count` / `num_complete` / `num_incomplete` columns.
- **`added_at`.** One field on `SerializedTorrent`, next to the `finished_at` that is already there. A shim cannot invent it retroactively — every torrent that already exists loses its date forever if this is deferred.
- **Seeders/leechers.** rqbit's peer counters (`live`/`seen`/`dead`/`not_needed`) do not classify seed vs leech, but tracker announce responses carry the numbers already and are discarded.

### A3. Not rqbit's job — the shim (or qui) owns it permanently

Do **not** grow rqbit to cover these; they are download-*manager* policy, and rqbit is an engine.

Categories · RSS (14 methods) · `app/preferences` and `setPreferences` · alternative-speed scheduling · auto-TMM · super-seeding · force-start · share-limit/ratio-limit rules · queueing policy · `auth/login` cookie sessions · `alltime_dl`/`alltime_ul` (rqbit's counters are per-process and reset on restart) · `sync/maindata` `rid` delta bookkeeping.

## 10. Direction B — rqbit does things qBittorrent's API cannot express

Everything below is live in this fork and has **no representation** in `/api/v2/*`. Routed through a qBittorrent-shaped shim, it becomes invisible: qui will never show it, and any tool that reaches rqbit *through* the shim loses it.

| rqbit capability | Nearest qBittorrent thing | What is actually lost |
|---|---|---|
| **`POST /torrents/{id}/peek`** — sparse chunk-granular read: 64 KiB fetched to read four ranges of a 1.5 GB file, nothing downloaded, `x-rqbit-verified` / `x-rqbit-unverified-ranges` / `x-rqbit-waited-ms` on the response | *nothing* | The entire read-without-downloading model. This is what rutracker-mcp, annas-dl and cplus-peek are built on |
| **`piece_map` 4-plane** — have / partial-but-never-hash-checked / selected-and-missing / unselected | `torrents/pieceStates`, **3 states**: not-downloaded, downloading, downloaded | The *partial-unverified* plane has no qBittorrent value — and that is exactly the state `peek` creates. Through the shim, peeked pieces have to be reported as one of the three lies |
| **`stats.peek_pieces`** | *nothing* | Why peers are active on a torrent that reads as finished |
| **`stats.nothing_selected`** | `size` vs `total_size` implies it, no explicit flag | qBittorrent semantics force "selected nothing" to render as 100 % complete — the Flood adapter already had to special-case this |
| **`GET /torrents/{id}/stream/{file_id}`** — HTTP range streaming out of an in-progress torrent, with the picker prioritising the read head | *nothing* | Play-while-downloading |
| **`/torrents/{id}/playlist`, `/torrents/playlist`** — M3U, per torrent and session-wide | *nothing* | Direct handoff to IINA/VLC |
| **`POST /torrents/resolve_magnet`** and `list_only` — resolve metadata **without adopting the torrent** | must add, read, then delete | Non-destructive inspection |
| **`expires_at` / provisional torrents** — added only to be inspected, reaped automatically if nobody commits | *nothing* | The inspect-then-commit lifecycle; without it a crashed caller leaks torrents forever |
| **Per-peer `conn_kind` + session `connections` split** — socks / tcp / utp × v4/v6 | peer list has no transport field | With this rqbit running uTP-over-SOCKS through gluetun, this is the telemetry that says whether the transport is working |
| **`GET /dht/table`** — full routing-table dump | `dht_nodes` count in `server_state` | DHT diagnostics |
| **`GET /torrents/{id}/haves`** — raw bitfield | *nothing* | Cheap bulk availability |
| **`GET /stream_logs` + `POST /rust_log`** — structured log stream, runtime level change | *nothing* | qui has its own log viewer, but not of rqbit's logs |
| **`/torrents/{id}/peer_stats/prometheus`** | *nothing* | Per-torrent peer metrics |

The practical consequence: **do not put the shim in the request path for the tools that use those features.** rqbit's native API stays exposed and `peek`-based tooling keeps talking to it directly; the shim is an *additional* front door for qui and the \*arrs, not a replacement. That is already how the Flood adapter is deployed, and the same rule should hold here.

## 11. One more asymmetry, on qui's side

qui assumes it can see the **same filesystem** as the torrent client: hardlink/reflink trees (`pkg/hardlinktree`, `pkg/reflinktree`, `pkg/sharedextents`), orphan scan, mediainfo, and the whole cross-seed and automations feature set are filesystem operations, not API calls.

It does abstract this — `internal/fsops.Backend` with a `noopBackend` that returns `ErrNoFilesystemAccess` — so qui degrades rather than breaks. But in the k8s deployment, cross-seed, the automations hardlink index, orphan scan and mediainfo only light up if **qui mounts the same PVC as rqbit** (`/data/media/downloads` and friends). That is a deployment decision to make up front, not a detail: it decides how much of qui is actually usable here.

---

# Part III — "keep the frontend, write a Rust backend"

## 12. What the frontend actually is

| | |
|---|---|
| Size | **123 778 lines** of TS/TSX across 486 files |
| Stack | React 19, Vite 8, TanStack Router/Query/Table/Virtual, Radix + Tailwind 4, i18next (11 locales, 3.3 MB of JSON) |
| Coupling to Go | **None structural.** Plain Vite SPA; dev proxies `/api` → `localhost:7476`, prod is `//go:embed all:dist`. Rust serves the same `dist/` with `ServeDir`/`rust-embed` and nothing notices |
| Backend contract | **one file** — `web/src/lib/api.ts`, 2 927 lines, **173 endpoints** |

Weight by area: `components/torrents/` 28 582 · `components/instances/` 16 217 · `hooks/` 17 266 · `pages/` 16 764 · `lib/` 15 829 · `components/ui/` 4 414.

So the mechanical answer is **yes** — the UI detaches cleanly. Three things make it not the shortcut it looks like.

## 13. Obstacle 1 — the licence

qui is **GPL-2.0-or-later** (`LICENSE` + an SPDX header on every source file, frontend included). rqbit is **Apache-2.0**.

Apache-2.0 is one-way compatible with GPL**v3**, not GPLv2. So a binary that bundles qui's frontend with rqbit must be distributed under **GPL-3.0**, and:

- it can never be upstreamed to `ikatson/rqbit`;
- the fork's own rqbit changes stay Apache-licensed as files, but the *combined* work ships GPL;
- self-hosting alone triggers nothing (GPL obligations attach to distribution), so for this cluster it costs nothing — but publishing the image or repo means publishing the corresponding source under GPL.

Not a blocker. Just permanent, and worth knowing before, not after.

## 14. Obstacle 2 — the frontend is qBittorrent-shaped anyway

This is the one that actually matters. The frontend is backend-agnostic in **transport** — it never speaks `/api/v2/*`, it speaks qui's own REST:

```
GET /api/instances/{id}/torrents?page&limit&sort&order&search&filters
  -> { torrents, total, stats, counts, categories, tags, serverState, preferences, ... }
```

But it is qBittorrent-shaped in **domain model**. `web/src/types/torrents.ts` defines `Torrent` as qBittorrent's struct verbatim, snake_case, 47 fields, and nearly all of them **non-optional** — `added_on`, `availability`, `popularity`, `priority`, `private`, `category`, `seen_complete`, `auto_tmm`, `super_seeding`, `f_l_piece_prio`, `downloaded_session`, `max_seeding_time`… The sibling types are named `AppPreferences`, `ServerState`, `QBittorrentAppInfo`.

`TorrentTableColumns.tsx` offers **35 columns**. Against rqbit:

| | Columns |
|---|---|
| Fillable today | **16** — name, size, total_size, completed, downloaded, amount_left, uploaded, progress, ratio, eta, state, dlspeed, upspeed, save_path, tags, completion_on |
| Roughly derivable | 2 — num_seeds / num_leechs, from the peer counters, without a real seed-vs-leech split |
| Unlocked by the Part I §5 additions | ~6 — added_on, tracker, time_active, seeding_time, last_activity, num_complete/num_incomplete |
| **Permanently blank or fabricated** | ~11 — availability, popularity, priority, private, category, dl_limit, up_limit, ratio_limit, downloaded_session, uploaded_session, seen_complete |

**Writing a Rust backend does not escape the qBittorrent data model. It only moves where you fake it** — out of a shim and into the new backend. That is the crux: the frontend is the qBittorrent model made visible.

## 15. Obstacle 3 — the backend is the product

The frontend does **no** filtering, sorting, counting or paging. It sends `page/limit/sort/order/search/filters` and expects the server to return the window, plus sidebar counts, plus category/tag maps, plus server state — and to push deltas over SSE (`/api/stream`, `lib/dashboard-stream.ts`).

That machinery is what you would be discarding:

- **143 885 lines** of non-test Go (`internal/services/` 69 889 · `internal/api/` 21 251 · `internal/models/` 16 794 · `internal/qbittorrent/` 10 832).
- `internal/qbittorrent/sync_manager.go` alone is ~6 300 lines and is exactly the hot path: maindata delta merge, filter/sort/search, sidebar counts with generation-versioned caching, optimistic updates, tracker health.
- 173 endpoints in the contract. Roughly a third are core (auth, instances, torrents, files, peers, trackers, preferences, categories/tags, SSE); the rest are cross-seed, automations, backups, RSS, torznab/indexers, dir-scan, orphan-scan, notifications, themes, licensing.

Good news, small: the premium gating is **themes only** (`useLicense.ts`, `custom-themes.ts`) — no core feature is licence-locked, so a new backend can just answer "not licensed" and everything still works.

## 16. Verdict

**A. Shim (Part I).** Days, not months. qui works whole, upstream keeps shipping, and the \*arrs get a qBittorrent endpoint out of the same box. Cost: rqbit's real capabilities stay invisible (§10), and the fake fields live in the shim.

**B. Keep the whole frontend, write a Rust backend.** You inherit 124k lines of UI whose contract is 173 endpoints and whose data model is qBittorrent's, and you rewrite 144k lines of Go as the price of admission. Then you own a hard fork of a fast-moving React app: every upstream release has to be merged into a diverged tree, forever, or you freeze. **This is the worst of both — full backend cost plus fork-maintenance cost, and it still does not let you show a peek or a 4-plane piece map, because the frontend has no concept of either.**

**C. Take the parts, not the app.** Lift `components/torrents/` (28.5k lines — the virtualized table, filter sidebar, context menus, details panel, file tree) and `components/ui/`, drop the other ~95k lines, and build a small rqbit-native app around them with a contract that says what rqbit actually knows. No multi-instance, no cross-seed, no RSS, no 173 endpoints. And the domain model can then carry the things §10 lists: a peek inspector, the four-plane piece map as a first-class view, stream/playlist actions, socks/tcp/utp transport telemetry. Still a GPL fork (§13), but an honest one with no pretence of tracking upstream.

**Recommendation: A now, C if and when A annoys you.** A is the cheap correct move and buys the \*arrs too. C is where you end up if the goal is for rqbit's distinctive capabilities to be first-class in a UI — which is precisely what the qBittorrent model cannot express, and therefore what B cannot deliver either.
