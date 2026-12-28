import { invoke } from "@tauri-apps/api/core";
import type { Theme } from "./theme";

export interface ClipHotkey {
  id: string;
  label: string;
  accelerator: string;
  preSeconds: number;
  postSeconds: number;
  enabled: boolean;
  voicePhrase: string;
}

export interface Settings {
  recording: {
    monitorId: string;
    resolution: string;
    fps: number;
    encoder: string;
    codec: string;
    quality: string;
    customBitrateKbps: number;
    container: string;
    captureCursor: boolean;
    recordingEnabled: boolean;
    gpuResize: boolean;
  };
  audio: {
    systemEnabled: boolean;
    micEnabled: boolean;
    systemVolume: number;
    micVolume: number;
    micDevice: string;
    systemDevice: string;
    syncOffsetMs: number;
  };
  storage: { saveDir: string; tempDir: string; autoDelete: boolean; limitGb: number; autoDeleteScope: "rewind" | "all" };
  app: {
    theme: Theme;
    startMinimized: boolean;
    launchAtStartup: boolean;
    checkUpdatesOnStartup: boolean;
    closeToTray: boolean;
    notifications: boolean;
    confirmSound: boolean;
    customSoundName: string;
    overlayBanner: boolean;
    setupDone: boolean;
    voiceCommands: boolean;
  };
  games: {
    namingPolicy: string;
    recentSeconds: number;
    overrides: Record<string, string>;
    ignored: string[];
  };
  hotkeys: ClipHotkey[];
  pauseHotkey: string;
  switchMonitorHotkey: string;
}

export interface Monitor {
  id: string;
  number: number;
  name: string;
  adapter: string;
  adapterIndex: number;
  outputIndex: number;
  width: number;
  height: number;
  refreshHz: number;
  x: number;
  y: number;
  primary: boolean;
}

export interface EncoderInfo {
  id: string;
  label: string;
  h264: boolean;
  hevc: boolean;
}

export interface Capabilities {
  ffmpegPath: string | null;
  ffmpegVersion: string | null;
  encoders: EncoderInfo[];
  hasDdagrab: boolean;
}

export interface AudioDevice {
  id: string;
  name: string;
  isDefault: boolean;
}

export type RecState = "idle" | "starting" | "recording" | "recovering" | "paused" | "error";

export interface RecorderStatus {
  state: RecState;
  message: string;
  epoch: number;
  restarts: number;
  bufferedSeconds: number;
  encoder: string;
  codec: string;
  width: number;
  height: number;
  fps: number;
  monitor: string;
}

export interface StorageInfo {
  path: string;
  exists: boolean;
  driveConnected: boolean;
  writable: boolean;
  freeBytes: number;
  totalBytes: number;
  freeHuman: string;
  message: string | null;
}

export interface HotkeyStatus {
  id: string;
  accelerator: string;
  registered: boolean;
  message: string;
}

export type ClipState =
  | { kind: "collecting"; remainingMs: number }
  | { kind: "exporting" }
  | { kind: "done"; path: string }
  | { kind: "failed"; message: string };

export interface ClipJob {
  id: number;
  hotkeyId: string;
  label: string;
  game: string;
  pressMs: number;
  preSeconds: number;
  postSeconds: number;
  state: ClipState;
  note: string | null;
}

export interface ScanProgress {
  running: boolean;
  total: number;
  done: number;
  current: string;
  added: number;
  removed: number;
  unreadable: number;
  lastFinishedMs: number;
  root: string;
}

export interface CurrentApp {
  name: string;
  exe: string;
  isGame: boolean;
  fullscreen: boolean;
}

export type UpdateStatus =
  | { state: "idle" | "checking" | "current" }
  | { state: "unavailable"; message: string }
  | { state: "available"; version: string; notes: string };

export interface Snapshot {
  version: string;
  updates: UpdateStatus;
  settings: Settings;
  effectiveSaveDir: string;
  effectiveBufferDir: string;
  caps: Capabilities;
  monitors: Monitor[];
  activeMonitorId: string;
  audioDevices: { outputs: AudioDevice[]; inputs: AudioDevice[] };
  recorder: RecorderStatus;
  saveStorage: StorageInfo;
  bufferStorage: StorageInfo;
  hotkeys: HotkeyStatus[];
  jobs: ClipJob[];
  notes: string[];
  libraryCount: number;
  libraryProgress: ScanProgress;
  currentApp: CurrentApp | null;
  logDir: string;
  dataDir: string;
  autostartNote: string | null;
  cleanNote: string | null;
  voiceActive: boolean;
  voiceNote: string | null;
}

