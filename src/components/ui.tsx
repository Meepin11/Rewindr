import { useEffect, useLayoutEffect, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ChevronDown, X } from "lucide-react";
import { clsx } from "../lib/format";

type BtnProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "primary" | "secondary" | "ghost" | "danger";
  size?: "sm" | "md";
  icon?: ReactNode;
};

export function Button({ variant = "secondary", size = "md", icon, className, children, ...p }: BtnProps) {
  const base =
    "inline-flex items-center justify-center gap-2 rounded-lg font-medium transition-all duration-150 disabled:pointer-events-none whitespace-nowrap";
  const sizes = size === "sm" ? "h-8 px-3 text-[13px]" : "h-9 px-4 text-[13.5px]";
  const variants = {
    primary: "border border-control bg-action text-on-action hover:bg-action-hover",
    secondary: "bg-raised border border-line-strong text-text hover:bg-hover hover:border-accent",
    ghost: "text-dim hover:text-text hover:bg-hover",
    danger: "bg-bad/10 border border-bad/30 text-bad hover:bg-bad/15",
  }[variant];
  return (
    <button className={clsx(base, sizes, variants, className)} {...p}>
      {icon}
      {children}
    </button>
  );
}

export function IconButton({
  children,
  label,
  className,
  ...p
}: ButtonHTMLAttributes<HTMLButtonElement> & { label: string }) {
  return (
    <button
      aria-label={label}
      title={label}
      className={clsx(
        "grid h-8 w-8 place-items-center rounded-lg text-dim transition hover:bg-hover hover:text-text",
        className,
      )}
      {...p}
    >
      {children}
    </button>
  );
}

export function Toggle({ checked, onChange, label, disabled }: { checked: boolean; onChange: (v: boolean) => void; label?: string; disabled?: boolean }) {
  return (
    <button
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={clsx(
        "relative h-[22px] w-[40px] shrink-0 rounded-lg transition-colors duration-200",
        checked ? "bg-action hover:bg-action-hover" : "bg-track hover:bg-control",
      )}
    >
      <span
        className={clsx(
          "absolute top-[3px] h-4 w-4 rounded-sm bg-on-action transition-all duration-200",
          checked ? "left-[21px]" : "left-[3px]",
        )}
      />
    </button>
  );
}

export function Select<T extends string | number>({
  value,
  onChange,
  options,
  disabled,
  className,
  width,
}: {
  value: T;
  onChange: (v: T) => void;
  options: { value: T; label: string; disabled?: boolean; hint?: string }[];
  disabled?: boolean;
  className?: string;
  width?: string;
}) {
  return (
    <div className={clsx("relative", width ?? "w-full", className)}>
      <select
        value={String(value)}
        disabled={disabled}
        onChange={(e) => {
          const raw = e.target.value;
          const match = options.find((o) => String(o.value) === raw);
          if (match) onChange(match.value);
        }}
        className="h-9 w-full cursor-pointer rounded-lg border border-control bg-raised pl-3 pr-9 text-[13.5px] text-text transition hover:border-accent disabled:cursor-not-allowed"
      >
        {options.map((o) => (
          <option key={String(o.value)} value={String(o.value)} disabled={o.disabled}>
            {o.label}
            {o.hint ? `  ${o.hint}` : ""}
          </option>
        ))}
      </select>
      <ChevronDown size={15} className="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 text-faint" />
    </div>
  );
}

