import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { AlertTriangle, CheckCircle2, CircleAlert, Film, Minus, Pause, Play, Settings as SettingsIcon, Square, Copy, X, Zap, HardDrive, Keyboard } from "lucide-react";
import { api, errText, type ClipJob } from "../lib/api";
import { useStore } from "../lib/store";
import { clsx, fmtLen, fmtSeconds, fmtRes } from "../lib/format";
import { Button, IconButton, Spinner } from "./ui";

export function Logo({ size = 22 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" aria-hidden>
      <rect x="40" y="40" width="944" height="944" rx="150" fill="var(--ui-action)" />
      <path fill="var(--ui-on-action)" d="M290 250h110v540H290z" />
      <path fill="var(--ui-on-action)" fillRule="evenodd" d="M400 250H530A170 170 0 0 1 530 590H400ZM415 420L595 330V510Z" />
      <path fill="var(--ui-on-action)" d="M450 580h125L760 790H630z" />
    </svg>
  );
}

const STATE_LABEL: Record<string, string> = {
  idle: "Recording is off",
  starting: "Starting…",
  recording: "Recording",
  recovering: "Recovering…",
  paused: "Paused",
  error: "Problem",
};

export function StatusDot({ state, className }: { state: string; className?: string }) {
  const color =
    state === "recording" ? "bg-good" : state === "paused" ? "bg-accent" : state === "error" ? "bg-bad" : state === "idle" ? "bg-faint" : "bg-warn";
  return <span className={clsx("inline-block h-2.5 w-2.5 rounded-full", color, className)} />;
}

export function TitleBar() {
  const { snap } = useStore();
  const win = getCurrentWindow();
  const [max, setMax] = useState(false);
  useEffect(() => {
    let un: (() => void) | undefined;
    const sync = () => void win.isMaximized().then(setMax).catch(() => {});
    sync();
    void win.onResized(sync).then((f) => (un = f));
    return () => un?.();
  }, [win]);
  const st = snap?.recorder;
  return (
    <div className="flex h-10 shrink-0 select-none items-center border-b border-line bg-ink pl-4" data-tauri-drag-region>
      <div className="pointer-events-none flex items-center gap-2.5">
        <Logo size={20} />
        <span className="font-display text-[14px] font-semibold tracking-tight">Rewind</span>
      </div>
      <div className="flex-1" data-tauri-drag-region />
      {st && (
        <div className="pointer-events-none mr-3 flex items-center gap-2 px-2 py-1 text-[12px] text-dim">
          <StatusDot state={st.state} />
          <span>{STATE_LABEL[st.state]}</span>
          {st.state === "recording" && <span className="text-faint">· {fmtSeconds(Math.round(st.bufferedSeconds))} buffered</span>}
        </div>
      )}
      <div className="flex h-full">
        <button aria-label="Minimize" onClick={() => void win.minimize()} className="grid w-12 place-items-center text-dim transition hover:bg-hover hover:text-text">
          <Minus size={15} />
        </button>
        <button aria-label="Maximize" onClick={() => void win.toggleMaximize()} className="grid w-12 place-items-center text-dim transition hover:bg-hover hover:text-text">
          {max ? <Copy size={12} /> : <Square size={12} />}
        </button>
        <button aria-label="Close" onClick={() => void win.close()} className="grid w-12 place-items-center text-dim transition hover:bg-bad/15 hover:text-bad">
          <X size={16} />
        </button>
      </div>
    </div>
  );
}

export type Page = "library" | "settings";

