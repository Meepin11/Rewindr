import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { applyTheme, previewTheme, themes, type Theme } from "../lib/theme";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Palette, AppWindow, Gamepad2, HardDrive, Keyboard, Library as LibraryIcon, Mic, Monitor as MonitorIcon, Plus, RefreshCw, Trash2, Video, Volume2, VolumeX, X, FolderOpen, Check, Layers, Eye, Cpu } from "lucide-react";
import { api, errText, type CleanupPlan, type ClipHotkey, type Monitor, type Settings, type ValidationIssue } from "../lib/api";
import { useStore } from "../lib/store";
import { clsx, fmtLen, fmtRes, fmtSize } from "../lib/format";
import { Badge, Button, IconButton, Notice, NumberInput, Row, Section, Segmented, Select, Slider, TextInput, Toggle, Spinner } from "../components/ui";

type Tab = "recording" | "replay" | "hotkeys" | "audio" | "monitors" | "storage" | "library" | "games" | "appearance" | "app";

const TABS: { id: Tab; label: string; icon: React.ReactNode }[] = [
  { id: "recording", label: "Recording", icon: <Video size={16} /> },
  { id: "replay", label: "Replay buffer", icon: <Layers size={16} /> },
  { id: "hotkeys", label: "Hotkeys", icon: <Keyboard size={16} /> },
  { id: "audio", label: "Audio", icon: <Volume2 size={16} /> },
  { id: "monitors", label: "Monitors", icon: <MonitorIcon size={16} /> },
  { id: "storage", label: "Storage", icon: <HardDrive size={16} /> },
  { id: "library", label: "Library", icon: <LibraryIcon size={16} /> },
  { id: "games", label: "Games", icon: <Gamepad2 size={16} /> },
  { id: "appearance", label: "Appearance", icon: <Palette size={16} /> },
  { id: "app", label: "Application", icon: <AppWindow size={16} /> },
];

function bitrateKbps(s: Settings, outH: number): number {
  const r = s.recording;
  if (r.quality === "custom") return r.customBitrateKbps;
  const base = r.quality === "low" ? 8000 : r.quality === "high" ? 24000 : 14000;
  const px = (outH / 1080) ** 2;
  return Math.max(2000, Math.round(base * px * (r.fps >= 60 ? 1 : 0.65) * (r.codec === "hevc" ? 0.7 : 1)));
}

