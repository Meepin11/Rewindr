import { useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { ArrowRight, Check, FolderOpen, Keyboard, Mic, Monitor as MonitorIcon, Sparkles, Zap } from "lucide-react";
import { api, errText, type Settings } from "../lib/api";
import { useStore } from "../lib/store";
import { clsx, fmtLen } from "../lib/format";
import { Button, Select, Toggle, Notice } from "../components/ui";
import { Logo } from "../components/Shell";

export function Setup({ onDone }: { onDone: () => void }) {
  const { snap, toast, refresh } = useStore();
  const [step, setStep] = useState(0);
  const [draft, setDraft] = useState<Settings | null>(snap ? structuredClone(snap.settings) : null);
  const [busy, setBusy] = useState(false);
  if (!snap || !draft) return null;
  const set = (fn: (s: Settings) => void) => setDraft((d) => { if (!d) return d; const n = structuredClone(d); fn(n); return n; });
  const steps = ["Welcome", "Clips folder", "Recording", "Hotkeys"];
  const saveDir = draft.storage.saveDir || snap.effectiveSaveDir;
  const enc = snap.caps.encoders.find((e) => e.id !== "cpu");

  const finish = async () => {
    setBusy(true);
    try {
      const next = structuredClone(draft);
      next.app.setupDone = true;
      if (!next.storage.saveDir) next.storage.saveDir = snap.effectiveSaveDir;
      const r = await api.saveSettings(next);
      if (!r.ok) {
        toast({ kind: "error", title: "Couldn't finish setup", body: r.issues[0]?.message });
        setBusy(false);
        return;
      }
      refresh();
      onDone();
    } catch (e) {
      toast({ kind: "error", title: "Couldn't finish setup", body: errText(e) });
      setBusy(false);
    }
  };

  return (
    <div className="fade-in fixed inset-0 z-[85] grid place-items-center bg-base/95 p-6">
      <div className="relative w-full max-w-[640px] overflow-hidden rounded-3xl border border-line-strong bg-panel shadow-lg">
        <div className="relative p-6">
          <div className="mb-5 flex items-center justify-between">
            <div className="flex items-center gap-2.5"><Logo size={26} /><span className="font-display text-lg font-semibold">Rewind</span></div>
            <div className="flex items-center gap-1.5">
              {steps.map((s, i) => (
                <span key={s} className={clsx("h-1.5 rounded-sm transition-all", i === step ? "w-7 bg-accent" : i < step ? "w-3 bg-accent/65" : "w-3 bg-track")} />
              ))}
            </div>
          </div>

          {step === 0 && (
            <div>
              <h1 className="font-display text-[28px] font-semibold leading-tight tracking-tight">Never miss a great moment again.</h1>
              <p className="mt-3 text-[14.5px] leading-relaxed text-dim">
                Rewind quietly records your screen in the background. When something awesome happens, press a hotkey and the last minute (or any length you choose) is saved as a clip.
              </p>
              <div className="mt-4 grid gap-2">
                {[
                  [<Zap key="a" size={17} />, "Easy on your games", "Your graphics card does the work, so frame rates stay smooth."],
                  [<Sparkles key="b" size={17} />, "Free and private", "Everything stays on your PC. No ads."],
                  [<FolderOpen key="c" size={17} />, "Your clips, organized", "Saved in a folder per game — and your old clips show up too."],
                ].map(([icon, t, d], i) => (
                  <div key={i} className="flex items-start gap-3.5 rounded-xl border border-line bg-raised p-3">
                    <span className="mt-0.5 grid h-8 w-8 shrink-0 place-items-center text-accent">{icon}</span>
                    <div><div className="text-[13.5px] font-semibold">{t as string}</div><div className="text-[13px] text-dim">{d as string}</div></div>
                  </div>
                ))}
              </div>
            </div>
          )}

          {step === 1 && (
            <div>
              <h2 className="font-display text-2xl font-semibold tracking-tight">Where should clips go?</h2>
              <p className="mt-2 text-[14px] text-dim">Pick any folder on any drive. Rewind makes a sub-folder for each game. Videos already in this folder will appear in your Library.</p>
              <div className="mt-5 rounded-xl border border-line bg-ink p-4">
                <div className="truncate text-[13.5px] font-medium" title={saveDir}>{saveDir}</div>
              </div>
              <div className="mt-3 flex gap-2">
                <Button icon={<FolderOpen size={15} />} onClick={async () => {
                  try { const r = await openDialog({ directory: true, multiple: false, defaultPath: saveDir }); if (typeof r === "string") set((d) => { d.storage.saveDir = r; }); }
                  catch (e) { toast({ kind: "error", title: "Couldn't open the folder picker", body: errText(e) }); }
                }}>Choose a different folder</Button>
              </div>
            </div>
          )}

          {step === 2 && (
            <div>
              <h2 className="font-display text-2xl font-semibold tracking-tight">Recording</h2>
              <p className="mt-2 text-[14px] text-dim">We picked settings that look great and stay light. You can change everything later.</p>
              <div className="mt-5 grid gap-3">
                {snap.monitors.length > 1 && (
                  <div className="rounded-xl border border-line bg-ink/40 p-4">
                    <div className="mb-2 flex items-center gap-2 text-[13px] font-semibold"><MonitorIcon size={15} className="text-accent" /> Which screen do you game on?</div>
                    <Select value={draft.recording.monitorId} onChange={(v) => set((d) => { d.recording.monitorId = v; })}
                      options={[{ value: "", label: "Primary monitor (automatic)" }, ...snap.monitors.map((m) => ({ value: m.id, label: `Monitor ${m.number} — ${m.width}×${m.height} — ${m.refreshHz} Hz` }))]} />
                  </div>
                )}
                <div className="rounded-xl border border-line bg-ink/40 p-4">
                  <div className="text-[13px] font-semibold">Your setup</div>
                  <div className="mt-1 text-[13px] text-dim">
                    {enc ? <>Using <b className="text-text">{enc.label}</b> hardware encoding — great for gaming performance.</> : <>No GPU encoder found; Rewind will use the CPU, which can reduce game performance.</>}
                  </div>
                  <div className="mt-1 text-[13px] text-dim">Recording at your screen's native resolution, 60 FPS.</div>
                </div>
                <div className="flex items-center justify-between rounded-xl border border-line bg-ink/40 p-4">
                  <div className="flex items-start gap-3"><Mic size={17} className="mt-0.5 text-accent" /><div><div className="text-[13px] font-semibold">Record my microphone too</div><div className="text-[12.5px] text-dim">Off by default. Game and system sound are always recorded.</div></div></div>
                  <Toggle checked={draft.audio.micEnabled} onChange={(v) => set((d) => { d.audio.micEnabled = v; })} label="Record microphone" />
                </div>
              </div>
            </div>
          )}

          {step === 3 && (
            <div>
              <h2 className="font-display text-2xl font-semibold tracking-tight">Your clip hotkeys</h2>
              <p className="mt-2 text-[14px] text-dim">Press these anywhere — even in a full-screen game. You can change them, add more, and even keep recording after the key press.</p>
              <div className="mt-5 grid gap-2">
                {draft.hotkeys.filter((h) => h.enabled).map((h) => {
                  const st = snap.hotkeys.find((x) => x.id === h.id);
                  return (
                    <div key={h.id} className="flex items-center justify-between rounded-xl border border-line bg-ink/40 px-4 py-3">
                      <div className="flex items-center gap-3"><Keyboard size={16} className="text-accent" /><span className="text-[13.5px] font-medium">Save the last {fmtLen(h.preSeconds)}</span></div>
                      <div className="flex items-center gap-2">
                        {st && !st.registered && <span className="text-[11.5px] text-warn">{st.message}</span>}
                        <kbd className="rounded-md bg-raised px-2.5 py-1 font-sans text-[12.5px] font-semibold">{h.accelerator}</kbd>
                      </div>
                    </div>
                  );
                })}
              </div>
              <Notice tone="info" className="mt-4">Rewind keeps running in the tray when you close this window. Look for the small icon near the clock.</Notice>
            </div>
          )}

          <div className="mt-9 flex items-center justify-between">
            <Button variant="ghost" onClick={() => setStep((s) => Math.max(0, s - 1))} disabled={step === 0}>Back</Button>
            {step < steps.length - 1 ? (
              <Button variant="primary" onClick={() => setStep((s) => s + 1)} icon={<ArrowRight size={15} />}>Continue</Button>
            ) : (
              <Button variant="primary" onClick={() => void finish()} disabled={busy} icon={<Check size={15} />}>Start Rewind</Button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