export function Sidebar({ page, setPage }: { page: Page; setPage: (p: Page) => void }) {
  const { snap, toast, refresh } = useStore();
  const st = snap?.recorder;
  const s = snap?.settings;
  const quick = (s?.hotkeys ?? []).filter((h) => h.enabled).slice(0, 4);
  const canSave = st?.state === "recording";
  const nav: { id: Page; label: string; icon: React.ReactNode; badge?: string }[] = [
    { id: "library", label: "Library", icon: <Film size={18} />, badge: snap ? String(snap.libraryCount) : undefined },
    { id: "settings", label: "Settings", icon: <SettingsIcon size={18} /> },
  ];
  return (
    <aside className="flex w-[232px] shrink-0 flex-col border-r border-line bg-ink p-3">
      <nav className="flex flex-col gap-1">
        {nav.map((n) => (
          <button
            key={n.id}
            aria-current={page === n.id ? "page" : undefined}
            onClick={() => setPage(n.id)}
            className={clsx(
              "group flex h-10 items-center gap-3 rounded-xl px-3 text-[13.5px] font-medium transition",
              page === n.id ? "bg-accent/15 text-text" : "text-dim hover:bg-hover hover:text-text",
            )}
          >
            <span className={clsx("transition", page === n.id && "text-accent")}>{n.icon}</span>
            {n.label}
            {n.badge && <span className="ml-auto text-xs tabular-nums text-dim">{n.badge}</span>}
          </button>
        ))}
      </nav>

      <div className="flex-1" />

      <div className="rounded-2xl border border-line bg-panel p-3.5">
        <div className="flex items-center gap-2">
          {st && <StatusDot state={st.state} />}
          <div className="text-[13px] font-semibold">{st ? STATE_LABEL[st.state] : "…"}</div>
        </div>
        {st && st.width > 0 && (
          <div className="mt-1 text-[12px] leading-snug text-dim">
            {fmtRes(st.width, st.height)} · {st.fps} FPS · {st.encoder.toUpperCase()}
            {st.state === "recording" && <> · {Math.round(st.bufferedSeconds)} s ready</>}
          </div>
        )}
        {st && (st.state === "recovering" || st.state === "error") && <div className="mt-1.5 text-[12px] leading-snug text-warn">{st.message}</div>}

        <div className="mt-3 grid gap-1.5">
          {quick.map((h) => (
            <button
              key={h.id}
              disabled={!canSave}
              onClick={() => {
                void api.triggerClip(h.id);
                toast({ kind: "info", title: h.postSeconds > 0 ? `Saving ${h.label.toLowerCase()} + ${h.postSeconds} s…` : `Saving ${h.label.toLowerCase()}…`, ttl: 2200 });
              }}
              className="group flex h-8 items-center justify-between rounded-lg border border-line bg-raised px-2.5 text-[12.5px] transition hover:border-accent hover:bg-hover disabled:hover:border-line"
            >
              <span className="flex items-center gap-1.5 truncate">
                <Zap size={13} className="text-accent" />
                {h.label}
                {h.postSeconds > 0 && <span className="text-faint">+{h.postSeconds}s</span>}
              </span>
              <kbd className="rounded bg-ink px-1.5 py-0.5 font-sans text-[10.5px] text-faint">{h.accelerator}</kbd>
            </button>
          ))}
          <Button
            size="sm"
            variant="secondary"
            disabled={!st || (st.state !== "recording" && st.state !== "paused")}
            icon={st?.state === "paused" ? <Play size={14} /> : <Pause size={14} />}
            onClick={async () => {
              try {
                await api.togglePause();
              } catch (e) {
                toast({ kind: "error", title: "Couldn't change recording", body: errText(e) });
              }
              refresh();
            }}
          >
            {st?.state === "paused" ? "Resume recording" : "Pause recording"}
          </Button>
        </div>
      </div>
    </aside>
  );
}

export function Banners({ goSettings, onSettings }: { goSettings: () => void; onSettings?: boolean }) {
  const { snap } = useStore();
  if (!snap) return null;
  const items: { tone: "bad" | "warn"; icon: React.ReactNode; text: React.ReactNode; action?: React.ReactNode }[] = [];
  const st = snap.recorder;
  if (!snap.caps.ffmpegPath && snap.caps.encoders.length === 0 && snap.recorder.state !== "starting") {
    items.push({ tone: "bad", icon: <CircleAlert size={16} />, text: "Rewind's recording engine (FFmpeg) was not found, so nothing can be recorded. Reinstalling Rewind fixes this." });
  }
  if (st.state === "error") items.push({ tone: "bad", icon: <CircleAlert size={16} />, text: st.message });
  if (st.state === "recovering") items.push({ tone: "warn", icon: <AlertTriangle size={16} />, text: <>Capture was interrupted: {st.message}</> });
  if (!snap.saveStorage.driveConnected)
    items.push({
      tone: "bad",
      icon: <HardDrive size={16} />,
      text: <>The save drive for <b>{snap.saveStorage.path}</b> isn't connected. Clips will not be saved until it's back (Rewind never saves somewhere else without asking).</>,
    });
  else if (!snap.saveStorage.writable && snap.saveStorage.message)
    items.push({ tone: "bad", icon: <HardDrive size={16} />, text: snap.saveStorage.message });
  else if (snap.saveStorage.freeBytes > 0 && snap.saveStorage.freeBytes < 3 * 1024 ** 3)
    items.push({ tone: "warn", icon: <HardDrive size={16} />, text: <>Only {snap.saveStorage.freeHuman} free on the save drive. Clips may fail to save soon.</> });
  const bad = snap.hotkeys.filter((h) => !h.registered);
  if (bad.length)
    items.push({
      tone: "warn",
      icon: <Keyboard size={16} />,
      text: <>{bad.length === 1 ? "A hotkey doesn't work" : `${bad.length} hotkeys don't work`}: {bad[0].message}</>,
      action: onSettings ? undefined : (
        <Button size="sm" variant="secondary" onClick={goSettings}>
          Fix in Settings
        </Button>
      ),
    });
  if (!items.length) return null;
  return (
    <div className="flex flex-col gap-2 px-6 pt-4">
      {items.map((it, i) => (
        <div
          key={i}
          className={clsx(
            "flex items-center gap-3 rounded-xl border px-4 py-2.5 text-[13px]",
            it.tone === "bad" ? "border-bad/35 bg-bad/[0.09] text-bad" : "border-warn/30 bg-warn/[0.08] text-warn",
          )}
        >
          <span className="shrink-0">{it.icon}</span>
          <div className="min-w-0 flex-1 leading-snug">{it.text}</div>
          {it.action}
        </div>
      ))}
    </div>
  );
}