export function SettingsPage() {
  const { snap, refresh, toast } = useStore();
  const [tab, setTab] = useState<Tab>("recording");
  const [draft, setDraft] = useState<Settings | null>(null);
  const [issues, setIssues] = useState<ValidationIssue[]>([]);
  const [saving, setSaving] = useState(false);
  const saved = snap?.settings;
  const savedTheme = saved?.app.theme;
  // Keep previews independent of periodic snapshots. Leaving Settings restores
  // the saved theme, including when a preview is still waiting for its first frame.
  useLayoutEffect(() => () => applyTheme(savedTheme), [savedTheme]);
  const dirty = useMemo(() => !!draft && !!saved && JSON.stringify(draft) !== JSON.stringify(saved), [draft, saved]);

  // Follow backend changes (e.g. monitor switch hotkey) while there is nothing unsaved.
  useEffect(() => {
    if (saved && (!draft || !dirty)) setDraft(saved);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [saved]);

  useEffect(() => {
    if (!draft) return;
    const t = window.setTimeout(() => {
      api.validate(draft).then(setIssues).catch(() => {});
    }, 150);
    return () => window.clearTimeout(t);
  }, [draft]);

  const update = useCallback((fn: (s: Settings) => void) => {
    setDraft((d) => {
      if (!d) return d;
      const n = structuredClone(d);
      fn(n);
      return n;
    });
  }, []);

  const save = async () => {
    if (!draft) return;
    setSaving(true);
    try {
      const r = await api.saveSettings(draft);
      if (!r.ok) {
        setIssues(r.issues);
        toast({ kind: "error", title: "Settings not saved", body: r.issues[0]?.message });
      } else {
        toast({ kind: "success", title: "Settings saved", ttl: 2200 });
        refresh();
      }
    } catch (e) {
      toast({ kind: "error", title: "Couldn't save settings", body: errText(e) });
    } finally {
      setSaving(false);
    }
  };

  if (!snap || !draft) {
    return <div className="grid h-full place-items-center"><Spinner size={22} /></div>;
  }

  const common = { s: draft, update, snap, issues };
  return (
    <div className="flex h-full min-h-0">
      <nav className="w-[200px] shrink-0 overflow-y-auto border-r border-line px-3 py-5">
        {TABS.map((t) => (
          <button
            key={t.id}
            aria-current={tab === t.id ? "page" : undefined}
            onClick={() => setTab(t.id)}
            className={clsx(
              "mb-0.5 flex h-9 w-full items-center gap-2.5 rounded-lg px-3 text-[13px] font-medium transition",
              tab === t.id ? "bg-accent/15 text-text" : "text-dim hover:bg-hover hover:text-text",
            )}
          >
            <span className={tab === t.id ? "text-accent" : ""}>{t.icon}</span>
            {t.label}
          </button>
        ))}
      </nav>
      <div className="relative min-w-0 flex-1">
        <div className="h-full overflow-y-auto px-6 pb-24 pt-5">
          <div className="mx-auto max-w-[820px]">
            {tab === "recording" && <RecordingTab {...common} />}
            {tab === "replay" && <ReplayTab {...common} />}
            {tab === "hotkeys" && <HotkeysTab {...common} />}
            {tab === "audio" && <AudioTab {...common} />}
            {tab === "monitors" && <MonitorsTab {...common} />}
            {tab === "storage" && <StorageTab {...common} />}
            {tab === "library" && <LibraryTab {...common} />}
            {tab === "games" && <GamesTab {...common} />}
            {tab === "appearance" && <AppearanceTab {...common} />}
            {tab === "app" && <AppTab {...common} />}
          </div>
        </div>
        {(dirty || issues.length > 0) && (
          <div className="toast-in absolute inset-x-6 bottom-5 mx-auto flex max-w-[820px] items-center gap-4 rounded-2xl border border-line-strong bg-raised px-5 py-3 shadow-lg">
            <div className="min-w-0 flex-1 text-[13px]">
              {issues.length > 0 ? (
                <span className="text-bad">{issues[0].message}{issues.length > 1 && ` (+${issues.length - 1} more)`}</span>
              ) : (
                <span className="text-dim">You have unsaved changes.</span>
              )}
            </div>
            <Button variant="ghost" onClick={(event) => {
              if (saved && savedTheme !== draft.app.theme) previewTheme(saved.app.theme, event.currentTarget);
              setDraft(saved ?? null);
            }} disabled={!dirty}>Discard</Button>
            <Button variant="primary" onClick={() => void save()} disabled={!dirty || issues.length > 0 || saving} icon={saving ? <Spinner size={14} /> : <Check size={15} />}>
              Save changes
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}

interface TabProps {
  s: Settings;
  update: (fn: (s: Settings) => void) => void;
  snap: NonNullable<ReturnType<typeof useStore>["snap"]>;
  issues: ValidationIssue[];
}

function PageTitle({ title, sub }: { title: string; sub: string }) {
  return (
    <div className="mb-4">
      <h2 className="font-display text-2xl font-semibold tracking-tight">{title}</h2>
      <p className="mt-1 text-[13.5px] text-dim">{sub}</p>
    </div>
  );
}

// ------------------------------------------------------------------ Recording

function RecordingTab({ s, update, snap }: TabProps) {
  const mon = snap.monitors.find((m) => m.id === (s.recording.monitorId || snap.activeMonitorId)) ?? snap.monitors.find((m) => m.primary) ?? snap.monitors[0];
  const caps = snap.caps;
  const enc = (id: string) => caps.encoders.find((e) => e.id === id);
  const hevcAny = caps.encoders.some((e) => e.id !== "cpu" && e.hevc);
  const resOpts = [
    { v: "auto", label: mon ? `Auto — ${mon.width}×${mon.height} (native)` : "Auto (native)", h: 0 },
    { v: "720p", label: "720p  (1280×720)", h: 720 },
    { v: "1080p", label: "1080p  (1920×1080)", h: 1080 },
    { v: "1440p", label: "1440p  (2560×1440)", h: 1440 },
    { v: "2160p", label: "4K  (3840×2160)", h: 2160 },
  ];
  const outH = s.recording.resolution === "auto" || !mon ? mon?.height ?? 1080 : Math.min(mon.height, resOpts.find((r) => r.v === s.recording.resolution)?.h ?? 1080);
  const kbps = bitrateKbps(s, outH);
  const perMin = (kbps * 1000 * 60) / 8 / 1024 / 1024;
  const scaled = !!mon && s.recording.resolution !== "auto" && outH < mon.height;
  const tooBig = !!mon && (resOpts.find((r) => r.v === s.recording.resolution)?.h ?? 0) > mon.height;
  return (
    <>
      <PageTitle title="Recording" sub="Video quality for the replay buffer and your clips." />
      {snap.notes.length > 0 && (
        <div className="mb-5 grid gap-2">
          {snap.notes.map((n, i) => <Notice key={i} tone="warn">{n}</Notice>)}
        </div>
      )}
      <Section title="Video">
        <Row label="Resolution" hint={mon ? `Based on Monitor ${mon.number} (${mon.width}×${mon.height}). Options larger than your screen are turned off — Rewind never fakes higher resolution.` : undefined}>
          <Select
            width="w-72"
            value={s.recording.resolution}
            onChange={(v) => update((d) => { d.recording.resolution = v; })}
            options={resOpts.map((r) => ({ value: r.v, label: r.label, disabled: r.h > 0 && !!mon && r.h > mon.height, hint: r.h > 0 && !!mon && r.h > mon.height ? "(screen too small)" : "" }))}
          />
        </Row>
        {scaled && (
          <>
            <Row
              label="Resize on the graphics card"
              hint="Shrinks each frame on your GPU, which costs your games almost nothing. Turn off only if you see video problems — the CPU then does the resizing (roughly one CPU core)."
            >
              <Toggle checked={s.recording.gpuResize} onChange={(v) => update((d) => { d.recording.gpuResize = v; })} label="Resize on the graphics card" />
            </Row>
            <div className="px-5 py-3">
              <Notice tone={s.recording.gpuResize ? "info" : "warn"}>
                {s.recording.gpuResize ? (
                  <>Recording at {fmtRes(0, outH)} on a {mon?.width}×{mon?.height} screen. The picture is resized by your graphics card. Choosing <b>Auto (native)</b> is still the lightest option.</>
                ) : (
                  <>With GPU resizing off, your CPU resizes every frame. {mon && mon.height >= 2160 && s.recording.fps === 60 && "At 4K 60 FPS the CPU may not keep up. "}For the lightest load on your games, turn GPU resizing back on or choose <b>Auto (native)</b>.</>
                )}
              </Notice>
            </div>
          </>
        )}
        {tooBig && <div className="px-5 py-3"><Notice tone="bad">This monitor can't record that resolution. Rewind will use {mon?.width}×{mon?.height} instead.</Notice></div>}
        <Row label="Frame rate" hint={mon && mon.refreshHz && mon.refreshHz < s.recording.fps ? `Monitor ${mon.number} refreshes at ${mon.refreshHz} Hz, so extra frames can't be captured.` : "60 FPS is smoother; 30 FPS makes smaller files."}>
          <Segmented value={s.recording.fps} onChange={(v) => update((d) => { d.recording.fps = v; })} options={[{ value: 30, label: "30 FPS" }, { value: 60, label: "60 FPS" }]} />
        </Row>
        <Row label="Quality" hint={`Estimated ${Math.round(kbps / 1000)} Mbps — about ${perMin.toFixed(0)} MB per minute of footage.`}>
          <Segmented
            value={s.recording.quality}
            onChange={(v) => update((d) => { d.recording.quality = v; })}
            options={[{ value: "low", label: "Small" }, { value: "balanced", label: "Balanced" }, { value: "high", label: "High" }, { value: "custom", label: "Custom" }]}
          />
        </Row>
        {s.recording.quality === "custom" && (
          <Row label="Custom bitrate" hint="Higher = sharper video and bigger files. 1,000 – 150,000 kbps.">
            <NumberInput value={s.recording.customBitrateKbps} min={1000} max={150000} suffix="kbps" width="w-36" onChange={(v) => update((d) => { d.recording.customBitrateKbps = v; })} />
          </Row>
        )}
        <Row label="Show mouse cursor"><Toggle checked={s.recording.captureCursor} onChange={(v) => update((d) => { d.recording.captureCursor = v; })} label="Show mouse cursor" /></Row>
      </Section>

      <Section title="Encoder" description="Your graphics card does the encoding, so your game keeps its performance.">
        <Row
          label="Hardware encoder"
          hint={caps.encoders.filter((e) => e.id !== "cpu").length === 0 ? "No GPU encoder was found — Rewind will use the CPU, which costs game performance." : "Auto picks the best encoder on this PC."}
        >
          <Select
            width="w-72"
            value={s.recording.encoder}
            onChange={(v) => update((d) => { d.recording.encoder = v; })}
            options={[
              { value: "auto", label: "Auto (recommended)" },
              ...[
                ["nvenc", "NVIDIA NVENC"],
                ["amf", "AMD AMF"],
                ["qsv", "Intel Quick Sync"],
                ["cpu", "CPU (x264) — heavy on games"],
              ].map(([id, label]) => ({ value: id, label, disabled: !enc(id), hint: enc(id) ? "" : "(not found on this PC)" })),
            ]}
          />
        </Row>
        <Row label="Video format" hint={hevcAny ? "HEVC makes ~30% smaller files at the same quality, but some apps can't open it." : "HEVC hardware encoding wasn't found on this PC."}>
          <Segmented value={s.recording.codec} onChange={(v) => update((d) => { d.recording.codec = v; })} options={[{ value: "h264", label: "H.264 (compatible)" }, { value: "hevc", label: "HEVC (smaller)", disabled: !hevcAny }]} />
        </Row>
        <Row label="File type" hint="MP4 plays everywhere. MKV is also finalized safely by Rewind and keeps working with more editors.">
          <Segmented value={s.recording.container} onChange={(v) => update((d) => { d.recording.container = v; })} options={[{ value: "mp4", label: "MP4" }, { value: "mkv", label: "MKV" }]} />
        </Row>
        <div className="flex items-center gap-2 px-5 py-3 text-[12.5px] text-dim">
          <Cpu size={14} /> Detected: {caps.encoders.filter((e) => e.id !== "cpu").map((e) => `${e.label} (${[e.h264 && "H.264", e.hevc && "HEVC"].filter(Boolean).join(", ")})`).join(" · ") || "no GPU encoder"}
        </div>
      </Section>
    </>
  );
}

// ------------------------------------------------------------------ Replay buffer

function ReplayTab({ s, update, snap }: TabProps) {
  const st = snap.recorder;
  const maxPre = Math.max(0, ...s.hotkeys.filter((h) => h.enabled).map((h) => h.preSeconds));
  const mon = snap.monitors.find((m) => m.id === snap.activeMonitorId) ?? snap.monitors[0];
  const outH = s.recording.resolution === "auto" || !mon ? mon?.height ?? 1080 : Math.min(mon.height, { "720p": 720, "1080p": 1080, "1440p": 1440, "2160p": 2160 }[s.recording.resolution] ?? 1080);
  const gb = (bitrateKbps(s, outH) * 1000 * (maxPre + 10)) / 8 / 1024 ** 3;
  return (
    <>
      <PageTitle title="Replay buffer" sub="Rewind records quietly in the background so you can save what just happened." />
      <Section title="Instant replay">
        <Row label="Record in the background" hint="When on, Rewind keeps the most recent footage ready. Closing the window doesn't stop it — it keeps running from the tray.">
          <Toggle checked={s.recording.recordingEnabled} onChange={(v) => update((d) => { d.recording.recordingEnabled = v; })} label="Record in the background" />
        </Row>
        <Row label="How much is kept" hint="Set by your longest enabled hotkey. Change it on the Hotkeys page.">
          <div className="text-right"><div className="text-lg font-semibold tabular-nums">{fmtLen(maxPre)}</div><div className="text-[12px] text-dim">≈ {gb.toFixed(1)} GB of temporary disk space</div></div>
        </Row>
        <Row label="Current status" hint={st.message}>
          <div className="flex items-center gap-2">
            <Badge tone={st.state === "recording" ? "good" : st.state === "error" ? "bad" : st.state === "paused" ? "neutral" : "warn"}>{st.state}</Badge>
            {st.state === "recording" && <span className="text-[13px] tabular-nums text-dim">{Math.round(st.bufferedSeconds)} s buffered</span>}
          </div>
        </Row>
        {st.restarts > 0 && <Row label="Capture restarts this session" hint="Rewind recovers automatically when capture is interrupted (display changes, sleep, driver resets)."><span className="tabular-nums">{st.restarts}</span></Row>}
      </Section>
      <Notice tone="info">
        The buffer lives on disk, not in memory, so long gaming sessions don't use your RAM. Old footage is deleted automatically as new footage arrives. If you switch monitors or capture restarts, the buffer starts fresh — a clip never silently mixes footage from different screens.
      </Notice>
    </>
  );
}

// ------------------------------------------------------------------ Hotkeys

const KEY_MAP: Record<string, string> = {
  Space: "Space", Tab: "Tab", Enter: "Enter", Backspace: "Backspace", Delete: "Delete", Insert: "Insert", Home: "Home", End: "End",
  PageUp: "PageUp", PageDown: "PageDown", ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right",
  PrintScreen: "PrintScreen", ScrollLock: "ScrollLock", Pause: "Pause", NumLock: "NumLock", CapsLock: "CapsLock",
};

function eventToAccelerator(e: KeyboardEvent): string | null {
  const code = e.code;
  let key: string | null = null;
  if (/^F([1-9]|1\d|2[0-4])$/.test(code)) key = code;
  else if (/^Key[A-Z]$/.test(code)) key = code.slice(3);
  else if (/^Digit[0-9]$/.test(code)) key = code.slice(5);
  else if (/^Numpad[0-9]$/.test(code)) key = `Num${code.slice(6)}`;
  else if (KEY_MAP[code]) key = KEY_MAP[code];
  if (!key) return null;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Meta"].filter(Boolean) as string[];
  return [...mods, key].join("+");
}

export function HotkeyInput({ value, onChange, invalid }: { value: string; onChange: (v: string) => void; invalid?: boolean }) {
  const [listening, setListening] = useState(false);
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!listening) return;
    const down = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") return setListening(false);
      if (e.key === "Backspace" || e.key === "Delete") {
        onChange("");
        return setListening(false);
      }
      const acc = eventToAccelerator(e);
      if (acc) {
        onChange(acc);
        setListening(false);
      }
    };
    const blur = () => setListening(false);
    window.addEventListener("keydown", down, true);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("keydown", down, true);
      window.removeEventListener("blur", blur);
    };
  }, [listening, onChange]);
  return (
    <button
      ref={ref}
      onClick={() => setListening(true)}
      onBlur={() => setListening(false)}
      title="Click, then press the keys you want. Backspace clears."
      className={clsx(
        "flex h-9 w-44 items-center justify-center rounded-lg border text-[13px] font-medium transition",
        listening ? "border-accent bg-accent/10 text-accent" : invalid ? "border-bad/60 bg-bad/10 text-bad" : "border-line-strong bg-ink text-text hover:border-accent",
      )}
    >
      {listening ? "Press keys…" : value ? value.split("+").map((k, i) => <kbd key={i} className="mx-0.5 rounded bg-raised px-1.5 py-0.5 font-sans text-[12px]">{k}</kbd>) : <span className="text-faint">Not set</span>}
    </button>
  );
}

