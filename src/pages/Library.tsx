import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Check, ListChecks, Star, Scissors, Copy, FolderOpen, Film, Loader2, Pencil, Play, RefreshCw, Search, Trash2, X } from "lucide-react";
import { api, errText, type Clip, type Query } from "../lib/api";
import { useStore } from "../lib/store";
import { clsx, fmtDate, fmtDuration, fmtRes, fmtSize } from "../lib/format";
import { Button, ContextMenu, Modal, Select, TextInput, type MenuItemDef } from "../components/ui";
import { Player } from "./Player";
import { Editor } from "./Editor";

const PAGE = 120;

const SORTS = [
  { value: "newest", label: "Newest first" },
  { value: "oldest", label: "Oldest first" },
  { value: "duration", label: "Longest first" },
  { value: "size", label: "Largest file first" },
  { value: "game", label: "Game name (A–Z)" },
];

function ClipCard({ clip, favorite, onStar, onOpen, onMenu, selecting, selected }: { clip: Clip; favorite: boolean; onStar: () => void; onOpen: (e: React.MouseEvent) => void; onMenu: (e: React.MouseEvent) => void; selecting: boolean; selected: boolean }) {
  const [broken, setBroken] = useState(false);
  const res = fmtRes(clip.width, clip.height);
  return (
    <button
      onClick={onOpen}
      onContextMenu={onMenu}
      className={clsx(
        "group relative flex flex-col overflow-hidden rounded-card border bg-panel text-left transition duration-200 hover:border-accent",
        selected ? "border-accent ring-1 ring-accent" : "border-line",
      )}
    >
      {selecting && (
        <span className={clsx("absolute right-2.5 top-2.5 z-10 grid h-6 w-6 place-items-center rounded-md border-2 transition", selected ? "border-accent bg-action text-on-action" : "border-control bg-panel")}>
          {selected && <Check size={15} strokeWidth={3} />}
        </span>
      )}
      {!selecting && (
        <span
          role="button"
          aria-label={favorite ? "Remove from favorites" : "Add to favorites"}
          title={favorite ? "Remove from favorites" : "Favorite"}
          onClick={(e) => { e.stopPropagation(); onStar(); }}
          className={clsx("absolute right-2.5 top-2.5 z-10 grid h-7 w-7 place-items-center rounded-md bg-panel transition hover:bg-hover", favorite ? "text-warn" : "text-dim opacity-0 group-hover:opacity-100 focus-visible:opacity-100")}
        >
          <Star size={15} fill={favorite ? "currentColor" : "none"} />
        </span>
      )}
      <div className="relative aspect-video w-full overflow-hidden bg-ink">
        {clip.thumb && !broken ? (
          <img
            src={convertFileSrc(clip.thumb)}
            alt=""
            loading="lazy"
            decoding="async"
            draggable={false}
            onError={() => setBroken(true)}
            className="h-full w-full object-cover transition duration-300 group-hover:scale-[1.02]"
          />
        ) : (
          <div className="grid h-full w-full place-items-center bg-raised text-faint">
            <Film size={30} />
          </div>
        )}
        <div className="absolute inset-0 grid place-items-center opacity-0 transition duration-200 group-hover:opacity-100">
          <span className="bg-action grid h-10 w-10 place-items-center rounded-lg text-on-action">
            <Play size={20} fill="currentColor" className="ml-0.5" />
          </span>
        </div>
        {res && <span className="absolute left-2.5 top-2.5 rounded-md bg-panel text-text px-1.5 py-0.5 text-[11px] font-medium">{res}{clip.fps >= 50 ? ` · ${Math.round(clip.fps)}` : ""}</span>}
        <span className="absolute bottom-2.5 right-2.5 rounded-md bg-panel text-text px-1.5 py-0.5 text-[11.5px] font-medium tabular-nums">{fmtDuration(clip.durationMs)}</span>
      </div>
      <div className="px-3.5 pb-3 pt-2.5">
        <div className="truncate text-[13.5px] font-semibold" title={clip.fileName}>
          {clip.game}
        </div>
        <div className="mt-0.5 flex items-center justify-between gap-2 text-[12px] text-dim">
          <span className="truncate">{fmtDate(clip.modifiedMs)}</span>
          <span className="shrink-0 tabular-nums">{fmtSize(clip.size)}</span>
        </div>
      </div>
    </button>
  );
}