export function Segmented<T extends string | number>({
  value,
  onChange,
  options,
}: {
  value: T;
  onChange: (v: T) => void;
  options: { value: T; label: string; disabled?: boolean; title?: string }[];
}) {
  return (
    <div className="inline-flex rounded-lg border border-line-strong bg-ink p-0.5">
      {options.map((o) => (
        <button
          key={String(o.value)}
          disabled={o.disabled}
          title={o.title}
          aria-pressed={o.value === value}
          onClick={() => onChange(o.value)}
          className={clsx(
            "h-8 rounded-md px-3.5 text-[13px] font-medium transition-all",
            o.value === value ? "bg-action text-on-action hover:bg-action-hover" : "text-dim hover:bg-hover hover:text-text",
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function Slider({
  value,
  min,
  max,
  step = 1,
  onChange,
  className,
  label,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (v: number) => void;
  className?: string;
  label?: string;
}) {
  const fill = ((value - min) / (max - min)) * 100;
  return (
    <input
      type="range"
      aria-label={label}
      min={min}
      max={max}
      step={step}
      value={value}
      style={{ ["--fill" as string]: `${fill}%` }}
      onChange={(e) => onChange(Number(e.target.value))}
      className={clsx("w-full", className)}
    />
  );
}

export function TextInput({ className, ...p }: React.InputHTMLAttributes<HTMLInputElement>) {
  return (
    <input
      className={clsx(
        "h-9 rounded-lg border border-control bg-ink px-3 text-[13.5px] text-text placeholder:text-faint transition hover:border-accent focus:border-accent focus:outline-none",
        !/(^|\s)w-/.test(className ?? "") && "w-full",
        className,
      )}
      {...p}
    />
  );
}

export function NumberInput({
  value,
  onChange,
  min = 0,
  max = 99999,
  suffix,
  width = "w-24",
}: {
  value: number;
  onChange: (v: number) => void;
  min?: number;
  max?: number;
  suffix?: string;
  width?: string;
}) {
  return (
    <div className="relative inline-block">
      <input
        type="number"
        min={min}
        max={max}
        value={Number.isFinite(value) ? value : 0}
        onChange={(e) => {
          const n = Math.round(Number(e.target.value));
          if (Number.isFinite(n)) onChange(Math.min(max, Math.max(min, n)));
        }}
        className={clsx(
          "h-9 rounded-lg border border-control bg-ink px-3 text-[13.5px] text-text transition hover:border-accent focus:border-accent focus:outline-none",
          width,
          suffix && "pr-9",
        )}
      />
      {suffix && <span className="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 text-xs text-faint">{suffix}</span>}
    </div>
  );
}

export function Badge({ children, tone = "neutral", className }: { children: ReactNode; tone?: "neutral" | "good" | "warn" | "bad" | "accent"; className?: string }) {
  const t = {
    neutral: "text-dim",
    good: "bg-good/10 text-good",
    warn: "bg-warn/10 text-warn",
    bad: "bg-bad/10 text-bad",
    accent: "bg-accent/10 text-accent",
  }[tone];
  return <span className={clsx("inline-flex items-center gap-1 rounded-sm px-1.5 py-0.5 text-[11.5px] font-medium", t, className)}>{children}</span>;
}

export function Card({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={clsx("rounded-card border border-line bg-panel", className)}>{children}</div>;
}

export function Section({ title, description, children, right }: { title: string; description?: string; children: ReactNode; right?: ReactNode }) {
  return (
    <section className="mb-5">
      <div className="mb-2 flex items-end justify-between gap-4">
        <div>
          <h3 className="font-display text-[15px] font-semibold tracking-tight">{title}</h3>
          {description && <p className="mt-0.5 max-w-2xl text-[13px] text-dim">{description}</p>}
        </div>
        {right}
      </div>
      <Card className="divide-y divide-line">{children}</Card>
    </section>
  );
}

export function Row({ label, hint, children, stack }: { label: string; hint?: ReactNode; children: ReactNode; stack?: boolean }) {
  return (
    <div className={clsx("flex gap-5 px-4 py-3", stack ? "flex-col" : "items-center justify-between")}>
      <div className="min-w-0 max-w-[460px]">
        <div className="text-[13.5px] font-medium">{label}</div>
        {hint && <div className="mt-0.5 text-[12.5px] leading-snug text-dim">{hint}</div>}
      </div>
      <div className={clsx("shrink-0", stack && "w-full")}>{children}</div>
    </div>
  );
}

export function Notice({ tone = "info", children, className }: { tone?: "info" | "warn" | "bad" | "good"; children: ReactNode; className?: string }) {
  const t = {
    info: "border-accent/30 bg-accent/[0.08] text-accent",
    warn: "border-warn/30 bg-warn/[0.08] text-warn",
    bad: "border-bad/35 bg-bad/[0.09] text-bad",
    good: "border-good/30 bg-good/[0.08] text-good",
  }[tone];
  return <div className={clsx("rounded-xl border px-4 py-3 text-[13px] leading-snug", t, className)}>{children}</div>;
}

export function Modal({ open, onClose, children, width = "max-w-md", title }: { open: boolean; onClose: () => void; children: ReactNode; width?: string; title?: string }) {
  useEffect(() => {
    if (!open) return;
    const h = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, [open, onClose]);
  if (!open) return null;
  return createPortal(
    <div className="fade-in fixed inset-0 z-[80] grid place-items-center bg-black/60 p-6" onMouseDown={onClose}>
      <div
        role="dialog"
        aria-label={title}
        onMouseDown={(e) => e.stopPropagation()}
        className={clsx("toast-in w-full rounded-2xl border border-line-strong bg-panel p-5 shadow-lg", width)}
      >
        {title && (
          <div className="mb-4 flex items-center justify-between">
            <h2 className="font-display text-lg font-semibold">{title}</h2>
            <IconButton label="Close" onClick={onClose}>
              <X size={16} />
            </IconButton>
          </div>
        )}
        {children}
      </div>
    </div>,
    document.body,
  );
}

export interface MenuItemDef {
  label: string;
  icon?: ReactNode;
  danger?: boolean;
  onClick: () => void;
  divider?: boolean;
}

export function ContextMenu({ x, y, items, onClose }: { x: number; y: number; items: MenuItemDef[]; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ x, y });
  useLayoutEffect(() => {
    const r = ref.current?.getBoundingClientRect();
    if (!r) return;
    setPos({ x: Math.min(x, window.innerWidth - r.width - 8), y: Math.min(y, window.innerHeight - r.height - 8) });
  }, [x, y]);
  useEffect(() => {
    const close = () => onClose();
    const key = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("mousedown", close);
    window.addEventListener("blur", close);
    window.addEventListener("keydown", key);
    window.addEventListener("wheel", close, { passive: true });
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("blur", close);
      window.removeEventListener("keydown", key);
      window.removeEventListener("wheel", close);
    };
  }, [onClose]);
  return createPortal(
    <div
      ref={ref}
      onMouseDown={(e) => e.stopPropagation()}
      style={{ left: pos.x, top: pos.y }}
      className="toast-in fixed z-[90] min-w-[200px] rounded-xl border border-line-strong bg-raised p-1 shadow-lg"
    >
      {items.map((it, i) => (
        <div key={i}>
          {it.divider && <div className="my-1 h-px bg-line" />}
          <button
            onClick={() => {
              onClose();
              it.onClick();
            }}
            className={clsx(
              "flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-[13px] transition",
              it.danger ? "text-bad hover:bg-bad/15" : "text-text hover:bg-hover",
            )}
          >
            <span className="grid w-4 place-items-center text-dim">{it.icon}</span>
            {it.label}
          </button>
        </div>
      ))}
    </div>,
    document.body,
  );
}

export function Spinner({ size = 16 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" className="animate-spin text-dim" fill="none">
      <circle cx="12" cy="12" r="9" stroke="currentColor" strokeWidth="3" opacity=".25" />
      <path d="M21 12a9 9 0 0 0-9-9" stroke="currentColor" strokeWidth="3" strokeLinecap="round" />
    </svg>
  );
}