const PRE_PRESETS = [15, 30, 45, 60, 90, 120, 180, 300, 600];
const POST_PRESETS = [0, 5, 10, 15, 30, 60];

function DurationPicker({ value, presets, onChange, max, zeroLabel }: { value: number; presets: number[]; onChange: (v: number) => void; max: number; zeroLabel?: string }) {
  const isPreset = presets.includes(value);
  const [custom, setCustom] = useState(!isPreset);
  return (
    <div className="flex items-center gap-2">
      <Select
        width="w-32"
        value={custom ? "custom" : value}
        onChange={(v) => {
          if (v === "custom") setCustom(true);
          else { setCustom(false); onChange(Number(v)); }
        }}
        options={[...presets.map((p) => ({ value: p as string | number, label: p === 0 ? zeroLabel ?? "None" : fmtLen(p) })), { value: "custom", label: "Custom…" }]}
      />
      {custom && <NumberInput value={value} min={zeroLabel ? 0 : 1} max={max} suffix="sec" width="w-24" onChange={onChange} />}
    </div>
  );
}

function HotkeysTab({ s, update, snap, issues }: TabProps) {
  const statusFor = (id: string) => snap.hotkeys.find((h) => h.id === id);
  const issueFor = (field: string) => issues.find((i) => i.field === field);
  const voiceIss = (i: number) => issueFor(`hotkeys.${i}.voice`);
  const add = () =>
    update((d) => {
      d.hotkeys.push({ id: `hk-${Date.now().toString(36)}`, label: "New clip", accelerator: "", preSeconds: 60, postSeconds: 0, enabled: true, voicePhrase: "" } as ClipHotkey);
    });
  return (
    <>
      <PageTitle title="Hotkeys" sub="Press a shortcut anywhere — even in a game — to save the last few moments as a clip." />
      <Section title="Voice commands">
        <Row
          label="Save clips by voice"
          hint={
            <>
              Say the phrase you set on a hotkey below (for example “clip that”) and Rewind saves that clip. It listens through your Windows default microphone, entirely on this PC: nothing is recorded or sent anywhere.
              {s.app.voiceCommands && snap.voiceActive && !snap.voiceNote && <span className="mt-1 flex items-center gap-1.5 text-good"><Check size={13} /> Listening</span>}
              {s.app.voiceCommands && snap.voiceNote && <span className="mt-1 block text-warn">{snap.voiceNote}</span>}
            </>
          }
        >
          <Toggle checked={s.app.voiceCommands} onChange={(v) => update((d) => { d.app.voiceCommands = v; })} label="Voice commands" />
        </Row>
      </Section>
      <div className="mb-4 grid gap-3">
        {s.hotkeys.map((h, i) => {
          const st = statusFor(h.id);
          const iss = issueFor(`hotkeys.${i}`);
          return (
            <div key={h.id} className={clsx("rounded-card border p-4 transition", h.enabled ? "bg-panel" : "bg-ink", iss ? "border-bad" : "border-line")}>
              <div className="flex flex-wrap items-center gap-4">
                <Toggle checked={h.enabled} onChange={(v) => update((d) => { d.hotkeys[i].enabled = v; })} label="Enable hotkey" />
                <TextInput
                  className="w-44"
                  value={h.label}
                  aria-label="Name"
                  placeholder="Name"
                  onChange={(e) => update((d) => { d.hotkeys[i].label = e.target.value; })}
                />
                <HotkeyInput value={h.accelerator} invalid={!!iss} onChange={(v) => update((d) => { d.hotkeys[i].accelerator = v; })} />
                <div className="flex-1" />
                <IconButton label="Remove hotkey" onClick={() => update((d) => { d.hotkeys.splice(i, 1); })}>
                  <Trash2 size={16} />
                </IconButton>
              </div>
              <div className="mt-4 grid grid-cols-1 gap-4 sm:grid-cols-2">
                <div>
                  <div className="mb-1.5 text-[12px] font-medium text-dim">Save the previous</div>
                  <DurationPicker value={h.preSeconds} presets={PRE_PRESETS} max={1800} onChange={(v) => update((d) => { d.hotkeys[i].preSeconds = v; if (!d.hotkeys[i].label || /^Last /.test(d.hotkeys[i].label)) d.hotkeys[i].label = `Last ${fmtLen(v)}`; })} />
                </div>
                <div>
                  <div className="mb-1.5 text-[12px] font-medium text-dim">…and keep recording after the key press</div>
                  <DurationPicker value={h.postSeconds} presets={POST_PRESETS} max={600} zeroLabel="No extra time" onChange={(v) => update((d) => { d.hotkeys[i].postSeconds = v; })} />
                </div>
              </div>
              <div className="mt-4 flex flex-wrap items-center gap-3">
                <Mic size={15} className="text-accent" />
                <div className="text-[12px] font-medium text-dim">Voice command</div>
                <TextInput
                  className="w-72"
                  value={h.voicePhrase ?? ""}
                  aria-label="Voice command phrase"
                  placeholder="e.g. clip that"
                  onChange={(e) => update((d) => { d.hotkeys[i].voicePhrase = e.target.value; })}
                />
              </div>
              {voiceIss(i) && <div className="mt-2 text-[12.5px] text-bad">{voiceIss(i)?.message}</div>}
              <div className="mt-3 text-[12.5px] text-dim">
                Pressing <b className="text-text">{h.accelerator || "—"}</b> saves <b className="text-text">{fmtLen(h.preSeconds)}</b> before the press{h.postSeconds > 0 ? <> and <b className="text-text">{fmtLen(h.postSeconds)}</b> after it, as one clip</> : ""}.
              </div>
              {iss && <div className="mt-2 text-[12.5px] text-bad">{iss.message}</div>}
              {!iss && h.enabled && st && !st.registered && <div className="mt-2 text-[12.5px] text-warn">{st.message}</div>}
              {!iss && h.enabled && st?.registered && <div className="mt-2 flex items-center gap-1.5 text-[12.5px] text-good"><Check size={13} /> Active</div>}
            </div>
          );
        })}
      </div>
      <Button icon={<Plus size={15} />} onClick={add}>Add a hotkey</Button>

      <div className="mt-8" />
      <Section title="Other shortcuts">
        <Row label="Pause / resume recording" hint="Stops capturing completely until you press it again.">
          <HotkeyInput value={s.pauseHotkey} invalid={!!issueFor("pauseHotkey")} onChange={(v) => update((d) => { d.pauseHotkey = v; })} />
        </Row>
        <Row label="Switch recording monitor" hint="Cycles through your monitors. The replay buffer restarts when you switch.">
          <HotkeyInput value={s.switchMonitorHotkey} invalid={!!issueFor("switchMonitorHotkey")} onChange={(v) => update((d) => { d.switchMonitorHotkey = v; })} />
        </Row>
      </Section>
      <Notice tone="info">
        Active means Windows registered the shortcut. If a game misses a press, check for a conflicting game or overlay binding and compare the game’s and Rewind’s administrator status. Try a different shortcut or borderless mode. Check the Library for the clip, since fullscreen games can hide the banner.
      </Notice>
    </>
  );
}

