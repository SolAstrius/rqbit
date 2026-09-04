# `mkv_peek.py` — describe Matroska files without downloading them

A `.mkv` puts everything you need in order to decide whether you want it in the
**head** of the file: the Segment's SeekHead points at `Info` (duration, title,
muxing app) and `Tracks` (every video, audio and subtitle stream, with codec,
resolution, frame rate, channel count and language). That is a few tens of
kilobytes, at the front of a file that may be forty gigabytes.

`peek` was built for exactly this: it requests the individual 16 KiB chunks
covering the ranges you name and nothing else. So this script answers "what is
in this release?" for a torrent nobody has downloaded.

## Cost, measured

Three real releases, parsed end to end:

| file | size | read | peeks | share of file |
|---|---|---|---|---|
| Yano-kun S01E03 (AV1, 15 sub tracks, 12 fonts) | 148.6 MiB | 224 KiB | 14 | 0.147 % |
| Sparks of Tomorrow S01E04 (40 sub tracks) | 275.2 MiB | **16 KiB** | **1** | 0.006 % |
| Jaadugar S01E04 (AV1, 22 fonts) | 313.9 MiB | 384 KiB | 24 | 0.120 % |

The cost is set by the head's layout, not by the file's size — the same read on
a 40 GB remux is the same few hundred KB. Font attachments are what make it
vary: their names, MIME types and sizes are reported, but `FileData` is never
read; the windows that land on the next attachment's header are the whole
expense. Reading in 16 KiB windows — BitTorrent's own chunk, the finest unit a
peer can serve — cut the worst case from 1.4 MiB to 384 KiB.

## Correctness

Checked against ffmpeg on the same files: identical duration, track order,
codecs, resolution, frame rate, channel count and per-track language.

### The two language fields, and why it matters

Matroska has two: the legacy `Language` (0x22B59C), which is ISO 639-2 — a
language and nothing else — and `LanguageBCP47` (0x22B59D), which is RFC 5646
and also carries script and region. That difference is not cosmetic. In one
test file:

    legacy=spa  bcp47=es-419    'Spanish (Latin America)'
    legacy=spa  bcp47=es        'Spanish'
    legacy=chi  bcp47=zh-Hans   'Chinese (Simplified)'
    legacy=chi  bcp47=zh-Hant   'Chinese (Traditional)'

Four tracks, two legacy codes. A reader that only knows the legacy field cannot
tell them apart. A second file in the same set, muxed by Lavf, writes **only**
the legacy field — its two `spa` subtitle tracks are separated nowhere but the
human-readable track name (`Latin_America_CR` vs `CR`), which no selector can
act on. ffmpeg's own summary line prints `(spa)` for both.

The script reports the resolved tag and, when they disagree, the legacy one
beside it: `es-419 (legacy spa)`.

This is also where the first version was wrong. It assigned both elements to one
key, so whichever appeared later in the file won — and EBML does not fix child
order, so that was correct by luck, not by rule. Resolution is now by explicit
preference: BCP-47, else legacy, else Matroska's stated `eng` default, flagged
as undeclared.

## Running it

rqbit's API is not reachable with plain basic auth from outside — its
IngressRoute puts authentik in front and injects the credential — and its
NetworkPolicy admits only traefik, flood-adapter, rutracker-mcp and annas-dl on
3030. So use the wrapper, which pipes the script into a pod that is allowed:

```bash
./mkv-peek --all                    # every Matroska rqbit is holding
./mkv-peek --torrent 951067a9b40a   # one torrent
./mkv-peek --all --json > mkv.jsonl
```

Standalone, from anywhere that can reach rqbit directly:

```bash
RQBIT_URL=http://rqbit.media.svc.cluster.local:3030 \
RQBIT_AUTH=user:pass ./mkv_peek.py --all
```

## The caveat that matters

Peeked bytes are **unverified**. A partial piece cannot be checked against its
piece hash, so a hostile peer could serve a fabricated header. For "what is in
this file" that is an acceptable trade; for anything you are going to keep, it
is not — verify against a known digest, the way `annas-dl` checks the record's
md5.
