/*
 * Tags in this session are not free-text labels. They are a composite record
 * written by tools, and every multi-tag torrent carries exactly three parts:
 *
 *     annas-dl              who added it        (owner label)
 *     aa:a8a78289cb86       what it serves      (Anna's Archive record md5)
 *     aa-used:1788547272    when it was used    (lease / GC marker, mutable)
 *
 *     torrent-mcp + rt:6495721 + on-demand      the same shape for RuTracker
 *
 * Two consequences the UI has to respect:
 *
 *   1. `POST /update_tags` REPLACES the whole set. Any edit that writes a set
 *      not derived from that torrent's own current tags silently destroys the
 *      identity and lease parts — which is how annas-dl finds its collection
 *      torrents again and how anything reaps them. Edits must therefore be
 *      applied as a DIFF per torrent, never as a shared set.
 *   2. `aa-used:<timestamp>` mints a new distinct tag on every use, so the tag
 *      list grows without bound. Grouping by namespace keeps the handful of
 *      real labels from drowning in timestamps.
 */

export interface ParsedTag {
  raw: string
  /** Namespace before the first colon, or null for a bare label. */
  namespace: string | null
  value: string
  /** How to show it: a value that can only be a unix timestamp renders as a date. */
  display: string
  /** True when `display` is a rendered date rather than the stored value. */
  looksLikeTimestamp?: boolean
}

/**
 * The namespace, shown as itself.
 *
 * There is deliberately no dictionary here. An earlier version mapped `aa` to
 * "Anna's Archive record" and `rt` to "RuTracker topic", which was this
 * session's vocabulary hardcoded into the client — for anyone else those tags
 * do not exist, and a namespace they DO use would have been rendered as raw
 * while three arbitrary ones got prose. The namespace a tool chose is already
 * the best name for it.
 */
export function namespaceLabel(ns: string | null): string {
  return ns === null ? "Labels" : ns
}

export function parseTag(raw: string): ParsedTag {
  const idx = raw.indexOf(":")
  if (idx === -1) return { raw, namespace: null, value: raw, display: raw }

  const namespace = raw.slice(0, idx)
  const value = raw.slice(idx + 1)

  // A property of the VALUE, not of any particular namespace: all digits, and
  // inside a range that could only be unix seconds (2001-09-09 to 2096-10-02).
  // A tracker id or a truncated hash falls outside it, so this needs no
  // knowledge of which tool wrote the tag. The raw value stays in `value` so a
  // caller can always show what was actually stored.
  if (/^\d+$/.test(value)) {
    const n = Number(value)
    if (n > 1_000_000_000 && n < 4_000_000_000) {
      return {
        raw,
        namespace,
        value,
        display: new Date(n * 1000).toLocaleDateString(),
        looksLikeTimestamp: true,
      }
    }
  }

  return { raw, namespace, value, display: value }
}

/** A tag a tool keys on. Removing one by hand breaks that tool. */
export function isMachineTag(raw: string): boolean {
  return raw.includes(":")
}

export interface TagGroup {
  namespace: string | null
  label: string
  tags: string[]
}

/** Bare labels first — they are the ones a person actually filters by. */
export function groupTags(tags: string[]): TagGroup[] {
  const byNs = new Map<string | null, string[]>()
  for (const tag of tags) {
    const { namespace } = parseTag(tag)
    const list = byNs.get(namespace)
    if (list) list.push(tag)
    else byNs.set(namespace, [tag])
  }

  const groups: TagGroup[] = []
  const bare = byNs.get(null)
  if (bare) {
    groups.push({ namespace: null, label: namespaceLabel(null), tags: bare.sort() })
    byNs.delete(null)
  }
  for (const [namespace, list] of [...byNs.entries()].sort((a, b) =>
    String(a[0]).localeCompare(String(b[0]))
  )) {
    groups.push({ namespace, label: namespaceLabel(namespace), tags: list.sort() })
  }
  return groups
}

/**
 * Apply an edit to one torrent as a diff against ITS OWN current tags.
 *
 * `added`/`removed` come from what the editor was opened with, so a tag the
 * dialog never showed (because only some of the selection had it) is left
 * exactly where it was.
 */
export function applyTagDiff(current: string[], added: string[], removed: string[]): string[] {
  const next = new Set(current)
  for (const tag of removed) next.delete(tag)
  for (const tag of added) next.add(tag)
  return [...next].sort()
}