// ------------------------------------------------------------------ Audio

function Meter({ level }: { level: number }) {
  const pct = Math.min(100, Math.sqrt(level) * 100);
  return (
    <div className="h-2 w-full overflow-hidden rounded-sm bg-track">
      <div className={clsx("h-full rounded-sm transition-[width] duration-75", pct > 92 ? "bg-bad" : "bg-good")} style={{ width: `${pct}%` }} />
    </div>
  );
}

function AudioTab({ s, update, snap }: TabProps) {
  const [lv, setLv] = useState<[number, number]>([0, 0]);
  const [mute, setMuteState] = useState<[boolean, boolean]>([false, false]);
  const devs = snap.audioDevices;
  useEffect(() => {
    if (snap.recorder.state !== "recording") return;
    let alive = true;
    const t = window.setInterval(() => {
      api.audioLevels().then((l) => alive && setLv((p) => [Math.max(l[0], p[0] * 0.8), Math.max(l[1], p[1] * 0.8)])).catch(() => {});
    }, 90);
    return () => { alive = false; window.clearInterval(t); };
  }, [snap.recorder.state]);
  const setMute = (sys: boolean, mic: boolean) => { setMuteState([sys, mic]); void api.setMute(sys, mic); };
  return (
    <>
      <PageTitle title="Audio" sub="Choose what ends up in your clips." />
      <Section title="Game & system sound" description="Everything you hear: the game, Discord, music.">
        <Row label="Record system audio"><Toggle checked={s.audio.systemEnabled} onChange={(v) => update((d) => { d.audio.systemEnabled = v; })} label="Record system audio" /></Row>
        {s.audio.systemEnabled && (
          <>
            <Row label="Playback device" hint="The speakers or headset to capture.">
              <Select width="w-80" value={s.audio.systemDevice} onChange={(v) => update((d) => { d.audio.systemDevice = v; })}
                options={[{ value: "", label: `Windows default${devs.outputs.find((o) => o.isDefault) ? ` — ${devs.outputs.find((o) => o.isDefault)!.name}` : ""}` }, ...devs.outputs.map((o) => ({ value: o.id, label: o.name }))]} />
            </Row>
            <Row label="Volume" stack>
              <div className="flex items-center gap-4">
                <Slider label="System volume" value={Math.round(s.audio.systemVolume * 100)} min={0} max={200} step={5} onChange={(v) => update((d) => { d.audio.systemVolume = v / 100; })} />
                <span className="w-12 text-right text-[13px] tabular-nums text-dim">{Math.round(s.audio.systemVolume * 100)}%</span>
                <IconButton label={mute[0] ? "Unmute" : "Mute system audio"} onClick={() => setMute(!mute[0], mute[1])}>{mute[0] ? <VolumeX size={16} className="text-bad" /> : <Volume2 size={16} />}</IconButton>
              </div>
              <div className="mt-2"><Meter level={lv[0]} /></div>
            </Row>
          </>
        )}
      </Section>

      <Section title="Microphone" description="Your voice. Off by default so private conversations aren't recorded by accident.">
        <Row label="Record microphone"><Toggle checked={s.audio.micEnabled} onChange={(v) => update((d) => { d.audio.micEnabled = v; })} label="Record microphone" /></Row>
        {s.audio.micEnabled && (
          <>
            <Row label="Microphone">
              <Select width="w-80" value={s.audio.micDevice} onChange={(v) => update((d) => { d.audio.micDevice = v; })}
                options={[{ value: "", label: `Windows default${devs.inputs.find((o) => o.isDefault) ? ` — ${devs.inputs.find((o) => o.isDefault)!.name}` : ""}` }, ...devs.inputs.map((o) => ({ value: o.id, label: o.name }))]} />
            </Row>
            <Row label="Volume" stack>
              <div className="flex items-center gap-4">
                <Slider label="Microphone volume" value={Math.round(s.audio.micVolume * 100)} min={0} max={200} step={5} onChange={(v) => update((d) => { d.audio.micVolume = v / 100; })} />
                <span className="w-12 text-right text-[13px] tabular-nums text-dim">{Math.round(s.audio.micVolume * 100)}%</span>
                <IconButton label={mute[1] ? "Unmute microphone" : "Mute microphone"} onClick={() => setMute(mute[0], !mute[1])}>{mute[1] ? <VolumeX size={16} className="text-bad" /> : <Mic size={16} />}</IconButton>
              </div>
              <div className="mt-2"><Meter level={lv[1]} /></div>
            </Row>
          </>
        )}
      </Section>
      {(mute[0] || mute[1]) && <Notice tone="warn" className="mb-6">Muted with the speaker/mic buttons lasts until capture restarts. To turn a source off for good, use its switch above.</Notice>}

      <Section title="Tracks & sync">
        <Row label="How audio is saved" hint={s.audio.systemEnabled && s.audio.micEnabled ? "Each clip contains a mixed track (what players play) plus separate Game and Microphone tracks, so you can fix levels in an editor. Nothing is played twice." : "One audio track."}>
          <Badge tone="accent">{s.audio.systemEnabled && s.audio.micEnabled ? "3 tracks" : s.audio.systemEnabled || s.audio.micEnabled ? "1 track" : "No audio"}</Badge>
        </Row>
        <Row label="Sync adjustment" hint="Rewind lines audio up with video automatically. If you ever notice a delay, nudge it here. Positive values delay the audio." stack>
          <div className="flex items-center gap-4">
            <Slider label="Audio sync adjustment" value={s.audio.syncOffsetMs} min={-300} max={300} step={10} onChange={(v) => update((d) => { d.audio.syncOffsetMs = v; })} />
            <span className="w-20 text-right text-[13px] tabular-nums text-dim">{s.audio.syncOffsetMs > 0 ? "+" : ""}{s.audio.syncOffsetMs} ms</span>
            <Button size="sm" variant="ghost" onClick={() => update((d) => { d.audio.syncOffsetMs = 0; })}>Reset</Button>
          </div>
        </Row>
      </Section>
    </>
  );
}