export interface Clip {
  id: number;
  path: string;
  fileName: string;
  game: string;
  size: number;
  modifiedMs: number;
  durationMs: number;
  width: number;
  height: number;
  fps: number;
  codec: string;
  audioTracks: number;
  thumb: string | null;
}

export interface Query {
  search: string;
  game: string;
  sort: string;
  limit: number;
  offset: number;
  favoritesOnly?: boolean;
}

export interface ValidationIssue {
  field: string;
  message: string;
}

export interface CleanupPlan {
  usedBytes: number;
  limitBytes: number;
  clipsInScope: number;
  victims: { id: number; path: string; size: number }[];
  deleteBytes: number;
  keptBack: number;
}

export const api = {
  importClipSound: (path: string) => invoke<string>("import_clip_sound", { path }),
  playClipSound: (custom: boolean) => invoke<void>("play_clip_sound", { custom }),
  cleanupPreview: (scope: string, limitGb: number) => invoke<CleanupPlan>("cleanup_preview", { scope, limitGb }),
  cleanupNow: () => invoke<{ deleted: number; freedBytes: number; failed: number }>("cleanup_now"),
  snapshot: () => invoke<Snapshot>("get_snapshot"),
  checkUpdates: () => invoke<void>("check_updates"),
  openUpdateRelease: () => invoke<void>("open_update_release"),
  saveSettings: (settings: Settings) => invoke<{ ok: boolean; issues: ValidationIssue[] }>("save_settings", { settings }),
  validate: (settings: Settings) => invoke<ValidationIssue[]>("validate_settings", { settings }),
  storageInfo: (path: string) => invoke<StorageInfo>("storage_info", { path }),
  normalizeHotkey: (accelerator: string) => invoke<string | null>("normalize_hotkey", { accelerator }),
  triggerClip: (hotkeyId: string) => invoke<void>("trigger_clip", { hotkeyId }),
  togglePause: () => invoke<void>("toggle_pause"),
  switchMonitor: () => invoke<void>("switch_monitor"),
  audioDevices: () => invoke<{ outputs: AudioDevice[]; inputs: AudioDevice[] }>("list_audio_devices"),
  audioLevels: () => invoke<[number, number]>("audio_levels"),
  setMute: (system: boolean, mic: boolean) => invoke<void>("set_mute", { system, mic }),
  monitorPreview: (monitorId: string) => invoke<string>("monitor_preview", { monitorId }),
  libraryQuery: (query: Query) => invoke<{ clips: Clip[]; total: number }>("library_query", { query }),
  libraryGames: () => invoke<{ game: string; count: number }[]>("library_games"),
  libraryRescan: () => invoke<void>("library_rescan"),
  reveal: (path: string) => invoke<void>("reveal_in_explorer", { path }),
  openFolder: (path: string) => invoke<void>("open_folder", { path }),
  clipRename: (id: number, newName: string) => invoke<Clip>("clip_rename", { id, newName }),
  clipsDelete: (ids: number[]) => invoke<{ deleted: number; failed: string[] }>("clips_delete", { ids }),
  clipDelete: (id: number) => invoke<void>("clip_delete", { id }),
  makePlayable: (path: string) => invoke<string>("make_playable", { path }),
  clipTrim: (id: number, startMs: number, endMs: number, mode: "replace" | "copy") => invoke<Clip>("clip_trim", { id, startMs, endMs, mode }),
  favoriteIds: () => invoke<number[]>("favorite_ids"),
  clipFavorite: (id: number, on: boolean) => invoke<void>("clip_favorite", { id, on }),
  diagnostics: () => invoke<string>("diagnostics"),
  openLogs: () => invoke<void>("open_logs"),
  quit: () => invoke<void>("quit_app"),
  completeSetup: () => invoke<void>("complete_setup"),
  defaultSaveDir: () => invoke<string>("default_save_dir"),
};

export function errText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e && typeof e === "object" && "message" in e) return String((e as { message: unknown }).message);
  return "Something went wrong.";
}
