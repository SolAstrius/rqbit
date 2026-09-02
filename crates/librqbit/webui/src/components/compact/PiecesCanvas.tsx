import { useRef, useEffect, useContext, useState } from "react";
import { APIContext } from "../../context";
import { customSetInterval } from "../../helper/customSetInterval";
import { STATE_LIVE, STATE_INITIALIZING, TorrentStats } from "../../api-types";

interface PiecesCanvasProps {
  torrentId: number;
  totalPieces: number;
  stats: TorrentStats | null;
}

const CANVAS_HEIGHT = 12;

/**
 * Four states, because "have / not have" cannot describe a torrent that is
 * deliberately downloading only part of itself:
 *
 *   have      verified on disk
 *   partial   some chunks on disk, never hash-checked — what a sparse read
 *             (peek) leaves behind; the piece will not complete on its own
 *   wanted    selected and still missing
 *   unwanted  not selected, untouched
 *
 * Without `partial` and `unwanted`, a torrent read all over by peeks looks
 * identical to one nobody has touched, and a torrent with nothing selected
 * looks "done".
 */
const LEGEND = [
  { key: "have", label: "have", varName: "--color-success-bg", fallback: "#22c55e" },
  { key: "partial", label: "read (unverified)", varName: "--color-warning-bg", fallback: "#eab308" },
  { key: "wanted", label: "wanted", varName: "--color-divider", fallback: "#374151" },
  { key: "unwanted", label: "not selected", varName: "--color-surface", fallback: "#1f2937" },
] as const;

const bitAt = (buf: Uint8Array, base: number, i: number): boolean => {
  const byteIndex = base + (i >> 3);
  const bitIndex = 7 - (i & 7); // MSB0, matching the server's bitfield
  return byteIndex < buf.length && ((buf[byteIndex] >> bitIndex) & 1) === 1;
};

export const PiecesCanvas: React.FC<PiecesCanvasProps> = ({
  torrentId,
  totalPieces,
  stats,
}) => {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const containerRef = useRef<HTMLDivElement>(null);
  const API = useContext(APIContext);
  const [planes, setPlanes] = useState<Uint8Array | null>(null);

  useEffect(() => {
    if (totalPieces === 0) return;

    return customSetInterval(async () => {
      try {
        setPlanes(await API.getTorrentPieceMap(torrentId));
      } catch (e) {
        console.error("Failed to fetch piece map:", e);
      }

      const isActive =
        stats?.state === STATE_LIVE || stats?.state === STATE_INITIALIZING;
      const isFinished = stats?.finished ?? false;
      // A torrent with nothing selected reports finished while peeks are still
      // pulling chunks, so poll it on the fast cadence too.
      const peeking = (stats?.peek_pieces ?? 0) > 0;
      if ((isActive && !isFinished) || peeking) {
        return 2000;
      }
      return 30000;
    }, 0);
  }, [torrentId, totalPieces, stats?.state, stats?.finished, stats?.peek_pieces]);

  useEffect(() => {
    const canvas = canvasRef.current;
    const container = containerRef.current;
    if (!canvas || !container || !planes || totalPieces === 0) return;

    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const containerWidth = container.clientWidth;
    const canvasWidth = Math.max(containerWidth, 100);
    canvas.width = canvasWidth;
    canvas.height = CANVAS_HEIGHT;

    const computedStyle = getComputedStyle(document.body);
    const color = (v: string, fallback: string) =>
      computedStyle.getPropertyValue(v).trim() || fallback;
    const colors = {
      have: color(LEGEND[0].varName, LEGEND[0].fallback),
      partial: color(LEGEND[1].varName, LEGEND[1].fallback),
      wanted: color(LEGEND[2].varName, LEGEND[2].fallback),
      unwanted: color(LEGEND[3].varName, LEGEND[3].fallback),
    };

    // Three equal planes, each padded to a byte boundary.
    const planeBytes = Math.ceil(totalPieces / 8);
    const HAVE = 0;
    const SELECTED = planeBytes;
    const PARTIAL = planeBytes * 2;

    const stateOf = (i: number): keyof typeof colors => {
      if (bitAt(planes, HAVE, i)) return "have";
      if (bitAt(planes, PARTIAL, i)) return "partial";
      return bitAt(planes, SELECTED, i) ? "wanted" : "unwanted";
    };

    const pieceWidth = canvasWidth / totalPieces;

    // Run-length the pieces so a 100k-piece torrent is still a handful of
    // fillRects, and so a single lit piece in a huge torrent is never rounded
    // away to nothing: every run gets at least one device pixel.
    let runStart = 0;
    let runState = stateOf(0);
    for (let i = 1; i <= totalPieces; i++) {
      const s = i < totalPieces ? stateOf(i) : null;
      if (s !== runState) {
        ctx.fillStyle = colors[runState];
        const x = runStart * pieceWidth;
        ctx.fillRect(x, 0, Math.max((i - runStart) * pieceWidth, 1), CANVAS_HEIGHT);
        runStart = i;
        if (s !== null) runState = s;
      }
    }
  }, [planes, totalPieces]);

  if (totalPieces === 0) {
    return null;
  }

  return (
    <div ref={containerRef} className="w-full">
      <canvas
        ref={canvasRef}
        className="w-full rounded"
        style={{ height: `${CANVAS_HEIGHT}px`, imageRendering: "pixelated" }}
      />
      <div className="mt-1 flex flex-wrap gap-x-3 gap-y-1 text-xs text-slate-500 dark:text-slate-400">
        {LEGEND.map((l) => (
          <span key={l.key} className="inline-flex items-center gap-1">
            <span
              className="inline-block h-2 w-2 rounded-sm border border-slate-400/40"
              style={{
                backgroundColor: `var(${l.varName}, ${l.fallback})`,
              }}
            />
            {l.label}
          </span>
        ))}
      </div>
    </div>
  );
};
