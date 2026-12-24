# Cost of the blocked list, read from the engine

Every claim here is from the source at `b52eb563`, not estimated. File and line
references are given so each one can be checked.

---

## Minor — the mechanism exists, it just isn't reachable

### 1. `added_at` — trivial

One field on `SerializedTorrent` (`session_persistence/mod.rs`), beside the
`finished_at` that is already there, plus surfacing it on list/details.

The only judgement call: torrents already in a session have no value. Either
backfill them with "first seen at upgrade" or leave it null and let the UI say
so. Deferring costs the real dates of every torrent that already exists.

**~15 lines.**

### 2. Per-torrent rate limits — the engine work is already done

`TorrentStateLive` owns `ratelimits: Limits` (`torrent_state/live/mod.rs:223`),
built per torrent at `live/mod.rs:265`. `Limits` is built on `ArcSwapOption`
with `set_upload_bps` / `set_download_bps` (`limits.rs:44-56`) — already designed
for live mutation, and already used that way by the session-wide endpoint.

So nothing in the download path needs to change. What is missing is an accessor
on the manager handle, an API method, a route, and a field in
`SerializedTorrent` so the value survives a restart.

**~40 lines.**

### 3. File priority ordering — a TODO the picker is already waiting for

`FilePriorities` is `Vec<usize>` (`type_aliases.rs:17`) — a file download *order*,
already threaded through the whole picker: `iter_queued_pieces` walks files in
exactly that order (`chunk_tracker.rs:246-259`), and `PieceTracker` takes it on
every request (`piece_tracker.rs:62, 153`).

It is computed once, as "sort by filename", under a literal
`// TODO: make it configurable` (`live/mod.rs:245-249`).

Making it settable is a setter on `TorrentStateLocked.file_priorities`, an API,
and persistence. Note this plus the existing `only_files` exclusion already
covers what qBittorrent's 0–7 model is used for in practice — ordering and
"don't download this". True weighted priorities are not required.

**~50 lines.**

### 4. Seeders / leechers — parsed today, then thrown away

The numbers already arrive and are already decoded:
`complete` / `incomplete` at `tracker_comms_http.rs:142,151`, and
`leechers` / `seeders` at `tracker_comms_udp.rs:109-111,188-189`.

They are discarded because `TrackerComms::start` returns
`BoxStream<'static, SocketAddr>` (`tracker_comms.rs:284`) — peers, and nothing
else. There is no channel back to the torrent for anything the tracker said.

Cheap on its own only because it rides along with §5.

---

## Moderate — new plumbing, no new algorithms

### 5. Tracker state / a Trackers tab

The announce loop already knows everything a Trackers tab shows: the URL, the
interval it was told to use, the response, the error, and the retry backoff
(`tracker_comms.rs:380-396` for HTTP, `:471-527` for UDP). None of it leaves the
loop, for the same reason as §4.

Needs a per-tracker state record and a shared handle (a `watch` channel or an
`Arc<Mutex<…>>`) hung off `ManagedTorrentShared`, written by the announce loop
and read by the API. Contained to one crate plus a plumbing line plus a
handler — but it is a data path that does not exist, not a field that is hidden.

Delivers §4 and the `tracker`, `trackers_count`, `num_complete`,
`num_incomplete` columns at the same time.

### 6. Recheck

Closer than it looks. `TorrentStateInitializing::check()` already does full hash
validation (`initializing.rs:240`), and the `previously_errored` branch already
does precisely "clear the stored bitfield, then re-check" (`initializing.rs:245-250`).
`start()` from `Initializing` runs `check()` → `Paused` → `Live`
(`torrent_state/mod.rs:462-505`); from `Paused` it goes straight to `Live`.

So a recheck is: pause → `bitv_factory.clear(id)` → put the state back to
`Initializing` → `start()`. A new transition function, not a new algorithm.

The cost is state-machine correctness rather than volume — in-flight peers, a
concurrent `start()`, and what a recheck means for a torrent that is currently
seeding. **~60 lines and careful thought.**

### 7. Reannounce

Each tracker sleeps between announces with a bare
`tokio::time::sleep(interval)` (`tracker_comms.rs:396` HTTP, `:477` UDP). Poking
one means turning those into a `select!` on a notify handle.

Small in line count, but it touches both announce paths and has to not corrupt
the failure backoff (`tracker_comms.rs:258-264`).

### 8. `time_active` / `seeding_time` / `last_activity`

No per-torrent time accounting exists at all — the only clock is the session's
`startup_time` (`session_stats/snapshot.rs:28`). Needs counters that survive
pause/resume *and* restart, so persistence too. Straightforward, but it is new
state in several places rather than an exposure of existing state.

---

## Major — design work, not plumbing

### 9. Move / set location

`TorrentStorage` has **no rename or move operation** — the trait is
pread/pwrite/remove/ensure_length/take (`storage/mod.rs:129-213`). `output_folder`
lives in `ManagedTorrentOptions` (`torrent_state/mod.rs:143`), constructed once
when the torrent is added.

A real move is: pause, relocate the bytes (cross-filesystem means copy + verify +
delete, not `rename`), rebuild the storage against a new root, update
persistence, resume — plus a rollback when it fails halfway, and an
implementation in every storage backend (`filesystem`, `middleware`, `examples`).

### 10. Rename file / folder

Same trait gap. Smaller than a move because it stays on one filesystem, but it
has to reconcile with the on-disk name truncation logic — rqbit deliberately
derives `on_disk_name` from the torrent (`api.rs`, `truncate_path_component`), so
a user-chosen name becomes a third name to track and persist.

### 11. Queue position / force-start

**rqbit has no queue.** Every torrent runs concurrently; the only limiter is
`concurrent_initialize_semaphore`, which bounds *checking*, not downloading.

Adding one is a scheduler: active-slot limits, promotion and demotion rules,
what "queued" means for a torrent that is seeding rather than downloading, and
how that interacts with the existing Initializing/Paused/Live machine. This is a
feature with its own design, not an endpoint.

---

## If the goal is the most UI unlocked per unit of engine work

1. **§1 `added_at`** — 15 lines, and it is the only item on this list that gets
   *worse* by waiting: every torrent added before it lands has no real date.
2. **§2 per-torrent limits** — 40 lines against machinery that is already live-mutable.
3. **§3 file ordering** — 50 lines against a picker already built for it.
4. **§5 tracker state** — the largest single UI unlock (Trackers tab, plus four
   columns and §4) for one new data path.
5. **§6 recheck** — the most-missed *operation*, and much closer to existing code
   than its absence suggests.

Everything from §9 down is a different kind of project.