// ------------------------------------------------------------------ Monitors

function MonitorMap({ monitors, activeId, onPick }: { monitors: Monitor[]; activeId: string; onPick: (id: string) => void }) {
  if (!monitors.length) return null;
  const minX = Math.min(...monitors.map((m) => m.x));
  const minY = Math.min(...monitors.map((m) => m.y));
  const maxX = Math.max(...monitors.map((m) => m.x + m.width));
  const maxY = Math.max(...monitors.map((m) => m.y + m.height));
  const W = maxX - minX;
  const H = maxY - minY;
  const scale = Math.min(560 / W, 180 / H);
  return (
    <div className="relative mx-auto my-2" style={{ width: W * scale, height: H * scale }}>
      {monitors.map((m) => {
        const on = m.id === activeId;
        return (
          <button
            key={m.id}
            onClick={() => onPick(m.id)}
            style={{ left: (m.x - minX) * scale, top: (m.y - minY) * scale, width: m.width * scale - 4, height: m.height * scale - 4 }}
            className={clsx(
              "absolute grid place-items-center rounded-lg border-2 text-center transition",
              on ? "border-accent bg-accent/15" : "border-line-strong bg-raised hover:border-accent",
            )}
          >
            <div>
              <div className="font-display text-2xl font-bold">{m.number}</div>
              <div className="text-[11px] text-dim">{m.width}×{m.height}</div>
              {on && <div className="mt-0.5 text-[10.5px] font-semibold uppercase tracking-wider text-accent">Recording</div>}
            </div>
          </button>
        );
      })}
    </div>
  );
}

