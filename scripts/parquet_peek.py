#!/usr/bin/env python3
"""Read Parquet footers out of torrents, without downloading the data.

Parquet is laid out for exactly this. The file ends with

    [ FileMetaData (Thrift compact) ][ 4-byte footer length LE ][ "PAR1" ]

and that footer carries the complete schema, the row count, and for every
column of every row group the codec, the value count, the byte sizes and —
usually — min/max statistics. So the last few tens of KB of a 60 MB shard tell
you what is in it, what its columns are called, and the range of values each
one covers. Nothing else needs to be fetched.

There is no pyarrow here on purpose: this gets piped into whichever pod is
allowed to reach rqbit, and that pod has a bare Python. The Thrift compact
reader below is the whole dependency list.

    ./parquet_peek.py --torrent f1bfcd756e7c --limit 3
    ./parquet_peek.py --torrent f1bfcd756e7c --limit 3 --stats
    ./parquet_peek.py --all --json

Environment: RQBIT_URL, RQBIT_AUTH ("user:pass").

Peeked bytes are UNVERIFIED — a partial piece cannot be checked against its
piece hash. Fine for reading a footer; not a substitute for downloading.
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import struct
import sys
import urllib.request

DEFAULT_URL = "http://rqbit.media.svc.cluster.local:3030"
WINDOW = 16 * 1024  # one BitTorrent chunk — the finest unit a peer can serve


# --------------------------------------------------------------------- rqbit --

class Rqbit:
    def __init__(self, base: str, auth: str = "", timeout: float = 60.0):
        self.base, self.timeout = base.rstrip("/"), timeout
        self._hdr = {"User-Agent": "parquet-peek"}
        if ":" in auth:
            self._hdr["Authorization"] = "Basic " + base64.b64encode(auth.encode()).decode()

    def _open(self, path, data=None, ctype=None):
        h = dict(self._hdr)
        if ctype:
            h["Content-Type"] = ctype
        req = urllib.request.Request(self.base + path, data=data, headers=h,
                                     method="POST" if data is not None else "GET")
        return urllib.request.urlopen(req, timeout=self.timeout)

    def get_json(self, path):
        with self._open(path) as r:
            return json.load(r)

    def peek(self, ih, file_id, offset, length, timeout_ms):
        body = json.dumps({"file_id": file_id, "ranges": [[offset, length]],
                           "timeout_ms": timeout_ms}).encode()
        with self._open(f"/torrents/{ih}/peek", body, "application/json") as r:
            return r.read()


class PeekReader:
    """Random access to one file in a torrent, in cached 16 KiB windows."""

    def __init__(self, rq, ih, file_id, size, timeout_ms):
        self.rq, self.ih, self.file_id, self.size = rq, ih, file_id, size
        self.timeout_ms = timeout_ms
        self._w: dict[int, bytes] = {}
        self.bytes_peeked = self.requests = 0

    def read(self, offset: int, length: int) -> bytes:
        if offset < 0 or offset >= self.size or length <= 0:
            return b""
        length = min(length, self.size - offset)
        out, pos = bytearray(), offset
        while pos < offset + length:
            wi = pos // WINDOW
            win = self._w.get(wi)
            if win is None:
                start = wi * WINDOW
                win = self.rq.peek(self.ih, self.file_id, start,
                                   min(WINDOW, self.size - start), self.timeout_ms)
                self._w[wi] = win
                self.bytes_peeked += len(win)
                self.requests += 1
            o = pos - wi * WINDOW
            take = min(len(win) - o, offset + length - pos)
            if take <= 0:
                break
            out += win[o:o + take]
            pos += take
        return bytes(out)


# ------------------------------------------------------------ thrift compact --

class Thrift:
    """Just enough of the Thrift compact protocol to walk a Parquet footer.

    Structs come back as {field_id: value}. Field ids, not names, because the
    names live in the Parquet spec and mapping them here would be a second
    place to get them wrong — the readers below name them at the point of use.
    """

    BOOL_TRUE, BOOL_FALSE, I8, I16, I32, I64 = 1, 2, 3, 4, 5, 6
    DOUBLE, BINARY, LIST, SET, MAP, STRUCT = 7, 8, 9, 10, 11, 12

    def __init__(self, buf: bytes):
        self.b, self.p = buf, 0

    def byte(self) -> int:
        v = self.b[self.p]
        self.p += 1
        return v

    def varint(self) -> int:
        out = shift = 0
        while True:
            c = self.byte()
            out |= (c & 0x7F) << shift
            if not c & 0x80:
                return out
            shift += 7

    def zigzag(self) -> int:
        n = self.varint()
        return (n >> 1) ^ -(n & 1)

    def binary(self) -> bytes:
        n = self.varint()
        v = self.b[self.p:self.p + n]
        self.p += n
        return v

    def value(self, ttype: int):
        if ttype == self.BOOL_TRUE:
            return True
        if ttype == self.BOOL_FALSE:
            return False
        if ttype == self.I8:
            return self.byte()
        if ttype in (self.I16, self.I32, self.I64):
            return self.zigzag()
        if ttype == self.DOUBLE:
            v = struct.unpack("<d", self.b[self.p:self.p + 8])[0]
            self.p += 8
            return v
        if ttype == self.BINARY:
            return self.binary()
        if ttype in (self.LIST, self.SET):
            return self.collection()
        if ttype == self.MAP:
            return self.mapping()
        if ttype == self.STRUCT:
            return self.struct()
        raise ValueError(f"unknown thrift type {ttype}")

    def collection(self):
        h = self.byte()
        size, etype = (h >> 4) & 0x0F, h & 0x0F
        if size == 15:
            size = self.varint()
        return [self.value(etype) for _ in range(size)]

    def mapping(self):
        size = self.varint()
        if size == 0:
            return {}
        h = self.byte()
        kt, vt = (h >> 4) & 0x0F, h & 0x0F
        out = {}
        for _ in range(size):
            k = self.value(kt)
            out[k if not isinstance(k, bytes) else k.decode("utf-8", "replace")] = self.value(vt)
        return out

    def struct(self) -> dict:
        out, last = {}, 0
        while True:
            h = self.byte()
            if h == 0:
                return out
            ttype = h & 0x0F
            delta = (h >> 4) & 0x0F
            fid = self.zigzag() if delta == 0 else last + delta
            last = fid
            out[fid] = self.value(ttype)


# ------------------------------------------------------------------- parquet --

PHYS = {0: "BOOLEAN", 1: "INT32", 2: "INT64", 3: "INT96", 4: "FLOAT",
        5: "DOUBLE", 6: "BYTE_ARRAY", 7: "FIXED_LEN_BYTE_ARRAY"}
CODEC = {0: "none", 1: "snappy", 2: "gzip", 3: "lzo", 4: "brotli", 5: "lz4",
         6: "zstd", 7: "lz4_raw"}
CONV = {0: "UTF8", 1: "MAP", 3: "LIST", 4: "ENUM", 5: "DECIMAL", 6: "DATE",
        7: "TIME_MILLIS", 8: "TIME_MICROS", 9: "TIMESTAMP_MILLIS",
        10: "TIMESTAMP_MICROS", 15: "JSON", 16: "BSON", 21: "INTERVAL"}
REP = {0: "required", 1: "optional", 2: "repeated"}


def read_footer(r: PeekReader) -> tuple[dict, int]:
    """Parse the FileMetaData at the end of a Parquet file."""
    tail = r.read(r.size - 8, 8)
    if len(tail) != 8 or tail[4:] != b"PAR1":
        raise ValueError(f"not Parquet: tail magic is {tail[4:]!r}, not b'PAR1'")
    flen = struct.unpack("<I", tail[:4])[0]
    start = r.size - 8 - flen
    if start < 4:
        raise ValueError(f"footer length {flen} does not fit in {r.size} bytes")
    return Thrift(r.read(start, flen)).struct(), flen


def decode_stat(raw, phys: str):
    """Statistics min/max come back as raw bytes; give them back their type."""
    if raw is None:
        return None
    if not isinstance(raw, bytes):
        return raw
    try:
        if phys == "INT32" and len(raw) == 4:
            return struct.unpack("<i", raw)[0]
        if phys == "INT64" and len(raw) == 8:
            return struct.unpack("<q", raw)[0]
        if phys == "DOUBLE" and len(raw) == 8:
            return struct.unpack("<d", raw)[0]
        if phys == "FLOAT" and len(raw) == 4:
            return struct.unpack("<f", raw)[0]
        if phys == "BOOLEAN" and len(raw) == 1:
            return bool(raw[0])
        s = raw.decode("utf-8")
        # str.isprintable() is False for '\n' and '\t', so a perfectly readable
        # XML or CSV statistic was coming back as hex. Only genuine control
        # characters should disqualify a string.
        if all(c.isprintable() or c in "\t\n\r" for c in s):
            return " ".join(s.split())
        return raw.hex()[:32]
    except Exception:  # noqa: BLE001 — a stat we cannot read is not an error
        return raw.hex()[:32]


def describe(meta: dict) -> dict:
    """Turn the raw FileMetaData struct into something worth printing."""
    out: dict = {"version": meta.get(1), "num_rows": meta.get(3),
                 "created_by": (meta.get(6) or b"").decode("utf-8", "replace") or None,
                 "columns": [], "row_groups": 0, "key_value_metadata": {}}

    # Field 2 is the schema, depth-first, root first. Leaves are the columns.
    schema = meta.get(2) or []
    leaves: dict[str, dict] = {}
    for el in schema[1:]:
        name = (el.get(4) or b"").decode("utf-8", "replace")
        if el.get(5):  # num_children — a group, not a column
            continue
        leaves[name] = {
            "name": name,
            "physical": PHYS.get(el.get(1), str(el.get(1))),
            "repetition": REP.get(el.get(3), str(el.get(3))),
            "converted": CONV.get(el.get(6)) if el.get(6) is not None else None,
        }

    for kv in meta.get(5) or []:
        k = (kv.get(1) or b"").decode("utf-8", "replace")
        v = (kv.get(2) or b"").decode("utf-8", "replace")
        out["key_value_metadata"][k] = v[:400]

    # Fold every row group's column chunks together: sizes add up, statistics
    # take the widest min and max seen.
    agg: dict[str, dict] = {}
    row_groups = meta.get(4) or []
    out["row_groups"] = len(row_groups)
    out["row_group_rows"] = [rg.get(3) for rg in row_groups]
    for rg in row_groups:
        for cc in rg.get(1) or []:
            cm = cc.get(3) or {}
            path = ".".join(p.decode("utf-8", "replace") if isinstance(p, bytes) else str(p)
                            for p in (cm.get(3) or []))
            phys = PHYS.get(cm.get(1), str(cm.get(1)))
            a = agg.setdefault(path, {
                "name": path, "physical": phys,
                "codec": CODEC.get(cm.get(4), str(cm.get(4))),
                "values": 0, "compressed": 0, "uncompressed": 0,
                "nulls": 0, "min": None, "max": None, "has_stats": False,
            })
            a["values"] += cm.get(5) or 0
            a["uncompressed"] += cm.get(6) or 0
            a["compressed"] += cm.get(7) or 0
            st = cm.get(12)
            if st:
                a["has_stats"] = True
                a["nulls"] += st.get(3) or 0
                lo = decode_stat(st.get(6, st.get(2)), phys)  # min_value, else min
                hi = decode_stat(st.get(5, st.get(1)), phys)  # max_value, else max
                for key, val in (("min", lo), ("max", hi)):
                    cur = a[key]
                    if val is None:
                        continue
                    if cur is None:
                        a[key] = val
                    else:
                        try:
                            a[key] = min(cur, val) if key == "min" else max(cur, val)
                        except TypeError:
                            pass

    for path, a in agg.items():
        leaf = leaves.get(path.split(".")[-1]) or leaves.get(path) or {}
        a["repetition"] = leaf.get("repetition")
        a["converted"] = leaf.get("converted")
        out["columns"].append(a)
    return out


# -------------------------------------------------------------------- report --

def human(n):
    for u in ("B", "KiB", "MiB", "GiB", "TiB"):
        if abs(n) < 1024 or u == "TiB":
            return f"{n:.0f} {u}" if u == "B" else f"{n:.1f} {u}"
        n /= 1024


def clip(v, n=34):
    s = "—" if v is None else str(v)
    return s if len(s) <= n else s[:n - 1] + "…"


def render(rec, show_stats: bool) -> str:
    L = [f"{rec['file']}  [{human(rec['size'])}]",
         f"  torrent {rec['info_hash'][:12]}  file #{rec['file_id']}"]
    if rec.get("error"):
        L.append(f"  ERROR  {rec['error']}")
        return "\n".join(L)
    p = rec["parquet"]
    L.append(f"  {p['num_rows']:,} rows in {p['row_groups']} row groups, "
             f"{len(p['columns'])} columns  (footer {human(rec['footer_bytes'])})")
    if p.get("created_by"):
        L.append(f"  written by {p['created_by']}")
    for k, v in (p.get("key_value_metadata") or {}).items():
        if k != "ARROW:schema":
            L.append(f"  {k}: {clip(v, 90)}")
    hdr = f"  {'column':<26} {'type':<13} {'codec':<7} {'compressed':>10}"
    if show_stats:
        hdr += f"  {'min':<34} {'max':<34}"
    L.append(hdr)
    for c in sorted(p["columns"], key=lambda x: -x["compressed"]):
        t = c["physical"] + (f"/{c['converted']}" if c.get("converted") else "")
        line = (f"  {clip(c['name'], 26):<26} {clip(t, 13):<13} {c['codec']:<7} "
                f"{human(c['compressed']):>10}")
        if show_stats:
            line += (f"  {clip(c['min']):<34} {clip(c['max']):<34}"
                     if c["has_stats"] else f"  {'(no statistics)':<34}")
        L.append(line)
    pct = 100 * rec["bytes_peeked"] / rec["size"] if rec["size"] else 0
    L.append(f"  read {human(rec['bytes_peeked'])} in {rec['requests']} peeks "
             f"— {pct:.4f}% of the file")
    return "\n".join(L)


# ---------------------------------------------------------------------- main --

def collect(rq, only):
    for t in rq.get_json("/torrents").get("torrents", []):
        ih = t.get("info_hash")
        if not ih:
            continue
        if only and not (ih.lower().startswith(only.lower()) or str(t.get("id")) == only):
            continue
        for i, f in enumerate(rq.get_json(f"/torrents/{ih}").get("files") or []):
            name = str(f.get("name") or "")
            if name.lower().endswith(".parquet") and (f.get("length") or 0) > 12:
                yield ih, i, name, int(f["length"])


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--all", action="store_true")
    g.add_argument("--torrent")
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--stats", action="store_true", help="show per-column min/max")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--peek-timeout", type=float, default=60.0)
    ap.add_argument("--url", default=os.environ.get("RQBIT_URL", DEFAULT_URL))
    ap.add_argument("--auth", default=os.environ.get("RQBIT_AUTH", ""))
    a = ap.parse_args()

    rq = Rqbit(a.url, a.auth)
    tmo = int(a.peek_timeout * 1000)
    n = ok = 0
    peeked = sized = 0
    for ih, fid, name, size in collect(rq, a.torrent):
        r = PeekReader(rq, ih, fid, size, tmo)
        rec = {"info_hash": ih, "file_id": fid, "file": name, "size": size}
        try:
            meta, flen = read_footer(r)
            rec["parquet"] = describe(meta)
            rec["footer_bytes"] = flen
            ok += 1
        except Exception as exc:  # noqa: BLE001 — one bad shard must not stop the sweep
            rec["error"] = f"{type(exc).__name__}: {exc}"
        rec["bytes_peeked"], rec["requests"] = r.bytes_peeked, r.requests
        peeked += r.bytes_peeked
        sized += size
        print(json.dumps(rec, ensure_ascii=False, default=str) if a.json
              else render(rec, a.stats) + "\n", flush=True)
        n += 1
        if a.limit and n >= a.limit:
            break
    if not a.json:
        print(f"— {ok}/{n} footers read; {human(peeked)} of {human(sized)} "
              f"({100 * peeked / sized if sized else 0:.5f}%)", file=sys.stderr)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
