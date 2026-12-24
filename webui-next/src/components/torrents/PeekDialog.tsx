/*
 * Inspect a file inside a torrent that may not be downloaded at all.
 *
 * rqbit's `peek` fetches only the 16 KiB chunks covering a byte range, so the
 * head of any file is one chunk away whatever the torrent's progress is. The
 * useful thing to do with that is answer "what IS this file" — format, and
 * whatever its header says — not to make someone type an offset and read hex.
 * The raw bytes are still one click away for when that is the actual question.
 *
 * Dialog chrome, field rhythm and tab strip follow qui (GPL-2.0-or-later).
 */

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { ScrollArea } from "@/components/ui/scroll-area"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { api } from "@/lib/api"
import { hexDump, sniff, type Sniffed } from "@/lib/sniff"
import type { PeekResult, TorrentFile } from "@/lib/types"
import { cn, formatBytes } from "@/lib/utils"
import { useQuery } from "@tanstack/react-query"
import { AlertTriangle, Check, Loader2, ShieldQuestion } from "lucide-react"
import { useEffect, useMemo, useState } from "react"

/** One chunk's worth. Enough for every header this knows how to read. */
const HEAD_BYTES = 16384

interface Props {
  torrentId: number | string | null
  torrentName: string
  onClose: () => void
}

