/*
 * Identify a file from the first few KiB, so `peek` can answer "what is this?"
 * about a file nobody has downloaded.
 *
 * This is the point of peek and it has no analogue in any other torrent client:
 * rqbit fetches only the 16 KiB chunks covering a range, so the head of every
 * file in a 900-torrent session is readable for the cost of one chunk each.
 * A hex dump wastes that — the useful output is the format, and whatever the
 * header itself says about the contents.
 */

export interface Field {
  label: string
  value: string
}

export interface Sniffed {
  kind: string
  /** Structured facts pulled out of the header. */
  fields: Field[]
  /** Readable text, when the head is text or contains legible strings. */
  text?: string
}

const dec = (b: Uint8Array, enc = "utf-8") => {
  try {
    return new TextDecoder(enc, { fatal: false }).decode(b)
  } catch {
    return ""
  }
}

const ascii = (b: Uint8Array, from: number, len: number) =>
  String.fromCharCode(...b.subarray(from, from + len))

const startsWith = (b: Uint8Array, sig: number[], at = 0) =>
  sig.every((v, i) => b[at + i] === v)

function u32be(b: Uint8Array, at: number) {
  return ((b[at] << 24) | (b[at + 1] << 16) | (b[at + 2] << 8) | b[at + 3]) >>> 0
}
function u16le(b: Uint8Array, at: number) {
  return b[at] | (b[at + 1] << 8)
}

/** Printable-ratio test: is this head plausibly text rather than binary? */
function printableRatio(b: Uint8Array): number {
  if (b.length === 0) return 0
  let ok = 0
  for (const c of b) {
    if (c === 9 || c === 10 || c === 13 || (c >= 0x20 && c < 0x7f) || c >= 0xa0) ok++
  }
  return ok / b.length
}

/** Longest run of legible characters, used to surface titles out of binary headers. */
function strings(b: Uint8Array, min = 6, limit = 12): string[] {
  const out: string[] = []
  let cur: number[] = []
  for (const c of b) {
    if (c >= 0x20 && c < 0x7f) {
      cur.push(c)
    } else {
      if (cur.length >= min) out.push(String.fromCharCode(...cur))
      cur = []
      if (out.length >= limit) break
    }
  }
  if (cur.length >= min && out.length < limit) out.push(String.fromCharCode(...cur))
  return out
}

/** ZIP central/local headers: list the first entries without unpacking. */
function zipEntries(b: Uint8Array, max = 12): string[] {
  const names: string[] = []
  for (let i = 0; i + 30 < b.length && names.length < max; i++) {
    if (!startsWith(b, [0x50, 0x4b, 0x03, 0x04], i)) continue
    const nameLen = u16le(b, i + 26)
    if (nameLen === 0 || nameLen > 512 || i + 30 + nameLen > b.length) continue
    names.push(dec(b.subarray(i + 30, i + 30 + nameLen)))
    i += 29
  }
  return names
}

/** Matroska/WebML: read the DocType string out of the EBML header. */
function ebmlDocType(b: Uint8Array): string | null {
  // 0x4282 = DocType element id.
  for (let i = 0; i + 4 < Math.min(b.length, 256); i++) {
    if (b[i] === 0x42 && b[i + 1] === 0x82) {
      const len = b[i + 2] & 0x7f
      if (len > 0 && len < 16) return dec(b.subarray(i + 3, i + 3 + len)).replace(/\0/g, "")
    }
  }
  return null
}