function MonitorsTab({ s, update, snap }: TabProps) {
  const { toast } = useStore();
  const [previews, setPreviews] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState<string>("");
  const active = s.recording.monitorId || snap.activeMonitorId;
  const showPreview = async (id: string) => {
    setBusy(id);
    try {
      const p = await api.monitorPreview(id);
      setPreviews((x) => ({ ...x, [id]: p }));
    } catch (e) {
      toast({ kind: "error", title: "No preview", body: errText(e) });
    } finally {
      setBusy("");
    }
  };
  const missing = s.recording.monitorId && !snap.monitors.some((m) => m.id === s.recording.monitorId);
  return (
    <>
      <PageTitle title="Monitors" sub="Pick which screen Rewind records. Detected live from Windows." />
      {missing && <Notice tone="warn" className="mb-5">The monitor you chose ({s.recording.monitorId}) isn't connected right now, so Rewind is recording your primary monitor. It switches back automatically when the monitor returns.</Notice>}
      <Section title="Recording monitor">
        <Row label="Monitor to record" hint="Changing this takes effect right away — no restart needed. The replay buffer resets so clips never mix footage from two screens.">
          <Select
            width="w-96"
            value={s.recording.monitorId}
            onChange={(v) => update((d) => { d.recording.monitorId = v; })}
            options={[
              { value: "", label: "Primary monitor (automatic)" },
              ...snap.monitors.map((m) => ({ value: m.id, label: `Monitor ${m.number} — ${m.width}×${m.height} — ${m.refreshHz} Hz${m.primary ? "  (primary)" : ""}` })),
            ]}
          />
        </Row>
        <div className="px-5 py-4"><MonitorMap monitors={snap.monitors} activeId={active} onPick={(id) => update((d) => { d.recording.monitorId = id; })} /></div>
      </Section>

      <div className="grid gap-3 sm:grid-cols-2">
        {snap.monitors.map((m) => (
          <div key={m.id} className={clsx("overflow-hidden rounded-card border bg-panel", m.id === active ? "border-accent" : "border-line")}>
            <div className="relative aspect-video bg-ink">
              {previews[m.id] ? <img src={previews[m.id]} alt={`Monitor ${m.number} preview`} className="h-full w-full object-cover" /> : (
                <div className="grid h-full place-items-center">
                  <Button size="sm" onClick={() => void showPreview(m.id)} icon={busy === m.id ? <Spinner size={14} /> : <Eye size={14} />}>Preview this monitor</Button>
                </div>
              )}
              {previews[m.id] && (
                <button onClick={() => void showPreview(m.id)} className="absolute right-2 top-2 grid h-8 w-8 place-items-center rounded-lg bg-panel text-dim hover:bg-hover hover:text-text" aria-label="Refresh preview"><RefreshCw size={14} /></button>
              )}
            </div>
            <div className="flex items-center justify-between gap-3 px-4 py-3">
              <div className="min-w-0">
                <div className="truncate text-[13.5px] font-semibold">Monitor {m.number} — {m.width}×{m.height} — {m.refreshHz} Hz</div>
                <div className="truncate text-[12px] text-dim">{m.name} · {m.adapter}</div>
              </div>
              <div className="flex shrink-0 flex-col items-end gap-1">
                {m.primary && <Badge>Primary</Badge>}
                {m.id === active && <Badge tone="accent">Recording</Badge>}
              </div>
            </div>
          </div>
        ))}
      </div>
    </>
  );
}

// ------------------------------------------------------------------ Storage

async function pickFolder(current: string): Promise<string | null> {
  const r = await openDialog({ directory: true, multiple: false, defaultPath: current || undefined, title: "Choose a folder" });
  return typeof r === "string" ? r : null;
}

function DriveBar({ info }: { info: { freeBytes: number; totalBytes: number; freeHuman: string } }) {
  if (!info.totalBytes) return null;
  const used = ((info.totalBytes - info.freeBytes) / info.totalBytes) * 100;
  return (
    <div className="mt-2">
      <div className="h-1.5 overflow-hidden rounded-sm bg-track"><div className={clsx("h-full rounded-sm", used > 92 ? "bg-bad" : "bg-accent")} style={{ width: `${used}%` }} /></div>
      <div className="mt-1 text-[12px] text-dim">{info.freeHuman} free of {fmtSize(info.totalBytes)}</div>
    </div>
  );
}

function StorageTab({ s, update, snap, issues }: TabProps) {
  const { toast } = useStore();
  const [saveInfo, setSaveInfo] = useState(snap.saveStorage);
  const [bufInfo, setBufInfo] = useState(snap.bufferStorage);
  const saveDir = s.storage.saveDir || snap.effectiveSaveDir;
  const bufDir = s.storage.tempDir || snap.effectiveBufferDir;
  useEffect(() => { api.storageInfo(saveDir).then(setSaveInfo).catch(() => {}); }, [saveDir]);
  useEffect(() => { api.storageInfo(bufDir).then(setBufInfo).catch(() => {}); }, [bufDir]);
  const browse = async (cur: string, set: (p: string) => void) => {
    try {
      const p = await pickFolder(cur);
      if (p) set(p);
    } catch (e) {
      toast({ kind: "error", title: "Couldn't open the folder picker", body: errText(e) });
    }
  };
  return (
    <>
      <PageTitle title="Storage" sub="Where your clips and the temporary replay buffer live." />
      <Section title="Clips folder" description="Any folder on any drive, including external drives. Rewind creates a sub-folder for each game inside it.">
        <Row label="Save clips to" stack>
          <div className="flex items-center gap-2">
            <TextInput readOnly value={saveDir} className="flex-1" />
            <Button onClick={() => void browse(saveDir, (p) => update((d) => { d.storage.saveDir = p; }))} icon={<FolderOpen size={15} />}>Browse…</Button>
            <Button variant="ghost" onClick={() => void api.openFolder(saveDir)}>Open</Button>
          </div>
          <DriveBar info={saveInfo} />
          {!saveInfo.driveConnected && <div className="mt-2 text-[12.5px] text-bad">{saveInfo.message}</div>}
          {saveInfo.driveConnected && !saveInfo.writable && <div className="mt-2 text-[12.5px] text-bad">{saveInfo.message ?? "Rewind can't write here."}</div>}
          {saveInfo.driveConnected && saveInfo.writable && <div className="mt-2 flex items-center gap-1.5 text-[12.5px] text-good"><Check size={13} /> Ready to save</div>}
        </Row>
        <div className="px-5 py-3 text-[12.5px] leading-snug text-dim">
          If this drive is unplugged, Rewind tells you instead of quietly saving somewhere else. Videos already in this folder (from Medal, OBS, anything) show up in your Library; Rewind never moves or renames them.
        </div>
      </Section>
      <AutoDeleteSection s={s} update={update} snap={snap} issues={issues} />
      <Section title="Replay buffer folder" description="Temporary footage lives here while recording and is deleted automatically. A fast SSD is best.">
        <Row label="Temporary folder" stack>
          <div className="flex items-center gap-2">
            <TextInput readOnly value={bufDir} className="flex-1" />
            <Button onClick={() => void browse(bufDir, (p) => update((d) => { d.storage.tempDir = p; }))} icon={<FolderOpen size={15} />}>Browse…</Button>
            {s.storage.tempDir && <Button variant="ghost" onClick={() => update((d) => { d.storage.tempDir = ""; })}>Use default</Button>}
          </div>
          <DriveBar info={bufInfo} />
          {bufInfo.message && <div className="mt-2 text-[12.5px] text-bad">{bufInfo.message}</div>}
        </Row>
      </Section>
    </>
  );
}

function ChimePicker({ s, update }: Pick<TabProps, "s" | "update">) {
  const { toast } = useStore();
  const [busy, setBusy] = useState(false);
  const name = s.app.customSoundName;
  const choose = async () => {
    try {
      const r = await openDialog({
        multiple: false,
        title: "Choose a sound",
        filters: [{ name: "Sound files", extensions: ["mp3", "wav", "ogg", "oga", "opus", "flac", "m4a", "aac", "wma", "aiff", "aif", "mp4", "webm", "mka"] }],
      });
      if (typeof r !== "string") return;
      setBusy(true);
      const n = await api.importClipSound(r);
      update((d) => { d.app.customSoundName = n; });
    } catch (e) {
      toast({ kind: "error", title: "Couldn't use that sound", body: errText(e) });
    } finally {
      setBusy(false);
    }
  };
  return (
    <Row label="Sound" hint={name ? `Your own sound: ${name}. Only the first 10 seconds are used.` : "The built-in chime. You can pick your own MP3, WAV, OGG, FLAC, M4A or other sound file."}>
      <div className="flex items-center gap-2">
        <Button disabled={busy} onClick={() => void choose()} icon={busy ? <Spinner /> : <FolderOpen size={14} />}>Choose file…</Button>
        <Button variant="ghost" onClick={() => void api.playClipSound(!!name)}>Play</Button>
        {name && <Button variant="ghost" onClick={() => update((d) => { d.app.customSoundName = ""; })}>Use default</Button>}
      </div>
    </Row>
  );
}

function AutoDeleteSection({ s, update, snap, issues }: TabProps) {
  const { toast } = useStore();
  const [plan, setPlan] = useState<CleanupPlan | null>(null);
  const [busy, setBusy] = useState(false);
  const { autoDelete, limitGb, autoDeleteScope: scope } = s.storage;
  const limitIssue = issues.find((i) => i.field === "storage.limitGb");
  const saved = snap.settings.storage;
  const dirty = saved.autoDelete !== autoDelete || saved.limitGb !== limitGb || saved.autoDeleteScope !== scope;

  // Live "what would happen" for the numbers on screen (nothing is deleted by looking).
  useEffect(() => {
    if (limitIssue) return;
    let live = true;
    const t = window.setTimeout(() => {
      api.cleanupPreview(scope, limitGb).then((p) => live && setPlan(p)).catch(() => {});
    }, 250);
    return () => { live = false; window.clearTimeout(t); };
  }, [scope, limitGb, limitIssue, snap.libraryCount]);

  const cleanNow = async () => {
    setBusy(true);
    try {
      const r = await api.cleanupNow();
      toast({
        kind: "success",
        title: r.deleted ? `Moved ${r.deleted} clip${r.deleted === 1 ? "" : "s"} to the Recycle Bin` : "Nothing to clean up",
        body: r.deleted ? `${fmtSize(r.freedBytes)} of old clips.${r.failed ? ` ${r.failed} couldn't be moved (open in another program?).` : ""}` : "You're under the limit.",
      });
    } catch (e) {
      toast({ kind: "error", title: "Couldn't clean up", body: errText(e) });
    } finally {
      setBusy(false);
    }
  };

  const over = plan ? plan.victims.length > 0 : false;
  return (
    <Section title="Storage limit" description="Keep your clips from filling the drive: when they use more than the size you choose, Rewind moves the oldest ones to the Recycle Bin.">
      <Row label="Delete the oldest clips automatically" hint="Checked after each clip is saved and every 30 minutes. Favorites and your newest clip are protected.">
        <Toggle checked={autoDelete} onChange={(v) => update((d) => { d.storage.autoDelete = v; })} label="Delete the oldest clips automatically" />
      </Row>
      <Row label="Keep clips under" hint="Once the clips counted below add up to more than this, the oldest are removed until they fit again.">
        <NumberInput value={limitGb} min={1} max={100000} suffix="GB" width="w-28" onChange={(v) => update((d) => { d.storage.limitGb = v; })} />
      </Row>
      {limitIssue && <div className="px-5 pb-3 text-[12.5px] text-bad">{limitIssue.message}</div>}
      <Row label="Which clips count" stack>
        <Segmented
          value={scope}
          onChange={(v) => update((d) => { d.storage.autoDeleteScope = v; })}
          options={[
            { value: "rewind", label: "Only Rewind's clips" },
            { value: "all", label: "Everything in the folder" },
          ]}
        />
        <div className="mt-2 text-[12.5px] leading-snug text-dim">
          {scope === "rewind"
            ? "Only clips Rewind saved itself (named like Game_2026-10-24_14-30-22). Clips from Medal, NVIDIA, OBS or anyone else in the same folder are not counted and never deleted."
            : "Every video in the clips folder and all of its sub-folders counts, including clips from Medal, NVIDIA, OBS and other recorders. The oldest of any of them can be deleted."}
        </div>
      </Row>
      {scope === "all" && (
        <div className="px-5 pb-3">
          <Notice tone="warn">
            This will also delete clips made by other programs. They go to the Recycle Bin, but check the numbers below before you save.
          </Notice>
        </div>
      )}
      <Row
        label="Right now"
        hint={
          plan
            ? `${plan.clipsInScope} clip${plan.clipsInScope === 1 ? "" : "s"} counted, ${fmtSize(plan.usedBytes)} used of ${limitGb} GB.${plan.keptBack ? ` ${plan.keptBack} protected or very new clip${plan.keptBack === 1 ? " is" : "s are"} being kept.` : ""}`
            : "Checking…"
        }
      >
        {plan && (over
          ? <Badge tone="warn">{plan.victims.length} to delete ({fmtSize(plan.deleteBytes)})</Badge>
          : <Badge tone="good">Under the limit</Badge>)}
      </Row>
      <Row label="Clean up now" hint={dirty ? "Save your changes first, then this uses the saved limit." : "Moves the oldest clips over the limit to the Recycle Bin right away."}>
        <Button disabled={busy || dirty || !autoDelete || !over} onClick={() => void cleanNow()} icon={busy ? <Spinner /> : <Trash2 size={14} />}>Clean up now</Button>
      </Row>
      {snap.cleanNote && <div className="px-5 pb-3 text-[12.5px] text-dim">Last cleanup: {snap.cleanNote}</div>}
      <div className="px-5 pb-3 text-[12.5px] leading-snug text-dim">
        Deleted clips sit in the Recycle Bin until Windows empties it, so the drive may not show the free space straight away. Empty the Recycle Bin to get it back, or restore a clip from there.
      </div>
    </Section>
  );
}

// ------------------------------------------------------------------ Library

function LibraryTab({ snap }: TabProps) {
  const p = snap.libraryProgress;
  return (
    <>
      <PageTitle title="Library" sub="Your clips folder is scanned automatically, including every sub-folder." />
      <Section title="Clips folder scan">
        <Row label="Clips in your library" hint={snap.effectiveSaveDir}><span className="text-2xl font-semibold tabular-nums">{snap.libraryCount}</span></Row>
        <Row label="Status" hint={p.running ? (p.total ? `Reading ${p.done} of ${p.total}…` : "Looking for videos…") : "Watching for new, moved or deleted files."}>
          {p.running ? <Spinner /> : <Badge tone="good">Up to date</Badge>}
        </Row>
        {p.unreadable > 0 && <Row label="Files that couldn't be read" hint="Damaged or unsupported videos are skipped and left untouched."><Badge tone="warn">{p.unreadable}</Badge></Row>}
        <Row label="Scan again" hint="Rewind notices changes by itself. Use this if something looks out of date.">
          <Button icon={<RefreshCw size={14} className={p.running ? "animate-spin" : ""} />} disabled={p.running} onClick={() => void api.libraryRescan()}>Rescan now</Button>
        </Row>
      </Section>
      <Notice tone="info">
        Supported: MP4, MKV, MOV, WebM, AVI, M4V, TS, FLV, WMV, MPG, 3GP. The library only <b>reads</b> your files — it never renames, moves or deletes anything on its own. Deleting or renaming happens only when you choose it from a clip's menu (deleted clips go to the Recycle Bin).
      </Notice>
    </>
  );
}

// ------------------------------------------------------------------ Games

function GamesTab({ s, update, snap }: TabProps) {
  const [exe, setExe] = useState("");
  const [name, setName] = useState("");
  const [ign, setIgn] = useState("");
  const cur = snap.currentApp;
  const addOverride = () => {
    const k = exe.trim().toLowerCase();
    if (!k || !name.trim()) return;
    update((d) => { d.games.overrides[k.endsWith(".exe") ? k : `${k}.exe`] = name.trim(); });
    setExe(""); setName("");
  };
  return (
    <>
      <PageTitle title="Games" sub="How Rewind names and files your clips." />
      <Section title="What Rewind sees right now" description="The program in front of everything else. Background games are ignored.">
        <Row label={cur ? cur.name : "—"} hint={cur ? `${cur.exe}${cur.fullscreen ? " · full screen" : ""}` : "Nothing detected yet."}>
          {cur && <Badge tone={cur.isGame ? "good" : "neutral"}>{cur.isGame ? "Game → its own folder" : "Not a game → Desktop folder"}</Badge>}
        </Row>
      </Section>
      <Section title="Naming">
        <Row label="When you press a hotkey…" hint={"“Recent” is friendlier: if you alt-tabbed out of a game a few seconds ago, the clip still goes in that game’s folder."}>
          <Select width="w-72" value={s.games.namingPolicy} onChange={(v) => update((d) => { d.games.namingPolicy = v; })}
            options={[{ value: "recent", label: "Use the game I was just playing" }, { value: "foreground", label: "Only use what's in front right now" }]} />
        </Row>
        {s.games.namingPolicy === "recent" && (
          <Row label="How recent counts as “just playing”"><NumberInput value={s.games.recentSeconds} min={0} max={300} suffix="sec" onChange={(v) => update((d) => { d.games.recentSeconds = v; })} /></Row>
        )}
      </Section>
      <Section title="Custom game names" description="Teach Rewind a game, or rename one. The program file name goes on the left (like valorant.exe).">
        <div className="flex flex-wrap items-center gap-2 px-5 py-4">
          <TextInput className="w-52" placeholder="game.exe" value={exe} onChange={(e) => setExe(e.target.value)} aria-label="Program file name" />
          <span className="text-faint">→</span>
          <TextInput className="w-60" placeholder="Name for folders" value={name} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === "Enter" && addOverride()} aria-label="Game name" />
          <Button onClick={addOverride} disabled={!exe.trim() || !name.trim()} icon={<Plus size={15} />}>Add</Button>
          {cur && <Button variant="ghost" size="sm" onClick={() => { setExe(cur.exe); setName(cur.name); }}>Use current program</Button>}
        </div>
        {Object.entries(s.games.overrides).map(([k, v]) => (
          <div key={k} className="flex items-center justify-between px-5 py-2.5 text-[13px]">
            <span><code className="rounded bg-raised px-1.5 py-0.5 text-[12px]">{k}</code> <span className="mx-2 text-faint">→</span> {v}</span>
            <IconButton label="Remove" onClick={() => update((d) => { delete d.games.overrides[k]; })}><X size={15} /></IconButton>
          </div>
        ))}
      </Section>
      <Section title="Never treat as a game" description="Programs that should always file clips under Desktop.">
        <div className="flex items-center gap-2 px-5 py-4">
          <TextInput className="w-60" placeholder="program.exe" value={ign} onChange={(e) => setIgn(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && ign.trim()) { update((d) => { d.games.ignored.push(ign.trim().toLowerCase()); }); setIgn(""); } }} aria-label="Program to ignore" />
          <Button onClick={() => { if (ign.trim()) { update((d) => { d.games.ignored.push(ign.trim().toLowerCase()); }); setIgn(""); } }} disabled={!ign.trim()} icon={<Plus size={15} />}>Add</Button>
        </div>
        {s.games.ignored.map((k, i) => (
          <div key={k + i} className="flex items-center justify-between px-5 py-2.5 text-[13px]">
            <code className="rounded bg-raised px-1.5 py-0.5 text-[12px]">{k}</code>
            <IconButton label="Remove" onClick={() => update((d) => { d.games.ignored.splice(i, 1); })}><X size={15} /></IconButton>
          </div>
        ))}
      </Section>
    </>
  );
}

