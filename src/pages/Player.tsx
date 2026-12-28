import { useCallback, useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Scissors, Star, Copy, FolderOpen, Maximize, Minimize, Pause, Pencil, Play, Trash2, Volume1, Volume2, VolumeX, X, AlertTriangle, Info } from "lucide-react";
import { api, errText, type Clip } from "../lib/api";
import { useStore } from "../lib/store";
import { clsx, fmtDateLong, fmtDuration, fmtSize } from "../lib/format";
import { Button, IconButton, Spinner } from "../components/ui";

const SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 2];

function readPref(key: string, fallback: number): number {
  try {
    const v = localStorage.getItem(key);
    return v === null ? fallback : Number(v);
  } catch {
    return fallback;
  }
}
function writePref(key: string, v: number) {
  try {
    localStorage.setItem(key, String(v));
  } catch {
    /* storage unavailable: fine */
  }
}

export function Player({ clip, onClose, onRename, onDelete, onEdit, favorite, onFavorite }: { clip: Clip; onClose: () => void; onRename: () => void; onDelete: () => void; onEdit: () => void; favorite: boolean; onFavorite: () => void }) {
  const { toast } = useStore();
  const video = useRef<HTMLVideoElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const [src, setSrc] = useState(() => convertFileSrc(clip.path));
  const [playing, setPlaying] = useState(false);
  const [time, setTime] = useState(0);
  const [dur, setDur] = useState(clip.durationMs / 1000);
  const [buffered, setBuffered] = useState(0);
  const [volume, setVolume] = useState(() => readPref("rw.volume", 0.8));
  const [muted, setMuted] = useState(() => readPref("rw.muted", 0) === 1);
  const [rate, setRate] = useState(1);
  const [full, setFull] = useState(false);
  const [showUi, setShowUi] = useState(true);
  const [error, setError] = useState(false);
  const [converting, setConverting] = useState(false);
  const [info, setInfo] = useState(true);
  const [rateMenu, setRateMenu] = useState(false);
  const [seeking, setSeeking] = useState(false);
  const hideTimer = useRef<number | null>(null);

  const wake = useCallback(() => {
    setShowUi(true);
    if (hideTimer.current) window.clearTimeout(hideTimer.current);
    hideTimer.current = window.setTimeout(() => setShowUi(false), 2600);
  }, []);

  useEffect(() => {
    const v = video.current;
    if (!v) return;
    v.volume = volume;
    v.muted = muted;
    v.playbackRate = rate;
  }, [volume, muted, rate, src]);

  const toggle = useCallback(() => {
    const v = video.current;
    if (!v) return;
    if (v.paused) void v.play().catch(() => {});
    else v.pause();
  }, []);

  const seek = useCallback((t: number) => {
    const v = video.current;
    if (!v || !Number.isFinite(t)) return;
    v.currentTime = Math.min(Math.max(0, t), v.duration || t);
    setTime(v.currentTime);
  }, []);

  const toggleFull = useCallback(() => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void stage.current?.requestFullscreen().catch(() => {});
  }, []);

  useEffect(() => {
    const onFs = () => setFull(!!document.fullscreenElement);
    document.addEventListener("fullscreenchange", onFs);
    return () => document.removeEventListener("fullscreenchange", onFs);
  }, []);

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA") && (t as HTMLInputElement).type !== "range") return;
      const v = video.current;
      switch (e.key) {
        case " ":
        case "k":
          e.preventDefault();
          toggle();
          break;
        case "ArrowLeft":
          e.preventDefault();
          seek((v?.currentTime ?? 0) - 5);
          break;
        case "ArrowRight":
          e.preventDefault();
          seek((v?.currentTime ?? 0) + 5);
          break;
        case "j":
          seek((v?.currentTime ?? 0) - 10);
          break;
        case "l":
          seek((v?.currentTime ?? 0) + 10);
          break;
        case "ArrowUp":
          e.preventDefault();
          setVolume((x) => Math.min(1, x + 0.05));
          setMuted(false);
          break;
        case "ArrowDown":
          e.preventDefault();
          setVolume((x) => Math.max(0, x - 0.05));
          break;
        case "m":
          setMuted((m) => !m);
          break;
        case "f":
          toggleFull();
          break;
        case "Escape":
          if (document.fullscreenElement) void document.exitFullscreen();
          else onClose();
          break;
        default:
          if (/^[0-9]$/.test(e.key) && v?.duration) seek((v.duration * Number(e.key)) / 10);
      }
      wake();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [toggle, seek, toggleFull, onClose, wake]);

  useEffect(() => {
    wake();
    return () => {
      if (hideTimer.current) window.clearTimeout(hideTimer.current);
      if (document.fullscreenElement) void document.exitFullscreen();
    };
  }, [wake]);

  const convert = async () => {
    setConverting(true);
    try {
      const p = await api.makePlayable(clip.path);
      setError(false);
      setSrc(convertFileSrc(p));
    } catch (e) {
      toast({ kind: "error", title: "Couldn't prepare this video", body: errText(e) });
    } finally {
      setConverting(false);
    }
  };

  const VolIcon = muted || volume === 0 ? VolumeX : volume < 0.5 ? Volume1 : Volume2;
  const pct = dur > 0 ? (time / dur) * 100 : 0;

  return (
    <div className="fade-in fixed inset-0 z-[70] flex bg-black/85" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="m-5 flex min-w-0 flex-1 overflow-hidden rounded-2xl border border-line-strong bg-ink shadow-lg">
        <div
          ref={stage}
          className={clsx("group relative flex min-w-0 flex-1 items-center justify-center bg-black", !showUi && playing && "cursor-none")}
          onMouseMove={wake}
          onDoubleClick={toggleFull}
        >
          <video
            ref={video}
            src={src}
            autoPlay
            className="h-full w-full object-contain"
            onClick={toggle}
            onPlay={() => setPlaying(true)}
            onPause={() => setPlaying(false)}
            onTimeUpdate={(e) => !seeking && setTime(e.currentTarget.currentTime)}
            onLoadedMetadata={(e) => {
              if (Number.isFinite(e.currentTarget.duration)) setDur(e.currentTarget.duration);
            }}
            onProgress={(e) => {
              const b = e.currentTarget.buffered;
              if (b.length) setBuffered(b.end(b.length - 1));
            }}
            onError={() => setError(true)}
            onEnded={() => setShowUi(true)}
          />

          {error && (
            <div className="absolute inset-0 grid place-items-center bg-panel p-6 text-center">
              <div className="max-w-sm">
                <AlertTriangle size={30} className="mx-auto mb-3 text-warn" />
                <div className="font-display text-lg font-semibold">This video needs a quick conversion</div>
                <p className="mt-2 text-[13px] leading-relaxed text-dim">
                  Its format ({clip.codec.toUpperCase() || "unknown"}) can't be played directly. Rewind can make a temporary playable copy — your original file isn't changed.
                </p>
                <div className="mt-4 flex justify-center gap-2">
                  <Button variant="primary" onClick={() => void convert()} disabled={converting} icon={converting ? <Spinner size={14} /> : undefined}>
                    {converting ? "Converting…" : "Convert for playback"}
                  </Button>
                  <Button variant="ghost" onClick={() => void api.reveal(clip.path)}>Show file</Button>
                </div>
              </div>
            </div>
          )}

          {!playing && !error && (
            <button onClick={toggle} aria-label="Play" className="absolute grid h-16 w-16 place-items-center rounded-xl bg-action text-on-action transition hover:bg-action-hover">
              <Play size={28} fill="currentColor" className="ml-1" />
            </button>
          )}

          <div className={clsx("pointer-events-none absolute inset-x-0 top-0 flex items-center justify-between bg-panel px-5 py-3 transition-opacity", showUi ? "opacity-100" : "opacity-0")}>
            <div className="min-w-0">
              <div className="truncate text-[15px] font-semibold">{clip.game}</div>
              <div className="truncate text-[12px] text-dim">{clip.fileName}</div>
            </div>
            <div className="pointer-events-auto flex gap-1">
              <IconButton label={info ? "Hide details" : "Show details"} onClick={() => setInfo((i) => !i)} className={info ? "text-accent" : ""}>
                <Info size={17} />
              </IconButton>
              <IconButton label="Close player" onClick={onClose}>
                <X size={18} />
              </IconButton>
            </div>
          </div>

          <div className={clsx("absolute inset-x-0 bottom-0 bg-panel px-5 py-3 transition-opacity", showUi || !playing ? "opacity-100" : "pointer-events-none opacity-0")}>
            <div className="relative mb-2 h-5">
              <div className="absolute left-0 right-0 top-1/2 h-1 -translate-y-1/2 overflow-hidden rounded-full bg-track">
                <div className="absolute inset-y-0 left-0 bg-control" style={{ width: `${dur ? (buffered / dur) * 100 : 0}%` }} />
                <div className="bg-accent absolute inset-y-0 left-0" style={{ width: `${pct}%` }} />
              </div>
              <input
                type="range"
                aria-label="Seek"
                min={0}
                max={Math.max(dur, 0.01)}
                step={0.05}
                value={Math.min(time, dur)}
                onMouseDown={() => setSeeking(true)}
                onMouseUp={() => setSeeking(false)}
                onChange={(e) => seek(Number(e.target.value))}
                style={{ background: "transparent", ["--fill" as string]: "0%" }}
                className="absolute inset-0 h-5 w-full opacity-0"
              />
              <div className="pointer-events-none absolute top-1/2 h-3.5 w-3.5 -translate-x-1/2 -translate-y-1/2 rounded-full bg-text" style={{ left: `${pct}%` }} />
            </div>
            <div className="flex items-center gap-2">
              <IconButton label={playing ? "Pause" : "Play"} onClick={toggle} className="h-9 w-9 text-text">
                {playing ? <Pause size={19} fill="currentColor" /> : <Play size={19} fill="currentColor" />}
              </IconButton>
              <div className="flex items-center gap-1">
                <IconButton label={muted ? "Unmute" : "Mute"} onClick={() => { setMuted((m) => { writePref("rw.muted", m ? 0 : 1); return !m; }); }}>
                  <VolIcon size={18} />
                </IconButton>
                <input
                  type="range"
                  aria-label="Volume"
                  min={0}
                  max={1}
                  step={0.01}
                  value={muted ? 0 : volume}
                  style={{ ["--fill" as string]: `${(muted ? 0 : volume) * 100}%` }}
                  onChange={(e) => { const v = Number(e.target.value); setVolume(v); setMuted(false); writePref("rw.volume", v); }}
                  className="w-20"
                />
              </div>
              <div className="ml-2 text-[12.5px] tabular-nums text-dim">
                {fmtDuration(time * 1000)} <span className="text-faint">/ {fmtDuration(dur * 1000)}</span>
              </div>
              <div className="flex-1" />
              <div className="relative">
                <button onClick={() => setRateMenu((m) => !m)} className="h-8 rounded-lg px-2.5 text-[12.5px] font-semibold tabular-nums text-dim transition hover:bg-hover hover:text-text" aria-label="Playback speed">
                  {rate}×
                </button>
                {rateMenu && (
                  <div className="absolute bottom-10 right-0 w-24 rounded-xl border border-line-strong bg-raised p-1 shadow-lg">
                    {SPEEDS.map((s) => (
                      <button key={s} onClick={() => { setRate(s); setRateMenu(false); }} className={clsx("block w-full rounded-lg px-3 py-1.5 text-left text-[12.5px] hover:bg-hover", s === rate && "bg-accent/10 text-accent")}>
                        {s}×
                      </button>
                    ))}
                  </div>
                )}
              </div>
              <IconButton label={full ? "Exit full screen" : "Full screen"} onClick={toggleFull}>
                {full ? <Minimize size={17} /> : <Maximize size={17} />}
              </IconButton>
            </div>
          </div>
        </div>

        {info && !full && (
          <aside className="flex w-[300px] shrink-0 flex-col border-l border-line bg-panel p-5">
            <h3 className="font-display text-[15px] font-semibold">Clip details</h3>
            <dl className="mt-4 space-y-3 text-[13px]">
              <Detail k="Game" v={clip.game} />
              <Detail k="Saved" v={fmtDateLong(clip.modifiedMs)} />
              <Detail k="Length" v={fmtDuration(clip.durationMs)} />
              <Detail k="Quality" v={`${clip.width}×${clip.height}${clip.fps ? ` · ${Math.round(clip.fps)} FPS` : ""}`} />
              <Detail k="Video" v={clip.codec.toUpperCase() || "—"} />
              <Detail k="Audio tracks" v={clip.audioTracks ? String(clip.audioTracks) : "None"} />
              <Detail k="File size" v={fmtSize(clip.size)} />
              <Detail k="Location" v={clip.path} mono />
            </dl>
            <div className="flex-1" />
            <div className="grid gap-2">
              <Button icon={<FolderOpen size={15} />} onClick={() => void api.reveal(clip.path).catch((e) => toast({ kind: "error", title: "Couldn't open Explorer", body: errText(e) }))}>Show in File Explorer</Button>
              <Button icon={<Copy size={15} />} onClick={() => void navigator.clipboard.writeText(clip.path).then(() => toast({ kind: "info", title: "Path copied", ttl: 1800 }))}>Copy file path</Button>
              <Button variant="primary" icon={<Scissors size={15} />} onClick={onEdit}>Edit / trim…</Button>
              <Button icon={<Star size={15} fill={favorite ? "currentColor" : "none"} className={favorite ? "text-warn" : ""} />} onClick={onFavorite}>{favorite ? "Favorited" : "Favorite"}</Button>
              <Button icon={<Pencil size={15} />} onClick={onRename}>Rename…</Button>
              <Button variant="danger" icon={<Trash2 size={15} />} onClick={onDelete}>Delete…</Button>
            </div>
          </aside>
        )}
      </div>
    </div>
  );
}

function Detail({ k, v, mono }: { k: string; v: string; mono?: boolean }) {
  return (
    <div>
      <dt className="text-[11.5px] font-medium uppercase tracking-wide text-faint">{k}</dt>
      <dd className={clsx("mt-0.5 break-words text-text", mono && "select-text text-[12px] text-dim")}>{v}</dd>
    </div>
  );
}
