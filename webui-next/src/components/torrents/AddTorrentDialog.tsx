/*
 * Dialog layout and field rhythm follow qui's AddTorrentDialog
 * (GPL-2.0-or-later). The options are rqbit's add-torrent query params — there
 * is no category or auto-TMM field, because rqbit has neither.
 */

import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { Textarea } from "@/components/ui/textarea"
import { ScrollArea } from "@/components/ui/scroll-area"
import { api } from "@/lib/api"
import type { ResolvedMagnet } from "@/lib/types"
import { formatBytes } from "@/lib/utils"
import { useQueryClient } from "@tanstack/react-query"
import { Loader2, Search, Upload } from "lucide-react"
import { useRef, useState } from "react"
import { toast } from "sonner"

export function AddTorrentDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const queryClient = useQueryClient()
  const fileRef = useRef<HTMLInputElement>(null)
  const [urls, setUrls] = useState("")
  const [file, setFile] = useState<File | null>(null)
  const [outputFolder, setOutputFolder] = useState("")
  const [overwrite, setOverwrite] = useState(false)
  const [busy, setBusy] = useState(false)
  const [preview, setPreview] = useState<ResolvedMagnet | null>(null)
  const [resolving, setResolving] = useState(false)

  /**
   * Resolve the first link to its metadata WITHOUT adding it. rqbit does this
   * with `list_only`, so nothing is written to disk and nothing stays in the
   * session — you can see what a magnet actually contains before committing.
   */
  const inspect = async () => {
    const first = urls.split("\n").map((s) => s.trim()).find(Boolean)
    if (!first) {
      toast.error("Paste a magnet or URL first.")
      return
    }
    setResolving(true)
    try {
      setPreview(await api.resolveMagnet(first))
    } catch (e) {
      toast.error(`Could not resolve: ${(e as Error).message}`)
      setPreview(null)
    } finally {
      setResolving(false)
    }
  }

  const reset = () => {
    setPreview(null)
    setUrls("")
    setFile(null)
    setOutputFolder("")
    setOverwrite(false)
  }

  const submit = async () => {
    const sources: Array<string | File> = file ? [file] : urls.split("\n").map((s) => s.trim()).filter(Boolean)
    if (sources.length === 0) {
      toast.error("Give a magnet link, an http(s) URL, or a .torrent file.")
      return
    }
    setBusy(true)
    let added = 0
    for (const source of sources) {
      try {
        await api.addTorrent(source, {
          output_folder: outputFolder || undefined,
          overwrite,
        })
        added++
      } catch (e) {
        toast.error(`Failed to add: ${(e as Error).message}`)
      }
    }
    setBusy(false)
    if (added > 0) {
      toast.success(`Added ${added} torrent${added === 1 ? "" : "s"}`)
      void queryClient.invalidateQueries({ queryKey: ["torrents"] })
      reset()
      onOpenChange(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>Add torrent</DialogTitle>
          <DialogDescription>
            Magnet links, http(s) URLs, or a .torrent file. One per line.
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-4">
          <div className="space-y-1.5">
            <Label className="text-xs">Links</Label>
            <Textarea
              value={urls}
              onChange={(e) => {
                setUrls(e.target.value)
                if (e.target.value) setFile(null)
              }}
              rows={4}
              placeholder="magnet:?xt=urn:btih:…"
              className="font-mono text-xs"
            />
          </div>

          <div className="flex items-center gap-2">
            <input
              ref={fileRef}
              type="file"
              accept=".torrent"
              className="hidden"
              onChange={(e) => {
                const f = e.target.files?.[0] ?? null
                setFile(f)
                if (f) setUrls("")
              }}
            />
            <Button variant="outline" size="sm" className="h-8 gap-1.5 text-xs" onClick={() => fileRef.current?.click()}>
              <Upload className="h-3.5 w-3.5" /> Choose .torrent
            </Button>
            <Button
              variant="outline"
              size="sm"
              className="h-8 gap-1.5 text-xs"
              onClick={() => void inspect()}
              disabled={resolving || !urls.trim()}
            >
              {resolving ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Search className="h-3.5 w-3.5" />
              )}
              What is this?
            </Button>
            {file && <span className="truncate text-xs text-muted-foreground">{file.name}</span>}
          </div>

          {preview && (
            <div className="space-y-1.5 rounded-lg border bg-muted/20 p-3">
              <div className="flex items-baseline justify-between gap-3">
                <span className="min-w-0 truncate text-sm font-medium">{preview.name}</span>
                <span className="flex-shrink-0 text-xs tabular-nums text-muted-foreground">
                  {preview.files.length} file{preview.files.length === 1 ? "" : "s"} ·{" "}
                  {formatBytes(preview.totalLength)}
                </span>
              </div>
              <ScrollArea className="max-h-32">
                <div className="space-y-0.5 pr-2">
                  {preview.files.map((f, i) => (
                    <div key={i} className="flex items-baseline justify-between gap-3 text-[11px]">
                      <span className="min-w-0 truncate text-muted-foreground" title={f.path}>
                        {f.path}
                      </span>
                      <span className="flex-shrink-0 tabular-nums text-muted-foreground">
                        {formatBytes(f.length)}
                      </span>
                    </div>
                  ))}
                </div>
              </ScrollArea>
              <p className="text-[11px] text-muted-foreground">
                Resolved without adding it — nothing has been written and nothing is being kept.
              </p>
            </div>
          )}

          <div className="space-y-1.5">
            <Label className="text-xs">Output folder</Label>
            <Input
              value={outputFolder}
              onChange={(e) => setOutputFolder(e.target.value)}
              placeholder="leave empty for the session default"
              className="h-9 font-mono text-xs"
            />
          </div>

          <div className="flex items-center justify-between rounded-lg bg-muted/20 p-3">
            <div className="flex flex-col gap-0.5">
              <span className="text-sm font-medium">Overwrite existing files</span>
              <span className="text-xs text-muted-foreground">
                Required to resume or seed a torrent whose data is already on disk.
              </span>
            </div>
            <Switch checked={overwrite} onCheckedChange={setOverwrite} />
          </div>
        </div>

        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button onClick={submit} disabled={busy}>
            {busy && <Loader2 className="mr-2 h-4 w-4 animate-spin" />}
            Add
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
