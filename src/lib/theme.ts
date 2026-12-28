export const themes = {
  default: "Default",
  purple: "Purple",
  "oled-black": "OLED Black",
  midnight: "Midnight",
  forest: "Forest",
  light: "Light",
} as const;

export type Theme = keyof typeof themes;

const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
let active: ViewTransition | undefined;
motion.addEventListener("change", () => {
  if (motion.matches) active?.skipTransition();
});

// Each point follows a fixed ray so the edge always advances. Broad lobes and
// finer ripples spread at different rates, like ink soaking into paper.
function inkEdge(x: number, y: number, reach: number, progress: number) {
  const points: string[] = [];
  for (let i = 0; i < 128; i++) {
    const angle = i * Math.PI / 64;
    const ripple = 0.11 * Math.sin(5 * angle + 0.7)
      + 0.07 * Math.cos(9 * angle - 1.4 + progress)
      + 0.045 * Math.sin(17 * angle + 0.6 - 2 * progress)
      + 0.022 * Math.cos(29 * angle + 3 * progress);
    const radius = reach * progress * (1 + ripple);
    points.push(`${Math.round(x + radius * Math.cos(angle))}px ${Math.round(y + radius * Math.sin(angle))}px`);
  }
  return `polygon(${points.join(",")})`;
}

export function applyTheme(theme: string | null | undefined) {
  const root = document.documentElement;
  const next = theme && Object.prototype.hasOwnProperty.call(themes, theme) ? theme : "default";
  active?.skipTransition();
  active = undefined;
  if (root.dataset.theme !== next) root.dataset.theme = next;
}

export function previewTheme(theme: Theme, origin: Element | null) {
  const root = document.documentElement;
  active?.skipTransition();
  active = undefined;
  if (root.dataset.theme === theme) return;
  if (!origin || motion.matches || document.hidden || root.hasAttribute("data-idle") || !document.startViewTransition) {
    applyTheme(theme);
    return;
  }

  const rect = origin.getBoundingClientRect();
  const x = rect.left + rect.width / 2;
  const y = rect.top + rect.height / 2;
  const farthest = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
  // Allow for the deepest indentation so even the farthest corner is covered.
  const reach = farthest * 1.36;
  const transition = document.startViewTransition(() => {
    // A rapid second choice or Discard can supersede this queued callback.
    if (active === transition) root.dataset.theme = theme;
  });
  active = transition;
  transition.ready.then(() => {
    if (active !== transition) return;
    root.animate(
      [0, 0.18, 0.52, 1].map((p) => ({ clipPath: inkEdge(x, y, reach, p) })),
      { duration: 620, easing: "cubic-bezier(.32,.08,.24,1)", pseudoElement: "::view-transition-new(root)" },
    );
  }).catch(() => transition.skipTransition());
  transition.finished.finally(() => {
    if (active === transition) active = undefined;
  });
}