export function PeekDialog({ torrentId, torrentName, onClose }: Props) {
  const open = torrentId !== null
  const [fileId, setFileId] = useState<string>("")
  const [offset, setOffset] = useState("0")
  const [length, setLength] = useState(String(HEAD_BYTES))
  const [result, setResult] = useState<PeekResult | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const { data: details, isLoading: loadingFiles } = useQuery({
    queryKey: ["torrent-details", torrentId],
    queryFn: () => api.torrentDetails(torrentId!),
    enabled: open,
  })

  const files: TorrentFile[] = useMemo(() => details?.files ?? [], [details])
  const file = files[Number(fileId)] as TorrentFile | undefined

  const [tail, setTail] = useState<Uint8Array | null>(null)

  const read = async (id: number, at: number, len: number) => {
    if (torrentId === null) return
    setBusy(true)
    setError(null)
    setTail(null)
    try {
      setResult(await api.peek(torrentId, id, [{ offset: at, len }], 30_000))
    } catch (e) {
      setError((e as Error).message)
      setResult(null)
    } finally {
      setBusy(false)
    }
  }

  /**
   * Head and tail in ONE request. `peek` takes a list of ranges and returns them
   * concatenated, so a file's opening bytes and its trailing index — where AVI
   * and some Matroska files keep theirs — cost a single round trip and two
   * 16 KiB chunks, whatever the file's size in between.
   */
  const readHeadAndTail = async (id: number, fileLength: number) => {
    if (torrentId === null) return
    setBusy(true)
    setError(null)
    const wantTail = fileLength > HEAD_BYTES * 2
    const ranges = wantTail
      ? [
          { offset: 0, len: HEAD_BYTES },
          { offset: fileLength - HEAD_BYTES, len: HEAD_BYTES },
        ]
      : [{ offset: 0, len: Math.min(HEAD_BYTES, fileLength) }]
    try {
      const res = await api.peek(torrentId, id, ranges, 30_000)
      if (wantTail) {
        const headLen = Math.min(HEAD_BYTES, res.bytes.length)
        setResult({ ...res, bytes: res.bytes.subarray(0, headLen) })
        setTail(res.bytes.subarray(headLen))
      } else {
        setResult(res)
        setTail(null)
      }
    } catch (e) {
      setError((e as Error).message)
      setResult(null)
      setTail(null)
    } finally {
      setBusy(false)
    }
  }

  // Pick the largest file by default — in a media or book torrent that is the
  // one anybody opening this wants to know about — and read its head at once,
  // so the dialog answers the question instead of asking one.
  useEffect(() => {
    if (!open || files.length === 0 || fileId !== "") return
    let biggest = 0
    files.forEach((f, i) => {
      if (f.length > files[biggest].length) biggest = i
    })
    setFileId(String(biggest))
    void readHeadAndTail(biggest, files[biggest].length)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, files])

  const sniffed: Sniffed | null = useMemo(
    () => (result && file ? sniff(result.bytes, file.name) : null),
    [result, file]
  )

  const close = () => {
    setResult(null)
    setError(null)
    setFileId("")
    setOffset("0")
    setLength(String(HEAD_BYTES))
    setTail(null)
    onClose()
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !next && close()}>
      <DialogContent className="flex max-h-[85vh] flex-col overflow-hidden sm:max-w-3xl">
        <DialogHeader className="min-w-0">
          <DialogTitle>Inspect without downloading</DialogTitle>
          <DialogDescription className="truncate">{torrentName}</DialogDescription>
        </DialogHeader>

        <div className="min-w-0 space-y-1.5">
          <Label className="text-xs">File</Label>
          <Select
            value={fileId}
            onValueChange={(v) => {
              setFileId(v)
              setOffset("0")
              setLength(String(HEAD_BYTES))
              void readHeadAndTail(Number(v), files[Number(v)]?.length ?? HEAD_BYTES)
            }}
          >
            <SelectTrigger className="h-9 w-full min-w-0 [&>span]:block [&>span]:truncate">
              <SelectValue placeholder={loadingFiles ? "Loading files…" : "Select a file"} />
            </SelectTrigger>
            <SelectContent className="max-h-72 max-w-[min(90vw,44rem)]">
              {files.map((f, i) => (
                <SelectItem key={i} value={String(i)}>
                  <span className="block truncate">
                    {f.name} · {formatBytes(f.length)}
                  </span>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        {busy && (
          <div className="flex items-center gap-2 rounded-md border bg-muted/30 px-3 py-2 text-xs text-muted-foreground">
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
            Fetching the chunks that cover this range from the swarm…
          </div>
        )}

        {error && (
          <p className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
            {error}
          </p>
        )}

        {result && sniffed && !busy && (
          <>
            <div className="flex flex-wrap items-center gap-2 rounded-lg border bg-muted/20 p-3">
              <Badge variant="secondary" className="text-xs">
                {sniffed.kind}
              </Badge>
              {file && (
                <span className="text-xs text-muted-foreground tabular-nums">
                  {formatBytes(file.length)}
                </span>
              )}
              <span
                className={cn(
                  "ml-auto flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs",
                  result.verified
                    ? "border-green-500/40 bg-green-500/10 text-green-500"
                    : "border-yellow-500/40 bg-yellow-500/10 text-yellow-500"
                )}
              >
                {result.verified ? (
                  <Check className="h-3.5 w-3.5" />
                ) : (
                  <AlertTriangle className="h-3.5 w-3.5" />
                )}
                {result.verified ? "Hash-verified" : "Unverified bytes"}
              </span>
              <span className="text-xs text-muted-foreground tabular-nums">
                read {result.bytes.length + (tail?.length ?? 0)} B
                {tail ? " (head + tail)" : ""} · waited {result.waitedMs} ms
              </span>
            </div>

            {sniffed.fields.length > 0 && (
              <div className="grid gap-x-6 gap-y-1 sm:grid-cols-2">
                {sniffed.fields.map((field) => (
                  <div key={field.label} className="flex items-baseline justify-between gap-3">
                    <span className="text-xs text-muted-foreground">{field.label}</span>
                    <span className="truncate text-xs">{field.value}</span>
                  </div>
                ))}
              </div>
            )}

            <Tabs defaultValue="preview" className="flex min-h-0 flex-1 flex-col">
              <TabsList>
                <TabsTrigger value="preview">Preview</TabsTrigger>
                <TabsTrigger value="hex">Raw bytes</TabsTrigger>
                <TabsTrigger value="range">Range</TabsTrigger>
              </TabsList>

              <TabsContent value="preview" className="min-h-0 flex-1">
                {sniffed.text ? (
                  <ScrollArea className="h-64 rounded-md border bg-muted/30">
                    <pre className="p-3 font-mono text-[11px] leading-relaxed whitespace-pre-wrap break-words">
                      {sniffed.text.slice(0, 8000)}
                    </pre>
                  </ScrollArea>
                ) : (
                  <div className="flex h-64 flex-col items-center justify-center gap-2 rounded-md border bg-muted/30 text-center">
                    <ShieldQuestion className="h-5 w-5 text-muted-foreground" />
                    <p className="max-w-sm text-xs text-muted-foreground">
                      {sniffed.kind} — the header identifies the format but carries no readable
                      text. The raw bytes are on the next tab.
                    </p>
                  </div>
                )}
              </TabsContent>

              <TabsContent value="hex" className="min-h-0 flex-1 space-y-2">
                <ScrollArea className="h-64 rounded-md border bg-muted/30">
                  <pre className="p-3 font-mono text-[11px] leading-relaxed">
                    {hexDump(result.bytes, Number(offset))}
                  </pre>
                </ScrollArea>
                {tail && file && (
                  <>
                    <p className="text-[11px] text-muted-foreground">
                      Tail of the file, fetched in the same request as the head.
                    </p>
                    <ScrollArea className="h-40 rounded-md border bg-muted/30">
                      <pre className="p-3 font-mono text-[11px] leading-relaxed">
                        {hexDump(tail, file.length - HEAD_BYTES)}
                      </pre>
                    </ScrollArea>
                  </>
                )}
              </TabsContent>

              <TabsContent value="range" className="min-h-0 flex-1">
                <div className="space-y-3 rounded-md border bg-muted/30 p-3">
                  <p className="text-xs text-muted-foreground">
                    Read somewhere else in the file. rqbit fetches only the 16 KiB chunks that
                    cover the range, so a read near the end of a 1.5 GB file costs the same as one
                    at the start.
                  </p>
                  <div className="flex flex-wrap items-end gap-3">
                    <div className="space-y-1.5">
                      <Label className="text-xs">Offset</Label>
                      <Input
                        value={offset}
                        onChange={(e) => setOffset(e.target.value)}
                        className="h-9 w-32 font-mono text-xs"
                      />
                    </div>
                    <div className="space-y-1.5">
                      <Label className="text-xs">Length</Label>
                      <Input
                        value={length}
                        onChange={(e) => setLength(e.target.value)}
                        className="h-9 w-32 font-mono text-xs"
                      />
                    </div>
                    <Button
                      variant="outline"
                      className="h-9"
                      disabled={busy || !file}
                      onClick={() => void read(Number(fileId), Number(offset), Number(length))}
                    >
                      Read
                    </Button>
                    {file && (
                      <Button
                        variant="ghost"
                        className="h-9 text-xs"
                        disabled={busy}
                        onClick={() => {
                          const at = Math.max(0, file.length - HEAD_BYTES)
                          setOffset(String(at))
                          setLength(String(HEAD_BYTES))
                          void read(Number(fileId), at, HEAD_BYTES)
                        }}
                      >
                        Jump to tail
                      </Button>
                    )}
                  </div>
                </div>
              </TabsContent>
            </Tabs>
          </>
        )}
      </DialogContent>
    </Dialog>
  )
}