export function sniff(bytes: Uint8Array, fileName: string): Sniffed {
  const b = bytes
  const f = (label: string, value: string): Field => ({ label, value })

  if (b.length === 0) return { kind: "empty", fields: [] }

  // --- containers and documents -------------------------------------------
  if (ascii(b, 0, 8) === "AT&TFORM") {
    const sub = ascii(b, 12, 4)
    return {
      kind: sub === "DJVM" ? "DjVu document (multi-page)" : "DjVu document",
      fields: [f("Form", sub), f("Declared size", `${u32be(b, 8)} bytes`)],
    }
  }
  if (ascii(b, 0, 5) === "%PDF-") {
    const head = dec(b.subarray(0, 4096))
    const title = /\/Title\s*\(([^)]{1,200})\)/.exec(head)?.[1]
    const producer = /\/Producer\s*\(([^)]{1,200})\)/.exec(head)?.[1]
    return {
      kind: `PDF document (${ascii(b, 5, 3)})`,
      fields: [
        ...(title ? [f("Title", title)] : []),
        ...(producer ? [f("Producer", producer)] : []),
      ],
      text: title ? undefined : strings(b.subarray(0, 2048)).slice(0, 6).join("\n"),
    }
  }
  if (startsWith(b, [0x50, 0x4b, 0x03, 0x04])) {
    const names = zipEntries(b)
    const epub = names.some((n) => n.startsWith("META-INF/") || n === "mimetype")
    const office = names.some((n) => n.startsWith("word/") || n.startsWith("xl/") || n.startsWith("ppt/"))
    return {
      kind: epub ? "EPUB / OCF container" : office ? "OOXML document" : "ZIP archive",
      fields: [f("Entries seen in head", String(names.length))],
      text: names.join("\n"),
    }
  }
  if (startsWith(b, [0x1a, 0x45, 0xdf, 0xa3])) {
    const doc = ebmlDocType(b)
    return {
      kind: doc === "webm" ? "WebM video" : "Matroska container",
      fields: [...(doc ? [f("DocType", doc)] : [])],
      text: strings(b.subarray(0, 4096), 8, 10).join("\n"),
    }
  }
  if (ascii(b, 4, 4) === "ftyp") {
    return {
      kind: "MP4 / ISO base media",
      fields: [f("Brand", ascii(b, 8, 4).trim())],
      text: strings(b.subarray(0, 4096), 8, 10).join("\n"),
    }
  }
  if (ascii(b, 0, 4) === "RIFF" && ascii(b, 8, 4) === "AVI ") {
    return { kind: "AVI video", fields: [] }
  }
  if (ascii(b, 0, 4) === "fLaC") return { kind: "FLAC audio", fields: [] }
  if (startsWith(b, [0x49, 0x44, 0x33])) return { kind: "MP3 audio (ID3)", fields: [] }
  if (ascii(b, 0, 4) === "OggS") return { kind: "Ogg container", fields: [] }
  if (startsWith(b, [0x52, 0x61, 0x72, 0x21])) return { kind: "RAR archive", fields: [] }
  if (startsWith(b, [0x37, 0x7a, 0xbc, 0xaf])) return { kind: "7-Zip archive", fields: [] }
  if (startsWith(b, [0x1f, 0x8b])) return { kind: "gzip stream", fields: [] }
  if (startsWith(b, [0xfd, 0x37, 0x7a, 0x58, 0x5a])) return { kind: "xz stream", fields: [] }
  if (startsWith(b, [0x28, 0xb5, 0x2f, 0xfd])) return { kind: "zstd stream", fields: [] }
  if (startsWith(b, [0x89, 0x50, 0x4e, 0x47])) return { kind: "PNG image", fields: [] }
  if (startsWith(b, [0xff, 0xd8, 0xff])) return { kind: "JPEG image", fields: [] }
  if (ascii(b, 0, 4) === "\x7fELF") return { kind: "ELF executable", fields: [] }
  if (ascii(b, 0, 15) === "SQLite format 3") return { kind: "SQLite database", fields: [] }
  if (ascii(b, 0, 5) === "{\\rtf") return { kind: "RTF document", fields: [] }
  if (startsWith(b, [0xd0, 0xcf, 0x11, 0xe0])) return { kind: "OLE2 compound file (legacy Office)", fields: [] }
  if (ascii(b, 0, 8) === "BDN\x00\x00\x00\x00\x00") return { kind: "BDN", fields: [] }

  // --- text ---------------------------------------------------------------
  const ratio = printableRatio(b.subarray(0, 1024))
  if (ratio > 0.9) {
    const utf8 = dec(b)
    // A lot of this library is Russian; cp1251 is the usual legacy encoding and
    // decodes to mojibake under UTF-8, so pick whichever looks less broken.
    const cp1251 = dec(b, "windows-1251")
    const bad = (s: string) => (s.match(/�/g) ?? []).length
    const text = bad(utf8) > bad(cp1251) ? cp1251 : utf8
    const looksSrt = /^\d+\s*\r?\n\d{2}:\d{2}:\d{2},\d{3}\s*-->/m.test(text)
    const looksJson = /^\s*[[{]/.test(text)
    const looksXml = /^\s*<\?xml|^\s*<[a-zA-Z]/.test(text)
    return {
      kind: looksSrt
        ? "SubRip subtitles"
        : looksJson
          ? "JSON text"
          : looksXml
            ? "XML / markup"
            : `Text (${bad(utf8) > bad(cp1251) ? "windows-1251" : "UTF-8"})`,
      fields: [],
      text,
    }
  }

  const ext = fileName.split(".").pop()?.toLowerCase() ?? ""
  const found = strings(b.subarray(0, 4096))
  return {
    kind: ext ? `Unrecognised (.${ext})` : "Unrecognised binary",
    fields: [f("Printable ratio", `${Math.round(ratio * 100)}%`)],
    text: found.length ? found.join("\n") : undefined,
  }
}

export function hexDump(bytes: Uint8Array, baseOffset: number, limit = 1024): string {
  const lines: string[] = []
  const end = Math.min(bytes.length, limit)
  for (let i = 0; i < end; i += 16) {
    const slice = bytes.subarray(i, Math.min(i + 16, end))
    const hex = Array.from(slice)
      .map((x) => x.toString(16).padStart(2, "0"))
      .join(" ")
      .padEnd(47, " ")
    const chars = Array.from(slice)
      .map((x) => (x >= 0x20 && x < 0x7f ? String.fromCharCode(x) : "."))
      .join("")
    lines.push(`${(baseOffset + i).toString(16).padStart(8, "0")}  ${hex}  |${chars}|`)
  }
  if (bytes.length > end) lines.push(`… ${bytes.length - end} more bytes not shown`)
  return lines.join("\n")
}
