import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { applyTheme } from "./theme";
import { listen } from "@tauri-apps/api/event";
import { api, errText, type ClipJob, type Snapshot } from "./api";

export interface Toast {
  id: number;
  kind: "info" | "success" | "error";
  title: string;
  body?: string;
  action?: { label: string; run: () => void };
  ttl?: number;
}

interface Ctx {
  snap: Snapshot | null;
  loadError: string | null;
  refresh: () => void;
  toasts: Toast[];
  toast: (t: Omit<Toast, "id">) => void;
  dismissToast: (id: number) => void;
  jobs: ClipJob[];
  libraryVersion: number;
  scanVersion: number;
}

const StoreCtx = createContext<Ctx | null>(null);

export function useStore(): Ctx {
  const c = useContext(StoreCtx);
  if (!c) throw new Error("StoreProvider missing");
  return c;
}

export function StoreProvider({ children }: { children: ReactNode }) {
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [jobs, setJobs] = useState<ClipJob[]>([]);
  const [libraryVersion, setLibraryVersion] = useState(0);
  const [scanVersion, setScanVersion] = useState(0);
  const idRef = useRef(1);
  const pending = useRef<number | null>(null);
  const seenDone = useRef<Set<number>>(new Set());
  const idle = useRef(false);
  const savedTheme = snap?.settings.app.theme;
  useLayoutEffect(() => applyTheme(savedTheme), [savedTheme]);

  const dismissToast = useCallback((id: number) => setToasts((t) => t.filter((x) => x.id !== id)), []);

  const toast = useCallback(
    (t: Omit<Toast, "id">) => {
      const id = idRef.current++;
      setToasts((x) => [...x.slice(-3), { ...t, id }]);
      const ttl = t.ttl ?? (t.kind === "error" ? 9000 : 4500);
      if (ttl > 0) window.setTimeout(() => dismissToast(id), ttl);
    },
    [dismissToast],
  );

  const load = useCallback(async () => {
    try {
      const s = await api.snapshot();
      setSnap(s);
      setJobs(s.jobs);
      setLoadError(null);
    } catch (e) {
      setLoadError(errText(e));
    }
  }, []);

  // Debounced refresh so bursts of backend events cause one reload.
  const refresh = useCallback(() => {
    if (pending.current) return;
    pending.current = window.setTimeout(() => {
      pending.current = null;
      void load();
    }, 120);
  }, [load]);

  useEffect(() => {
    void load();
    const unsub: Promise<() => void>[] = [
      listen("ui-idle", (e) => {
        idle.current = !!e.payload;
        if (idle.current) document.documentElement.setAttribute("data-idle", "");
        else {
          document.documentElement.removeAttribute("data-idle");
          refresh();
        }
      }),
      listen("state-changed", refresh),
      listen("monitors-changed", refresh),
      listen("recorder-status", (e) => {
        setSnap((s) => (s ? { ...s, recorder: e.payload as Snapshot["recorder"] } : s));
      }),
      listen("library-progress", (e) => {
        setSnap((s) => (s ? { ...s, libraryProgress: e.payload as Snapshot["libraryProgress"] } : s));
        setScanVersion((v) => v + 1);
      }),
      listen("library-changed", () => {
        setLibraryVersion((v) => v + 1);
        refresh();
      }),
      listen("clip-job", (e) => {
        const job = e.payload as ClipJob;
        setJobs((js) => {
          const i = js.findIndex((j) => j.id === job.id);
          if (i === -1) return [...js, job];
          const n = js.slice();
          n[i] = job;
          return n;
        });
        if (job.state.kind === "done" && !seenDone.current.has(job.id)) {
          seenDone.current.add(job.id);
          const path = job.state.path;
          toast({
            kind: "success",
            title: "Clip saved",
            body: job.note ?? `${job.game} · ${job.label}`,
            action: { label: "Show", run: () => void api.reveal(path) },
          });
        } else if (job.state.kind === "failed" && !seenDone.current.has(job.id)) {
          seenDone.current.add(job.id);
          toast({ kind: "error", title: "Clip failed", body: job.state.message, ttl: 14000 });
        }
      }),
      listen("app-error", (e) => {
        const p = e.payload as { title: string; message: string };
        toast({ kind: "error", title: p.title, body: p.message, ttl: 12000 });
      }),
    ];
    // Free space, audio devices, etc. change without events; a light poll keeps them honest.
    const t = window.setInterval(() => {
      if (document.visibilityState === "visible" && !idle.current) void load();
    }, 6000);
    return () => {
      window.clearInterval(t);
      unsub.forEach((p) => void p.then((f) => f()));
    };
  }, [load, refresh, toast]);

  const value = useMemo(
    () => ({ snap, loadError, refresh, toasts, toast, dismissToast, jobs, libraryVersion, scanVersion }),
    [snap, loadError, refresh, toasts, toast, dismissToast, jobs, libraryVersion, scanVersion],
  );
  return <StoreCtx.Provider value={value}>{children}</StoreCtx.Provider>;
}
