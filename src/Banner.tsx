import { CheckCircle2, CircleAlert, Zap } from "lucide-react";

/** Tiny always-on-top banner shown in the top-left corner when a clip is saved (its own transparent window). */
export function Banner() {
  const q = new URLSearchParams(location.search);
  const kind = q.get("kind") ?? "info";
  const title = q.get("title") ?? "";
  const body = q.get("body") ?? "";
  const err = kind === "error";
  const done = kind === "success";
  return (
    <div className="banner-in m-2 flex w-[400px] items-center gap-3.5 overflow-hidden rounded-2xl border border-line-strong bg-panel px-4 py-3 shadow-md">
      <div className={"grid h-8 w-8 shrink-0 place-items-center " + (err ? "text-bad" : done ? "text-good" : "text-accent")}>
        {err ? <CircleAlert size={24} /> : done ? <CheckCircle2 size={24} /> : <Zap size={24} />}
      </div>
      <div className="min-w-0">
        <div className="font-display text-[15px] font-semibold text-text">{title}</div>
        <div className="mt-0.5 line-clamp-2 text-[12.5px] leading-snug text-dim">{body}</div>
      </div>
    </div>
  );
}