// ------------------------------------------------------------------ App

function AppearanceTab({ s, update }: TabProps) {
  return (
    <>
      <PageTitle title="Appearance" sub="Preview a theme, then save your changes." />
      <fieldset className="grid grid-cols-2 gap-2.5">
        <legend className="mb-3 text-[15px] font-semibold">Theme</legend>
        {(Object.keys(themes) as Theme[]).map((theme) => (
          <label key={theme} className="theme-choice flex cursor-pointer items-center gap-3 rounded-card border p-3">
            <input
              type="radio"
              name="theme"
              value={theme}
              className="sr-only"
              checked={s.app.theme === theme}
              onChange={(event) => {
                previewTheme(theme, event.currentTarget.nextElementSibling);
                update((draft) => { draft.app.theme = theme; });
              }}
            />
            <span data-theme={theme} aria-hidden="true" className="flex h-7 w-12 overflow-hidden rounded-md border border-line-strong bg-base">
              <span className="w-1/3 bg-raised" />
              <span className="ml-auto w-1/3 bg-action" />
            </span>
            <span className="text-[13.5px] font-medium">{themes[theme]}</span>
            {s.app.theme === theme && <Check size={16} className="ml-auto text-accent" aria-hidden="true" />}
          </label>
        ))}
      </fieldset>
    </>
  );
}

