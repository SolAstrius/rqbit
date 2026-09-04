#!/usr/bin/env python3
"""Report what is inside Matroska files in rqbit — without downloading them.

A .mkv keeps everything you actually want to know before committing to a
download in its HEAD: the Segment's SeekHead points at Info (duration, title,
muxer) and Tracks (every video/audio/subtitle stream, with codec, resolution,
channel count and language). All of it is a few tens of KB, at the front of a
file that may be forty gigabytes.

So this reads it with rqbit's `peek`: the chunks covering the ranges it asks
for, and nothing else. A typical answer costs one or two 64 KiB reads. The
script reports that cost per file, because that is the whole point.

    ./mkv_peek.py --all                 every .mkv rqbit is holding
    ./mkv_peek.py --torrent <hash|id>   one torrent
    ./mkv_peek.py --all --json          machine-readable

Environment:
    RQBIT_URL    default http://rqbit.media.svc.cluster.local:3030
    RQBIT_AUTH   "user:pass" for rqbit's HTTP basic auth

Peeked bytes are UNVERIFIED — a partial piece cannot be checked against its
piece hash. That is fine for reading a header and deciding what a file is; it
is not a substitute for downloading one.
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import struct
import sys
import urllib.error
import urllib.request

DEFAULT_URL = "http://rqbit.media.svc.cluster.local:3030"
WINDOW = 16 * 1024
"""Read granularity, matched to BitTorrent's own 16 KiB chunk — the finest unit
a peer can serve, and therefore the finest unit a peek can cost.