export function Library() {
  const { snap, libraryVersion, toast, refresh } = useStore();
  const [search, setSearch] = useState("");
  const [dSearch, setDSearch] = useState("");
  const [game, setGame] = useState("");
  const [sort, setSort] = useState("newest");
  const [clips, setClips] = useState<Clip[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(true);
  const [more, setMore] = useState(false);
  const [games, setGames] = useState<{ game: string; count: number }[]>([]);
  const [favorites, setFavorites] = useState<Set<number>>(new Set());
  const [favOnly, setFavOnly] = useState(false);
  const [playing, setPlaying] = useState<Clip | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; clip: Clip } | null>(null);
  const [renaming, setRenaming] = useState<Clip | null>(null);
  const [renameText, setRenameText] = useState("");
  const [deleting, setDeleting] = useState<Clip | null>(null);
  const [editing, setEditing] = useState<Clip | null>(null);
  const [selecting, setSelecting] = useState(false);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [lastIdx, setLastIdx] = useState<number | null>(null);
  const [bulkConfirm, setBulkConfirm] = useState(false);
  const [bulkBusy, setBulkBusy] = useState(false);
  const [selectingAll, setSelectingAll] = useState(false);
  const reqId = useRef(0);
  const sentinel = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const t = window.setTimeout(() => setDSearch(search), 200);
    return () => window.clearTimeout(t);
  }, [search]);

  const q = useMemo<Query>(() => ({ search: dSearch, game, sort, limit: PAGE, offset: 0, favoritesOnly: favOnly }), [dSearch, game, sort, favOnly]);

  const load = useCallback(async () => {
    const id = ++reqId.current;
    try {
      const [r, g, f] = await Promise.all([api.libraryQuery(q), api.libraryGames(), api.favoriteIds().catch(() => [] as number[])]);
      if (id !== reqId.current) return;
      setFavorites(new Set(f));
      setClips(r.clips);
      setTotal(r.total);
      setGames(g);
      setLoading(false);
    } catch (e) {
      if (id === reqId.current) {
        setLoading(false);
        toast({ kind: "error", title: "Couldn't read the library", body: errText(e) });
      }
    }
  }, [q, toast]);

  useEffect(() => {
    setLoading(true);
    void load();
  }, [load, libraryVersion]);

  // If the selected game disappeared (e.g. last clip deleted) go back to "all".
  useEffect(() => {
    if (game && games.length && !games.some((g) => g.game === game)) setGame("");
  }, [games, game]);

  const loadMore = useCallback(async () => {
    if (more || clips.length >= total) return;
    setMore(true);
    try {
      const r = await api.libraryQuery({ ...q, offset: clips.length });
      setClips((c) => [...c, ...r.clips.filter((x) => !c.some((y) => y.id === x.id))]);
    } finally {
      setMore(false);
    }
  }, [more, clips.length, total, q]);

  useEffect(() => {
    const el = sentinel.current;
    if (!el) return;
    const io = new IntersectionObserver((e) => e[0].isIntersecting && void loadMore(), { rootMargin: "600px" });
    io.observe(el);
    return () => io.disconnect();
  }, [loadMore]);

  const prog = snap?.libraryProgress;
  const scanning = !!prog?.running;
  const saveDir = snap?.effectiveSaveDir ?? "";
  const allCount = games.reduce((a, g) => a + g.count, 0);

  const exitSelect = () => { setSelecting(false); setSelected(new Set()); setLastIdx(null); };

  const clickCard = (c: Clip, idx: number, e: React.MouseEvent) => {
    if (!selecting && !(e.ctrlKey || e.metaKey || e.shiftKey)) return setPlaying(c);
    if (!selecting) setSelecting(true);
    setSelected((prev) => {
      const n = new Set(prev);
      if (e.shiftKey && lastIdx !== null) {
        const [a, b] = [Math.min(lastIdx, idx), Math.max(lastIdx, idx)];
        for (let i = a; i <= b; i++) n.add(clips[i].id);
      } else if (n.has(c.id)) n.delete(c.id);
      else n.add(c.id);
      return n;
    });
    setLastIdx(idx);
  };

  // Select everything that matches the current search/filter, not just the part scrolled into view.
  const selectAll = async () => {
    setSelectingAll(true);
    try {
      const ids = new Set<number>(clips.map((c) => c.id));
      let offset = clips.length;
      while (ids.size < total) {
        const r = await api.libraryQuery({ ...q, offset, limit: 500 });
        if (!r.clips.length) break;
        r.clips.forEach((c) => ids.add(c.id));
        offset += r.clips.length;
      }
      setSelected(ids);
    } finally {
      setSelectingAll(false);
    }
  };

  const doBulkDelete = async () => {
    setBulkBusy(true);
    try {
      const r = await api.clipsDelete([...selected]);
      if (r.failed.length) toast({ kind: "error", title: `${r.failed.length} clip${r.failed.length === 1 ? "" : "s"} couldn't be deleted`, body: `${r.failed.slice(0, 3).join(", ")}${r.failed.length > 3 ? "…" : ""} — maybe open in another program.`, ttl: 10000 });
      if (r.deleted) toast({ kind: "info", title: `${r.deleted} clip${r.deleted === 1 ? "" : "s"} moved to the Recycle Bin` });
      setBulkConfirm(false);
      exitSelect();
      void load();
      refresh();
    } catch (e) {
      toast({ kind: "error", title: "Couldn't delete", body: errText(e) });
    } finally {
      setBulkBusy(false);
    }
  };

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (!selecting || bulkConfirm || playing || editing) return;
      const t = e.target as HTMLElement;
      if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA")) return;
      if (e.key === "Escape") exitSelect();
      else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") { e.preventDefault(); void selectAll(); }
      else if (e.key === "Delete" && selected.size) setBulkConfirm(true);
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selecting, selected, bulkConfirm, playing, editing, clips, total]);

  const toggleFavorite = async (c: Clip) => {
    const on = !favorites.has(c.id);
    try {
      await api.clipFavorite(c.id, on);
      void load();
    } catch (e) {
      toast({ kind: "error", title: on ? "Couldn't favorite" : "Couldn't remove the favorite", body: errText(e) });
    }
  };

  const items = (c: Clip): MenuItemDef[] => [
    { label: "Play", icon: <Play size={14} />, onClick: () => setPlaying(c) },
    { label: favorites.has(c.id) ? "Remove favorite" : "Favorite", icon: <Star size={14} />, onClick: () => void toggleFavorite(c) },
    { label: "Edit / trim…", icon: <Scissors size={14} />, onClick: () => setEditing(c) },
    { label: "Rename…", icon: <Pencil size={14} />, onClick: () => { setRenaming(c); setRenameText(c.fileName.replace(/\.[^.]+$/, "")); } },
    { label: "Show in File Explorer", icon: <FolderOpen size={14} />, onClick: () => void api.reveal(c.path).catch((e) => toast({ kind: "error", title: "Couldn't open Explorer", body: errText(e) })) },
    { label: "Copy file path", icon: <Copy size={14} />, onClick: () => void navigator.clipboard.writeText(c.path).then(() => toast({ kind: "info", title: "Path copied", ttl: 1800 })) },
    { label: "Delete…", icon: <Trash2 size={14} />, danger: true, divider: true, onClick: () => setDeleting(c) },
  ];

  const doRename = async () => {
    if (!renaming) return;
    try {
      await api.clipRename(renaming.id, renameText);
      setRenaming(null);
      void load();
    } catch (e) {
      toast({ kind: "error", title: "Couldn't rename", body: errText(e) });
    }
  };

  const doDelete = async () => {
    if (!deleting) return;
    try {
      await api.clipDelete(deleting.id);
      toast({ kind: "info", title: "Moved to the Recycle Bin", body: deleting.fileName });
      setDeleting(null);
      void load();
      refresh();
    } catch (e) {
      toast({ kind: "error", title: "Couldn't delete", body: errText(e) });
      setDeleting(null);
    }
  };

  return (
    <div className="flex h-full flex-col">
      <div className="flex flex-wrap items-center gap-3 px-6 pb-3 pt-5">
        <div className="relative min-w-[220px] flex-1 max-w-md">
          <Search size={15} className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-faint" />
          <TextInput value={search} onChange={(e) => setSearch(e.target.value)} placeholder="Search clips or games…" className="pl-9 pr-9" aria-label="Search clips" />
          {search && (
            <button aria-label="Clear search" onClick={() => setSearch("")} className="absolute right-2.5 top-1/2 -translate-y-1/2 text-faint hover:text-text">
              <X size={14} />
            </button>
          )}
        </div>
        <Select
          width="w-56"
          value={game}
          onChange={setGame}
          options={[{ value: "", label: `All games (${allCount})` }, ...games.map((g) => ({ value: g.game, label: `${g.game} (${g.count})` }))]}
        />
        <Select width="w-48" value={sort} onChange={setSort} options={SORTS} />
        <Button size="sm" variant={favOnly ? "secondary" : "ghost"} icon={<Star size={14} fill={favOnly ? "currentColor" : "none"} className={favOnly ? "text-warn" : ""} />} onClick={() => setFavOnly((v) => !v)}>
          Favorites
        </Button>
        <div className="flex-1" />
        <Button size="sm" variant={selecting ? "secondary" : "ghost"} icon={<ListChecks size={14} />} onClick={() => (selecting ? exitSelect() : setSelecting(true))}>
          {selecting ? "Done" : "Select"}
        </Button>
        <Button size="sm" variant="ghost" icon={<RefreshCw size={14} className={scanning ? "animate-spin" : ""} />} onClick={() => { void api.libraryRescan(); }} disabled={scanning}>
          {scanning ? "Scanning…" : "Rescan"}
        </Button>
      </div>

      {scanning && (
        <div className="mx-6 mb-3 flex items-center gap-3 rounded-xl border border-line bg-panel px-4 py-2.5 text-[12.5px] text-dim">
          <Loader2 size={14} className="animate-spin text-accent" />
          <span className="min-w-0 flex-1 truncate">
            {prog && prog.total > 0 ? `Reading new videos: ${prog.done} of ${prog.total}` : "Looking for videos…"}
            {prog?.current ? ` — ${prog.current}` : ""}
          </span>
          {prog && prog.total > 0 && (
            <div className="h-1.5 w-40 overflow-hidden rounded-sm bg-track">
              <div className="bg-accent h-full transition-all" style={{ width: `${(prog.done / Math.max(1, prog.total)) * 100}%` }} />
            </div>
          )}
        </div>
      )}

      {selecting && (
        <div className="mx-6 mb-3 flex flex-wrap items-center gap-3 rounded-xl border border-accent/40 bg-accent/[0.08] px-4 py-2.5 text-[13px]">
          <span className="font-semibold">{selected.size} selected</span>
          <span className="text-dim">Click clips to tick them · Shift-click selects a range · Ctrl+A selects all</span>
          <div className="flex-1" />
          <Button size="sm" variant="ghost" onClick={() => void selectAll()} disabled={selectingAll || selected.size >= total}>{selectingAll ? "Selecting…" : `Select all ${total}`}</Button>
          <Button size="sm" variant="ghost" onClick={() => { setSelected(new Set()); setLastIdx(null); }} disabled={!selected.size}>Clear</Button>
          <Button size="sm" variant="danger" icon={<Trash2 size={14} />} disabled={!selected.size} onClick={() => setBulkConfirm(true)}>Delete {selected.size || ""}</Button>
        </div>
      )}

      <div className="min-h-0 flex-1 overflow-y-auto px-6 pb-10">
        {loading && clips.length === 0 ? (
          <div className="grid gap-3" style={{ gridTemplateColumns: "repeat(auto-fill,minmax(250px,1fr))" }}>
            {Array.from({ length: 8 }).map((_, i) => (
              <div key={i} className="skeleton aspect-[16/12] rounded-card" />
            ))}
          </div>
        ) : clips.length === 0 ? (
          <EmptyState searching={!!dSearch || !!game || favOnly} saveDir={saveDir} scanning={scanning} clear={() => { setSearch(""); setGame(""); setFavOnly(false); }} />
        ) : (
          <>
            <div className="mb-3 text-[12.5px] text-faint">
              {total} {total === 1 ? "clip" : "clips"}
              {(dSearch || game) && " match"}
            </div>
            <div className="grid gap-3" style={{ gridTemplateColumns: "repeat(auto-fill,minmax(250px,1fr))" }}>
              {clips.map((c, i) => (
                <ClipCard key={c.id} clip={c} favorite={favorites.has(c.id)} onStar={() => void toggleFavorite(c)} selecting={selecting} selected={selected.has(c.id)} onOpen={(e) => clickCard(c, i, e)} onMenu={(e) => { e.preventDefault(); if (selecting) return; setMenu({ x: e.clientX, y: e.clientY, clip: c }); }} />
              ))}
            </div>
            <div ref={sentinel} className="h-10" />
            {more && <div className="flex justify-center py-4"><Loader2 className="animate-spin text-faint" size={18} /></div>}
          </>
        )}
      </div>

      {menu && <ContextMenu x={menu.x} y={menu.y} items={items(menu.clip)} onClose={() => setMenu(null)} />}

      {playing && (
        <Player
          clip={playing}
          onClose={() => setPlaying(null)}
          onRename={() => { setRenaming(playing); setRenameText(playing.fileName.replace(/\.[^.]+$/, "")); }}
          onDelete={() => setDeleting(playing)}
          onEdit={() => { setEditing(playing); setPlaying(null); }}
          favorite={favorites.has(playing.id)}
          onFavorite={() => void toggleFavorite(playing)}
        />
      )}


      {editing && <Editor clip={editing} onClose={() => setEditing(null)} onSaved={() => { setEditing(null); void load(); refresh(); }} />}

      <Modal open={!!renaming} onClose={() => setRenaming(null)} title="Rename clip">
        <p className="mb-3 text-[13px] text-dim">This renames the file on your drive. The file type ({renaming?.fileName.split(".").pop()}) stays the same.</p>
        <TextInput autoFocus value={renameText} onChange={(e) => setRenameText(e.target.value)} onKeyDown={(e) => e.key === "Enter" && void doRename()} />
        <div className="mt-5 flex justify-end gap-2">
          <Button variant="ghost" onClick={() => setRenaming(null)}>Cancel</Button>
          <Button variant="primary" onClick={() => void doRename()} disabled={!renameText.trim()}>Rename</Button>
        </div>
      </Modal>

      <Modal open={bulkConfirm} onClose={() => !bulkBusy && setBulkConfirm(false)} title={`Delete ${selected.size} clip${selected.size === 1 ? "" : "s"}?`}>
        <p className="text-[13.5px] text-dim">
          <span className="font-semibold text-text">{selected.size} clip{selected.size === 1 ? "" : "s"}</span> will be moved to the Windows Recycle Bin. You can restore them from there if you change your mind.
        </p>
        <div className="mt-5 flex justify-end gap-2">
          <Button variant="ghost" onClick={() => setBulkConfirm(false)} disabled={bulkBusy}>Cancel</Button>
          <Button variant="danger" icon={<Trash2 size={14} />} disabled={bulkBusy} onClick={() => void doBulkDelete()}>{bulkBusy ? "Deleting…" : `Move ${selected.size} to Recycle Bin`}</Button>
        </div>
      </Modal>

      <Modal open={!!deleting} onClose={() => setDeleting(null)} title="Delete this clip?">
        <p className="text-[13.5px] text-dim">
          <span className="font-semibold text-text">{deleting?.fileName}</span> will be moved to the Windows Recycle Bin. You can restore it from there if you change your mind.
        </p>
        <div className="mt-5 flex justify-end gap-2">
          <Button variant="ghost" onClick={() => setDeleting(null)}>Cancel</Button>
          <Button variant="danger" onClick={() => { const had = playing && deleting && playing.id === deleting.id; if (had) setPlaying(null); void doDelete(); }} icon={<Trash2 size={14} />}>Move to Recycle Bin</Button>
        </div>
      </Modal>
    </div>
  );
}