function UpdatesSection({ s, update, snap }: Pick<TabProps, "s" | "update" | "snap">) {
  const { toast } = useStore();
  const status = snap.updates;
  const checking = status.state === "checking";
  const run = async (action: () => Promise<void>) => {
    try {
      await action();
    } catch (e) {
      toast({ kind: "error", title: "Update check failed", body: errText(e) });
    }
  };
  return (
    <Section title="Updates">
      <Row label={`Rewind ${snap.version}`} hint="Checking contacts GitHub, which receives your IP address. Downloads and installation are manual.">
        <Button disabled={checking} onClick={() => void run(api.checkUpdates)}
          icon={checking ? <Spinner size={15} /> : <RefreshCw size={15} />}>
          {checking ? "Checking…" : "Check for Updates"}
        </Button>
      </Row>
      <Row label="Check for Updates on Startup" hint="After you save this setting, Rewind checks GitHub once each time it starts.">
        <Toggle label="Check for Updates on Startup" checked={s.app.checkUpdatesOnStartup}
          onChange={(v) => update((draft) => { draft.app.checkUpdatesOnStartup = v; })} />
      </Row>
      {status.state !== "idle" && (
        <div className="px-4 py-3 text-[13px]" role="status">
          {checking && <span className="text-dim">Checking GitHub releases…</span>}
          {status.state === "current" && <span className="text-good">You're up to date.</span>}
          {status.state === "unavailable" && <span className="text-warn">{status.message}</span>}
          {status.state === "available" && (
            <>
              <div className="flex items-center justify-between gap-3">
                <strong>Rewind {status.version} is available</strong>
                <Button onClick={() => void run(api.openUpdateRelease)}>Open GitHub release page</Button>
              </div>
              <div className="mt-3 max-h-52 overflow-y-auto whitespace-pre-wrap break-words text-dim">
                {status.notes.trim() || "No release notes were provided."}
              </div>
            </>
          )}
        </div>
      )}
    </Section>
  );
}

function AppTab({ s, update, snap }: TabProps) {
  const { toast } = useStore();
  const copyDiag = async () => {
    try {
      const t = await api.diagnostics();
      await navigator.clipboard.writeText(t);
      toast({ kind: "success", title: "Troubleshooting info copied", body: "Paste it wherever you're getting help.", ttl: 3500 });
    } catch (e) {
      toast({ kind: "error", title: "Couldn't copy", body: errText(e) });
    }
  };
  return (
    <>
      <PageTitle title="Application" sub="How Rewind behaves on your PC." />
      <UpdatesSection s={s} update={update} snap={snap} />
      <Section title="Startup & window">
        <Row label="Start Rewind with Windows" hint={<>Recording starts quietly in the tray when you sign in.{s.app.launchAtStartup && snap.autostartNote && <span className="mt-1 block text-warn">{snap.autostartNote}</span>}</>}><Toggle checked={s.app.launchAtStartup} onChange={(v) => update((d) => { d.app.launchAtStartup = v; })} label="Start with Windows" /></Row>
        <Row label="Start minimized to the tray" hint="When Rewind starts with Windows, keep it in the tray instead of opening the window. Opening Rewind yourself always shows it."><Toggle checked={s.app.startMinimized} onChange={(v) => update((d) => { d.app.startMinimized = v; })} label="Start minimized" /></Row>
        <Row label="Closing the window keeps recording" hint="Rewind keeps running in the system tray. Quit from the tray menu to stop it."><Toggle checked={s.app.closeToTray} onChange={(v) => update((d) => { d.app.closeToTray = v; })} label="Close to tray" /></Row>
      </Section>
      <Section title="Feedback">
        <Row label="Notifications" hint="Shows a small notice when a clip is saved. Errors are always shown."><Toggle checked={s.app.notifications} onChange={(v) => update((d) => { d.app.notifications = v; })} label="Notifications" /></Row>
        <Row label="Banner on your screen" hint="A small banner in the top-left corner the moment you press the clip hotkey, like Medal. It shows over windowed and borderless games; true exclusive-fullscreen games hide it (the chime still plays)."><Toggle checked={s.app.overlayBanner} onChange={(v) => update((d) => { d.app.overlayBanner = v; })} label="Banner on your screen" /></Row>
        <Row label="Confirmation sound" hint="A short chime when a clip is saved (the moment you press the clip hotkey). Handy in full-screen games where banners can't appear."><Toggle checked={s.app.confirmSound} onChange={(v) => update((d) => { d.app.confirmSound = v; })} label="Confirmation sound" /></Row>
        {s.app.confirmSound && <ChimePicker s={s} update={update} />}
      </Section>
      <Section title="Help">
        <Row label="Troubleshooting info" hint="Copies your hardware, encoder, monitor and hotkey status so problems are easy to diagnose. Review the copied text before sharing it."><Button onClick={() => void copyDiag()}>Copy info</Button></Row>
        <Row label="Log files" hint={snap.logDir}><Button onClick={() => void api.openLogs()} icon={<FolderOpen size={15} />}>Open logs folder</Button></Row>
      </Section>
      <Section title="About">
        <Row label={`Rewind ${snap.version}`} hint={`Free, ad-free and fully local. Recording engine: ${snap.caps.ffmpegVersion?.replace(/ Copyright.*/, "") ?? "not found"}`}><Badge tone="good">Offline</Badge></Row>
        <Row label="Quit Rewind" hint="Stops recording and closes the app completely."><Button variant="danger" onClick={() => void api.quit()}>Quit Rewind</Button></Row>
      </Section>
    </>
  );
}