Bigger windows mean fewer HTTP round trips but more bytes, and the bytes are
what matter here: a Matroska head is a scatter of tiny elements, and font
attachments sit between them. At 64 KiB a file with 22 fonts cost 1.4 MiB;
at 16 KiB the same file costs a quarter of that, because each window that
lands on an attachment header no longer drags in 48 KiB of Arial."""

VIDEO_EXT = (".mkv", ".mka", ".mks", ".webm")


# --------------------------------------------------------------------- rqbit --

class Rqbit:
    def __init__(self, base: str, auth: str = "", timeout: float = 60.0):
        self.base = base.rstrip("/")
        self.timeout = timeout
        self._hdr = {"User-Agent": "mkv-peek"}
        if ":" in auth:
            self._hdr["Authorization"] = "Basic " + base64.b64encode(auth.encode()).decode()

    def _req(self, path: str, data: bytes | None = None, ctype: str | None = None):
        h = dict(self._hdr)
        if ctype:
            h["Content-Type"] = ctype
        req = urllib.request.Request(self.base + path, data=data, headers=h,
                                     method="POST" if data is not None else "GET")
        return urllib.request.urlopen(req, timeout=self.timeout)

    def get_json(self, path: str):
        with self._req(path) as r:
            return json.load(r)

    def peek(self, ih: str, file_id: int, offset: int, length: int, timeout_ms: int):
        body = json.dumps({"file_id": file_id, "ranges": [[offset, length]],
                           "timeout_ms": timeout_ms}).encode()
        with self._req(f"/torrents/{ih}/peek", body, "application/json") as r:
            return r.read()


class PeekReader:
    """Random access to one file in a torrent, served in cached 64 KiB windows."""

    def __init__(self, rq: Rqbit, ih: str, file_id: int, size: int, timeout_ms: int):
        self.rq, self.ih, self.file_id, self.size = rq, ih, file_id, size
        self.timeout_ms = timeout_ms
        self._windows: dict[int, bytes] = {}
        self.bytes_peeked = 0
        self.requests = 0

    def read(self, offset: int, length: int) -> bytes:
        if offset >= self.size or length <= 0:
            return b""
        length = min(length, self.size - offset)
        out = bytearray()
        pos = offset
        while pos < offset + length:
            widx = pos // WINDOW
            win = self._windows.get(widx)
            if win is None:
                start = widx * WINDOW
                want = min(WINDOW, self.size - start)
                win = self.rq.peek(self.ih, self.file_id, start, want, self.timeout_ms)
                self._windows[widx] = win
                self.bytes_peeked += len(win)
                self.requests += 1
            off_in = pos - widx * WINDOW
            take = min(len(win) - off_in, offset + length - pos)
            if take <= 0:
                break
            out += win[off_in:off_in + take]
            pos += take
        return bytes(out)


# ---------------------------------------------------------------------- EBML --

class Ebml:
    """Just enough EBML to walk a Matroska head over a sparse reader."""

    def __init__(self, r: PeekReader):
        self.r = r

    def vint(self, pos: int, keep_marker: bool) -> tuple[int, int]:
        """Read an EBML variable-length integer. IDs keep their marker bits
        (that is what makes 0x1A45DFA3 the canonical spelling); sizes strip
        them. Returns (value, bytes consumed)."""
        b0 = self.r.read(pos, 1)
        if not b0:
            raise EOFError(f"read past end at {pos}")
        first = b0[0]
        if first == 0:
            raise ValueError(f"invalid vint length marker at {pos}")
        n = 1
        mask = 0x80
        while not (first & mask):
            mask >>= 1
            n += 1
        raw = self.r.read(pos, n)
        val = int.from_bytes(raw, "big")
        if not keep_marker:
            val &= (1 << (7 * n)) - 1
            if val == (1 << (7 * n)) - 1:
                return -1, n  # "unknown size"
        return val, n

    def element(self, pos: int) -> tuple[int, int, int, int]:
        """(id, size, header_len, data_offset) of the element at `pos`."""
        eid, n1 = self.vint(pos, keep_marker=True)
        size, n2 = self.vint(pos + n1, keep_marker=False)
        return eid, size, n1 + n2, pos + n1 + n2

    def children(self, data_off: int, size: int, limit: int = 4096):
        """Iterate direct children of a master element."""
        end = self.r.size if size < 0 else min(data_off + size, self.r.size)
        pos = data_off
        seen = 0
        while pos < end and seen < limit:
            try:
                eid, esize, hlen, doff = self.element(pos)
            except (EOFError, ValueError):
                return
            yield eid, esize, doff
            if esize < 0:
                return
            pos = doff + esize
            seen += 1

    def uint(self, off, size):
        return int.from_bytes(self.r.read(off, size), "big") if size else 0

    def sint(self, off, size):
        return int.from_bytes(self.r.read(off, size), "big", signed=True) if size else 0

    def flt(self, off, size):
        b = self.r.read(off, size)
        if size == 4:
            return struct.unpack(">f", b)[0]
        if size == 8:
            return struct.unpack(">d", b)[0]
        return 0.0

    def utf8(self, off, size):
        return self.r.read(off, size).split(b"\x00")[0].decode("utf-8", "replace")


# element ids
EBML_HEAD, SEGMENT = 0x1A45DFA3, 0x18538067
SEEKHEAD, INFO, TRACKS, CUES = 0x114D9B74, 0x1549A966, 0x1654AE6B, 0x1C53BB6B
CHAPTERS, TAGS, ATTACHMENTS, CLUSTER = 0x1043A770, 0x1254C367, 0x1941A469, 0x1F43B675
SEEK, SEEK_ID, SEEK_POS = 0x4DBB, 0x53AB, 0x53AC
TIMECODE_SCALE, DURATION, TITLE = 0x2AD7B1, 0x4489, 0x7BA9
MUXING_APP, WRITING_APP, DATE_UTC = 0x4D80, 0x5741, 0x4461
TRACK_ENTRY = 0xAE
T_NUMBER, T_TYPE, T_CODEC, T_NAME = 0xD7, 0x83, 0x86, 0x536E
T_LANG, T_LANG_BCP47, T_DEFAULT, T_FORCED = 0x22B59C, 0x22B59D, 0x88, 0x55AA
T_DEFAULT_DURATION, T_CODEC_NAME = 0x23E383, 0x258688
VIDEO, AUDIO = 0xE0, 0xE1
V_W, V_H, V_DW, V_DH, V_DU = 0xB0, 0xBA, 0x54B0, 0x54BA, 0x54B2
DISPLAY_UNIT = {0: "pixels", 1: "centimeters", 2: "inches", 3: "aspect", 4: "unknown"}
A_RATE, A_CHANNELS, A_BITS = 0xB5, 0x9F, 0x6264
ATTACHED_FILE, F_NAME, F_MIME, F_DATA = 0x61A7, 0x466E, 0x4660, 0x465C

TRACK_TYPES = {1: "video", 2: "audio", 3: "complex", 0x10: "logo",
               0x11: "subtitle", 0x12: "buttons", 0x20: "control"}


def parse_mkv(reader: PeekReader) -> dict:
    """Walk the head of a Matroska file and describe it."""
    e = Ebml(reader)
    out: dict = {"tracks": [], "attachments": [], "warnings": []}

    eid, size, _, doff = e.element(0)
    if eid != EBML_HEAD:
        raise ValueError(f"not Matroska: first element is 0x{eid:X}, not EBML")
    for cid, csize, coff in e.children(doff, size):
        if cid == 0x4282:  # DocType
            out["doctype"] = e.utf8(coff, csize)

    seg_id, seg_size, _, seg_data = e.element(doff + size)
    if seg_id != SEGMENT:
        raise ValueError(f"expected Segment, got 0x{seg_id:X}")
    out["segment_start"] = seg_data
    out["segment_size"] = seg_size

    # Where the interesting elements are. The SeekHead names them; without one
    # (or with a partial one) fall back to walking the Segment's own children,
    # which costs nothing extra because Info and Tracks sit at the front anyway.
    positions: dict[int, int] = {}
    for cid, csize, coff in e.children(seg_data, seg_size, limit=64):
        if cid == SEEKHEAD:
            for sid, ssize, soff in e.children(coff, csize, limit=64):
                if sid != SEEK:
                    continue
                tid = tpos = None
                for k, ksize, koff in e.children(soff, ssize, limit=8):
                    if k == SEEK_ID:
                        tid = int.from_bytes(reader.read(koff, ksize), "big")
                    elif k == SEEK_POS:
                        tpos = e.uint(koff, ksize)
                if tid is not None and tpos is not None:
                    positions.setdefault(tid, seg_data + tpos)
        elif cid in (INFO, TRACKS, ATTACHMENTS, CHAPTERS, TAGS, CUES):
            positions.setdefault(cid, coff - 0)  # data offset; re-read below
            positions[cid] = coff
            out.setdefault("_inline", set()).add(cid)
        if cid == CLUSTER:
            break  # past the head; everything useful is behind us

    def at(target_id: int):
        """(data_offset, size) for a top-level Segment child, or None."""
        pos = positions.get(target_id)
        if pos is None:
            return None
        if target_id in out.get("_inline", set()):
            # already a data offset from the inline walk; recover its size
            for cid, csize, coff in e.children(seg_data, seg_size, limit=64):
                if coff == pos and cid == target_id:
                    return coff, csize
            return None
        eid2, size2, _, doff2 = e.element(pos)
        if eid2 != target_id:
            return None
        return doff2, size2

    info = at(INFO)
    if info:
        ioff, isize = info
        scale = 1_000_000
        for cid, csize, coff in e.children(ioff, isize, limit=64):
            if cid == TIMECODE_SCALE:
                scale = e.uint(coff, csize) or scale
            elif cid == DURATION:
                out["_duration_raw"] = e.flt(coff, csize)
            elif cid == TITLE:
                out["title"] = e.utf8(coff, csize)
            elif cid == MUXING_APP:
                out["muxing_app"] = e.utf8(coff, csize)
            elif cid == WRITING_APP:
                out["writing_app"] = e.utf8(coff, csize)
            elif cid == DATE_UTC:
                out["date_utc_ns_since_2001"] = e.sint(coff, csize)
        out["timecode_scale"] = scale
        if "_duration_raw" in out:
            out["duration_s"] = round(out.pop("_duration_raw") * scale / 1e9, 1)
    else:
        out["warnings"].append("no Info element found in the head")

    tracks = at(TRACKS)
    if tracks:
        toff, tsize = tracks
        for cid, csize, coff in e.children(toff, tsize, limit=128):
            if cid != TRACK_ENTRY:
                continue
            t: dict = {}
            for k, ksize, koff in e.children(coff, csize, limit=64):
                if k == T_NUMBER:
                    t["number"] = e.uint(koff, ksize)
                elif k == T_TYPE:
                    t["type"] = TRACK_TYPES.get(e.uint(koff, ksize), str(e.uint(koff, ksize)))
                elif k == T_CODEC:
                    t["codec"] = e.utf8(koff, ksize)
                elif k == T_CODEC_NAME:
                    t["codec_name"] = e.utf8(koff, ksize)
                elif k == T_NAME:
                    t["name"] = e.utf8(koff, ksize)
                elif k == T_LANG:
                    t["language_legacy"] = e.utf8(koff, ksize)
                elif k == T_LANG_BCP47:
                    t["language_ietf"] = e.utf8(koff, ksize)
                elif k == T_DEFAULT:
                    t["default"] = bool(e.uint(koff, ksize))
                elif k == T_FORCED:
                    t["forced"] = bool(e.uint(koff, ksize))
                elif k == T_DEFAULT_DURATION:
                    ns = e.uint(koff, ksize)
                    if ns:
                        t["fps"] = round(1e9 / ns, 3)
                elif k == VIDEO:
                    for vk, vsz, voff in e.children(koff, ksize, limit=32):
                        if vk == V_W:
                            t["width"] = e.uint(voff, vsz)
                        elif vk == V_H:
                            t["height"] = e.uint(voff, vsz)
                        elif vk == V_DW:
                            t["display_width"] = e.uint(voff, vsz)
                        elif vk == V_DH:
                            t["display_height"] = e.uint(voff, vsz)
                        elif vk == V_DU:
                            # DisplayUnit says what DisplayWidth/Height MEAN.
                            # The default is pixels, but 3 means the pair is an
                            # aspect RATIO — one file in the sweep declares
                            # 1440x1080 with display 16x9, which reads as an
                            # absurd 16-pixel-wide video until you read this.
                            t["display_unit"] = DISPLAY_UNIT.get(
                                e.uint(voff, vsz), str(e.uint(voff, vsz)))
                elif k == AUDIO:
                    for ak, asz, aoff in e.children(koff, ksize, limit=32):
                        if ak == A_RATE:
                            t["sample_rate"] = round(e.flt(aoff, asz))
                        elif ak == A_CHANNELS:
                            t["channels"] = e.uint(aoff, asz)
                        elif ak == A_BITS:
                            t["bit_depth"] = e.uint(aoff, asz)
            # Resolve the two language fields by PREFERENCE, not by the order
            # they happened to appear in. Matroska's legacy Language (0x22B59C)
            # is ISO 639-2: a language and nothing else. LanguageBCP47
            # (0x22B59D) is RFC 5646, which also carries script and region —
            # and that is not cosmetic. In one of the test files two subtitle
            # tracks are both `spa` and two more are both `chi`; only the BCP-47
            # field says which is es-419 vs es, and zh-Hans vs zh-Hant. A muxer
            # that writes only the legacy field pushes that distinction into the
            # human-readable track name, where nothing can act on it.
            #
            # EBML does not fix child order, so an earlier version of this that
            # assigned both fields to one key was correct only by luck: a file
            # writing LanguageBCP47 first would have had it clobbered.
            if t.get("language_ietf"):
                t["language"] = t["language_ietf"]
            elif t.get("language_legacy"):
                t["language"] = t["language_legacy"]
            else:
                # Matroska's stated default when neither element is present.
                t["language"] = "eng"
                t["language_defaulted"] = True
            out["tracks"].append(t)
    else:
        out["warnings"].append("no Tracks element found in the head")

    att = at(ATTACHMENTS)
    if att:
        aoff, asize = att
        for cid, csize, coff in e.children(aoff, asize, limit=512):
            if cid != ATTACHED_FILE:
                continue
            a: dict = {}
            for k, ksize, koff in e.children(coff, csize, limit=16):
                if k == F_NAME:
                    a["name"] = e.utf8(koff, ksize)
                elif k == F_MIME:
                    a["mime"] = e.utf8(koff, ksize)
                elif k == F_DATA:
                    a["size"] = ksize  # the bytes themselves are never read
            out["attachments"].append(a)

    out["has_cues"] = CUES in positions
    out["has_chapters"] = CHAPTERS in positions
    out.pop("_inline", None)
    return out


# -------------------------------------------------------------------- report --

def human(n: float) -> str:
    for unit in ("B", "KiB", "MiB", "GiB", "TiB"):
        if abs(n) < 1024 or unit == "TiB":
            return f"{n:.0f} {unit}" if unit == "B" else f"{n:.1f} {unit}"
        n /= 1024
    return ""


def hms(sec: float | None) -> str:
    if not sec:
        return "?"
    s = int(sec)
    return f"{s // 3600}:{s % 3600 // 60:02d}:{s % 60:02d}"


def render(rec: dict) -> str:
    lines = []
    m = rec.get("mkv") or {}
    head = f"{rec['file']}  [{human(rec['size'])}]"
    lines.append(head)
    lines.append(f"  torrent {rec['info_hash'][:12]}  file #{rec['file_id']}")
    if rec.get("error"):
        lines.append(f"  ERROR  {rec['error']}")
        return "\n".join(lines)
    bits = [f"{m.get('doctype', '?')}", hms(m.get('duration_s'))]
    if m.get("title"):
        bits.append(repr(m["title"]))
    lines.append("  " + "  ".join(bits))
    if m.get("writing_app") or m.get("muxing_app"):
        lines.append(f"  muxed by {m.get('writing_app') or m.get('muxing_app')}")
    for t in m.get("tracks", []):
        flags = "".join(c for c, on in (("D", t.get("default")), ("F", t.get("forced"))) if on)
        tag = f"  [{t.get('type', '?')[:3]}] #{t.get('number', '?')} {t.get('language', 'und')}"
        det = [t.get("codec", "?")]
        if t.get("width"):
            det.append(f"{t['width']}x{t['height']}")
        if t.get("fps"):
            det.append(f"{t['fps']}fps")
        if t.get("channels"):
            det.append(f"{t['channels']}ch")
        if t.get("sample_rate"):
            det.append(f"{t['sample_rate']}Hz")
        if t.get("language_ietf") and t.get("language_legacy") and \
                t["language_ietf"].split("-")[0] != t["language_legacy"]:
            det.append(f"(legacy {t['language_legacy']})")
        if t.get("language_defaulted"):
            det.append("(undeclared)")
        if t.get("name"):
            det.append(repr(t["name"]))
        if flags:
            det.append(flags)
        lines.append(f"{tag:<28} {' '.join(det)}")
    if m.get("attachments"):
        total = sum(a.get("size", 0) for a in m["attachments"])
        lines.append(f"  [att] {len(m['attachments'])} attachments, {human(total)} "
                     f"(not read): {', '.join(a.get('name', '?') for a in m['attachments'][:3])}"
                     f"{' …' if len(m['attachments']) > 3 else ''}")
    for w in m.get("warnings", []):
        lines.append(f"  ! {w}")
    pct = 100 * rec["bytes_peeked"] / rec["size"] if rec["size"] else 0
    lines.append(f"  read {human(rec['bytes_peeked'])} in {rec['requests']} peeks "
                 f"— {pct:.4f}% of the file")
    return "\n".join(lines)


# ---------------------------------------------------------------------- main --

def collect(rq: Rqbit, only: str | None):
    torrents = rq.get_json("/torrents").get("torrents", [])
    if only:
        low = only.lower()
        torrents = [t for t in torrents
                    if str(t.get("info_hash", "")).lower().startswith(low)
                    or str(t.get("id")) == only]
    for t in torrents:
        ih = t.get("info_hash")
        if not ih:
            continue
        try:
            files = rq.get_json(f"/torrents/{ih}").get("files") or []
        except urllib.error.HTTPError:
            continue
        for i, f in enumerate(files):
            name = str(f.get("name") or "")
            if name.lower().endswith(VIDEO_EXT) and (f.get("length") or 0) > 1024:
                yield ih, t.get("name") or "", i, name, int(f["length"])


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--all", action="store_true", help="every Matroska file rqbit holds")
    g.add_argument("--torrent", help="infohash prefix or rqbit id")
    ap.add_argument("--limit", type=int, default=0, help="stop after N files")
    ap.add_argument("--json", action="store_true", help="emit JSON records")
    ap.add_argument("--peek-timeout", type=float, default=45.0,
                    help="seconds rqbit may wait for the chunks of one read")
    ap.add_argument("--url", default=os.environ.get("RQBIT_URL", DEFAULT_URL))
    ap.add_argument("--auth", default=os.environ.get("RQBIT_AUTH", ""))
    args = ap.parse_args()

    rq = Rqbit(args.url, args.auth)
    tmo = int(args.peek_timeout * 1000)
    n = ok = 0
    total_peeked = total_size = 0

    for ih, tname, fid, name, size in collect(rq, args.torrent):
        reader = PeekReader(rq, ih, fid, size, tmo)
        rec = {"info_hash": ih, "torrent": tname, "file_id": fid,
               "file": name, "size": size}
        try:
            rec["mkv"] = parse_mkv(reader)
            ok += 1
        except Exception as exc:  # noqa: BLE001 — one bad file must not stop the sweep
            rec["error"] = f"{type(exc).__name__}: {exc}"
        rec["bytes_peeked"] = reader.bytes_peeked
        rec["requests"] = reader.requests
        total_peeked += reader.bytes_peeked
        total_size += size
        print(json.dumps(rec, ensure_ascii=False) if args.json else render(rec) + "\n",
              flush=True)
        n += 1
        if args.limit and n >= args.limit:
            break

    if not args.json:
        print(f"— {ok}/{n} files described; read {human(total_peeked)} "
              f"of {human(total_size)} "
              f"({100 * total_peeked / total_size if total_size else 0:.5f}%)",
              file=sys.stderr)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
