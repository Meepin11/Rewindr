import { useCallback, useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { AlertTriangle, Check, CopyPlus, Pause, Play, Scissors, X, Repeat, ChevronsLeft, ChevronsRight } from "lucide-react";
import { api, errText, type Clip } from "../lib/api";
import { useStore } from "../lib/store";
import { clsx, fmtDuration } from "../lib/format";
import { Button, IconButton, Modal, Spinner } from "../components/ui";

const MIN_MS = 300;

function t3(ms: number) {
  const s = ms / 1000;
  const m = Math.floor(s / 60);
  return `${m}:${(s - m * 60).toFixed(2).padStart(5, "0")}`;
}

export function Editor({ clip, onClose, onSaved }: { clip: Clip; onClose: () => void; onSaved: () => void }) {
  const { toast } = useStore();
  const video = useRef<HTMLVideoElement>(null);
  const track = useRef<HTMLDivElement>(null);
  const drag = useRef<"start" | "end" | "head" | null>(null);
  const [src, setSrc] = useState<string>(() => convertFileSrc(clip.path));
  const [dur, setDur] = useState(Math.max(1, clip.durationMs));
  const [start, setStart] = useState(0);
  const [end, setEnd] = useState(Math.max(1, clip.durationMs));
  const [pos, setPos] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [loop, setLoop] = useState(true);
  const [choose, setChoose] = useState(false);
  const [busy, setBusy] = useState<"" | "replace" | "copy">("");
  const [confirmReplace, setConfirmReplace] = useState(false);
  const changed = start > 20 || end < dur - 20;
  const len = end - start;

  const seek = useCallback((ms: number) => {
    const v = video.current;
    if (!v) return;
    v.currentTime = Math.max(0, Math.min(dur, ms)) / 1000;
    setPos(v.currentTime * 1000);
  }, [dur]);

  const toggle = useCallback(() => {
    const v = video.current;
    if (!v) return;
    if (v.paused) {
      if (v.currentTime * 1000 < start || v.currentTime * 1000 >= end - 30) v.currentTime = start / 1000;
      void v.play().catch(() => {});
    } else v.pause();
  }, [start, end]);

  const ms2x = (ms: number) => `${(ms / dur) * 100}%`;
  const x2ms = (clientX: number) => {
    const r = track.current!.getBoundingClientRect();
    return Math.max(0, Math.min(dur, ((clientX - r.left) / r.width) * dur));
  };

  const onMove = useCallback((e: PointerEvent) => {
    if (!drag.current) return;
    const ms = x2ms(e.clientX);
    if (drag.current === "start") {
      const s = Math.min(ms, end - MIN_MS);
      setStart(Math.max(0, s));
      seek(Math.max(0, s));
    } else if (drag.current === "end") {
      const en = Math.max(ms, start + MIN_MS);
      setEnd(Math.min(dur, en));
      seek(Math.min(dur, en) - 50);
    } else seek(ms);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [start, end, dur, seek]);

  useEffect(() => {
    const up = () => (drag.current = null);
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", up);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", up);
    };
  }, [onMove]);

  // keep playback inside the selection
  const onTime = () => {
    const v = video.current;
    if (!v) return;
    const ms = v.currentTime * 1000;
    setPos(ms);
    if (!v.paused && ms >= end) {
      if (loop) v.currentTime = start / 1000;
      else {
        v.pause();
        v.currentTime = end / 1000;
      }
    }
  };

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (choose || confirmReplace || busy) return;
      const step = e.shiftKey ? 1000 : 100;
      if (e.key === " ") { e.preventDefault(); toggle(); }
      else if (e.key === "i") setStart(Math.min(pos, end - MIN_MS));
      else if (e.key === "o") setEnd(Math.max(pos, start + MIN_MS));
      else if (e.key === "ArrowLeft") { e.preventDefault(); seek(pos - step); }
      else if (e.key === "ArrowRight") { e.preventDefault(); seek(pos + step); }
      else if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [toggle, seek, pos, start, end, choose, confirmReplace, busy, onClose]);

  const save = async (mode: "replace" | "copy") => {
    // let go of the file so Windows lets us replace it
    video.current?.pause();
    setSrc("");
    setBusy(mode);
    await new Promise((r) => setTimeout(r, 400));
    try {
      await api.clipTrim(clip.id, Math.round(start), Math.round(end), mode);
      toast({ kind: "success", title: mode === "replace" ? "Clip replaced with the edited version" : "Edited copy saved next to the original", ttl: 3500 });
      onSaved();
    } catch (e) {
      toast({ kind: "error", title: "Couldn't save the edit", body: errText(e), ttl: 12000 });
      setSrc(convertFileSrc(clip.path));
      setBusy("");
      setChoose(false);
      setConfirmReplace(false);
    }
  };

  return (
    <div className="fade-in fixed inset-0 z-[75] flex flex-col bg-ink">
      <div className="flex h-14 shrink-0 items-center gap-3 border-b border-line px-5">
        <Scissors size={18} className="text-accent" />
        <div className="min-w-0 flex-1">
          <div className="truncate text-[14px] font-semibold">Trim clip</div>
          <div className="truncate text-[12px] text-dim">{clip.game} · {clip.fileName}</div>
        </div>
        <Button variant="ghost" onClick={onClose} disabled={!!busy}>Cancel</Button>
        <Button variant="primary" disabled={!changed || !!busy} icon={<Check size={15} />} onClick={() => setChoose(true)}>Save…</Button>
      </div>

      <div className="relative flex min-h-0 flex-1 items-center justify-center bg-black">
        {src && (
          <video
            ref={video}
            src={src}
            className="h-full w-full object-contain"
            onClick={toggle}
            onLoadedMetadata={(e) => {
              const d = e.currentTarget.duration * 1000;
              if (Number.isFinite(d) && d > 0) { setDur(d); setEnd((x) => (x >= clip.durationMs - 5 ? d : x)); }
            }}
            onTimeUpdate={onTime}
            onPlay={() => setPlaying(true)}
            onPause={() => setPlaying(false)}
            onError={() => toast({ kind: "error", title: "This video can't be previewed here", body: "Open it in the player and use Convert for playback first." })}
          />
        )}
        {busy && (
          <div className="absolute inset-0 grid place-items-center bg-black/70">
            <div className="flex items-center gap-3 rounded-xl border border-line bg-panel px-5 py-4 text-[14px]"><Spinner size={18} /> Saving your edit…</div>
          </div>
        )}
      </div>

      <div className="shrink-0 border-t border-line bg-panel px-6 pb-5 pt-4">
        <div className="mb-3 flex items-center gap-2">
          <IconButton label={playing ? "Pause" : "Play selection"} onClick={toggle} className="h-9 w-9 text-text">
            {playing ? <Pause size={19} fill="currentColor" /> : <Play size={19} fill="currentColor" />}
          </IconButton>
          <IconButton label="Loop the selection" onClick={() => setLoop((l) => !l)} className={loop ? "text-accent" : ""}><Repeat size={16} /></IconButton>
          <div className="ml-2 text-[13px] tabular-nums text-dim">{t3(pos)}</div>
          <div className="flex-1" />
          <Button size="sm" variant="secondary" icon={<ChevronsLeft size={14} />} onClick={() => setStart(Math.min(pos, end - MIN_MS))}>Set start (I)</Button>
          <Button size="sm" variant="secondary" icon={<ChevronsRight size={14} />} onClick={() => setEnd(Math.max(pos, start + MIN_MS))}>Set end (O)</Button>
          <Button size="sm" variant="ghost" onClick={() => { setStart(0); setEnd(dur); }} disabled={!changed}>Reset</Button>
        </div>

        <div ref={track} className="relative h-16 select-none touch-none" onPointerDown={(e) => { if (!drag.current) { drag.current = "head"; seek(x2ms(e.clientX)); } }}>
          <div className="absolute inset-x-0 top-3 h-10 overflow-hidden rounded-lg bg-raised">
            <div className="absolute inset-y-0 bg-accent/30" style={{ left: ms2x(start), width: `${((end - start) / dur) * 100}%` }} />
            <div className="absolute inset-y-0 left-0 bg-black/55" style={{ width: ms2x(start) }} />
            <div className="absolute inset-y-0 right-0 bg-black/55" style={{ width: `${((dur - end) / dur) * 100}%` }} />
          </div>
          <div className="pointer-events-none absolute top-1 h-14 w-0.5 -translate-x-1/2 bg-text" style={{ left: ms2x(pos) }} />
          {(["start", "end"] as const).map((h) => (
            <div
              key={h}
              onPointerDown={(e) => { e.stopPropagation(); drag.current = h; }}
              className={clsx("absolute top-1 grid h-14 w-3.5 -translate-x-1/2 cursor-ew-resize place-items-center rounded-md bg-accent hover:bg-text", h === "end" && "translate-x-[-50%]")}
              style={{ left: ms2x(h === "start" ? start : end) }}
              aria-label={h === "start" ? "Start handle" : "End handle"}
            >
              <span className="h-6 w-0.5 rounded bg-base" />
            </div>
          ))}
        </div>

        <div className="mt-2 flex items-center justify-between text-[12.5px] text-dim">
          <span>Start <b className="tabular-nums text-text">{t3(start)}</b></span>
          <span>Keeping <b className="tabular-nums text-text">{fmtDuration(len)}</b> of {fmtDuration(dur)}</span>
          <span>End <b className="tabular-nums text-text">{t3(end)}</b></span>
        </div>
        <div className="mt-1 text-center text-[11.5px] text-faint">Drag the purple handles · Space plays · I / O set start / end at the playhead · ← → nudge (Shift = 1 s)</div>
      </div>

      {/* How to save */}
      <Modal open={choose && !confirmReplace && !busy} onClose={() => setChoose(false)} title="Save your edited clip" width="max-w-lg">
        <p className="mb-4 text-[13px] text-dim">Your clip will be cut to {fmtDuration(len)}. What should happen to the original?</p>
        <div className="grid gap-3">
          <button onClick={() => void save("copy")} className="flex items-start gap-3.5 rounded-xl border border-line-strong bg-raised p-4 text-left transition hover:border-accent hover:bg-hover">
            <CopyPlus size={20} className="mt-0.5 shrink-0 text-accent" />
            <div>
              <div className="text-[14px] font-semibold">Keep both (recommended)</div>
              <div className="mt-0.5 text-[12.5px] text-dim">Saves the edited version next to the original as "{clip.fileName.replace(/\.[^.]+$/, "")} (edited)". The original stays exactly as it is.</div>
            </div>
          </button>
          <button onClick={() => setConfirmReplace(true)} className="flex items-start gap-3.5 rounded-xl border border-bad/30 bg-bad/[0.06] p-4 text-left transition hover:border-bad/60 hover:bg-bad/10">
            <AlertTriangle size={20} className="mt-0.5 shrink-0 text-bad" />
            <div>
              <div className="text-[14px] font-semibold text-bad">Replace the original</div>
              <div className="mt-0.5 text-[12.5px] text-dim">The edited version takes the original's place. The original won't come back.</div>
            </div>
          </button>
        </div>
        <div className="mt-4 flex justify-end"><Button variant="ghost" onClick={() => setChoose(false)}>Back to editing</Button></div>
      </Modal>

      <Modal open={confirmReplace && !busy} onClose={() => setConfirmReplace(false)} title="Replace the original?" width="max-w-md">
        <div className="mb-4 flex gap-3 rounded-xl border border-bad/35 bg-bad/[0.09] p-3.5 text-[13px] leading-snug text-bad">
          <AlertTriangle size={18} className="mt-0.5 shrink-0" />
          <span><b>The original video will be gone for good.</b> It is not moved to the Recycle Bin and can't be restored — only the trimmed {fmtDuration(len)} will remain.</span>
        </div>
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={() => setConfirmReplace(false)}>Go back</Button>
          <Button variant="danger" onClick={() => void save("replace")}>Yes, replace the original</Button>
        </div>
      </Modal>
    </div>
  );
}