function EmptyState({ searching, saveDir, scanning, clear }: { searching: boolean; saveDir: string; scanning: boolean; clear: () => void }) {
  return (
    <div className="mx-auto mt-10 flex max-w-md flex-col items-center text-center">
      <div className="mb-3 text-accent">
        <Film size={28} />
      </div>
      {searching ? (
        <>
          <h2 className="font-display text-xl font-semibold">No clips match</h2>
          <p className="mt-2 text-[13.5px] text-dim">Try a different search or game filter.</p>
          <Button className="mt-5" onClick={clear}>Clear filters</Button>
        </>
      ) : scanning ? (
        <>
          <h2 className="font-display text-xl font-semibold">Looking through your clips…</h2>
          <p className="mt-2 text-[13.5px] text-dim">Large libraries take a moment the first time. You can keep using Rewind.</p>
        </>
      ) : (
        <>
          <h2 className="font-display text-xl font-semibold">No clips yet</h2>
          <p className="mt-2 text-[13.5px] leading-relaxed text-dim">
            Press a clip hotkey (like <kbd className="rounded bg-raised px-1.5 py-0.5 text-xs">Alt+F8</kbd>) while Rewind is recording, and your clip shows up here.
            Videos you already have in your clips folder appear automatically too — including ones from Medal or OBS.
          </p>
          <div className="mt-4 max-w-full truncate rounded-lg border border-line bg-panel px-3 py-2 text-[12px] text-faint">{saveDir}</div>
          <Button className="mt-4" icon={<FolderOpen size={14} />} onClick={() => void api.openFolder(saveDir)}>Open clips folder</Button>
        </>
      )}
    </div>
  );
}