function JobCard({ job }: { job: ClipJob }) {
  const total = job.postSeconds * 1000;
  const remaining = job.state.kind === "collecting" ? job.state.remainingMs : 0;
  const pct = total > 0 ? Math.min(100, Math.max(0, ((total - remaining) / total) * 100)) : 100;
  return (
    <div className="toast-in w-[300px] rounded-xl border border-line-strong bg-raised p-3.5 shadow-lg">
      <div className="flex items-center gap-2.5">
        <div className="grid h-8 w-8 place-items-center rounded-lg bg-raised">
          {job.state.kind === "collecting" ? <Zap size={15} className="text-accent" /> : <Spinner size={15} />}
        </div>
        <div className="min-w-0 flex-1">
          <div className="truncate text-[13px] font-semibold">
            {job.state.kind === "collecting" ? "Still recording your clip…" : "Saving your clip…"}
          </div>
          <div className="truncate text-[12px] text-dim">
            {job.game} · {fmtLen(job.preSeconds)}
            {job.postSeconds > 0 && ` + ${fmtLen(job.postSeconds)}`}
          </div>
        </div>
        {job.state.kind === "collecting" && <div className="text-[13px] font-semibold tabular-nums text-accent">{Math.ceil(remaining / 1000)}s</div>}
      </div>
      {job.state.kind === "collecting" && (
        <div className="mt-3 h-1.5 overflow-hidden rounded-sm bg-track">
          <div className="bg-accent h-full rounded-sm transition-all duration-300" style={{ width: `${pct}%` }} />
        </div>
      )}
    </div>
  );
}

export function Overlays() {
  const { jobs, toasts, dismissToast } = useStore();
  const active = jobs.filter((j) => j.state.kind === "collecting" || j.state.kind === "exporting");
  return (
    <div className="pointer-events-none fixed bottom-5 right-5 z-[95] flex flex-col items-end gap-2.5">
      {active.map((j) => (
        <JobCard key={j.id} job={j} />
      ))}
      {toasts.map((t) => (
        <div
          key={t.id}
          role="status"
          className="toast-in pointer-events-auto flex w-[340px] items-start gap-3 rounded-xl border border-line-strong bg-raised p-3.5 shadow-lg"
        >
          <span className="mt-0.5 shrink-0">
            {t.kind === "success" ? <CheckCircle2 size={18} className="text-good" /> : t.kind === "error" ? <CircleAlert size={18} className="text-bad" /> : <Zap size={18} className="text-accent" />}
          </span>
          <div className="min-w-0 flex-1">
            <div className="text-[13px] font-semibold">{t.title}</div>
            {t.body && <div className="mt-0.5 break-words text-[12.5px] leading-snug text-dim">{t.body}</div>}
            {t.action && (
              <button onClick={t.action.run} className="mt-1.5 text-[12.5px] font-semibold text-accent hover:underline">
                {t.action.label}
              </button>
            )}
          </div>
          <IconButton label="Dismiss" className="-mr-1.5 -mt-1.5 h-7 w-7" onClick={() => dismissToast(t.id)}>
            <X size={14} />
          </IconButton>
        </div>
      ))}
    </div>
  );
}
