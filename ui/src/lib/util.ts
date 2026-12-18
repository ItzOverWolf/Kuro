import type { Progress } from "./api";

export function timeAgo(unix: number | null | undefined): string {
  if (!unix) return "";
  const s = Math.max(0, Date.now() / 1000 - unix);
  if (s < 60) return "just now";
  const m = s / 60;
  if (m < 60) return `${Math.floor(m)} min ago`;
  const h = m / 60;
  if (h < 24) return `${Math.floor(h)} h ago`;
  const d = h / 24;
  if (d < 2) return "yesterday";
  if (d < 7) return `${Math.floor(d)} days ago`;
  return new Date(unix * 1000).toLocaleDateString(undefined, {
    day: "numeric",
    month: "short",
    year: d > 300 ? "numeric" : undefined,
  });
}

const pad = (n: number) => String(n).padStart(2, "0");

export function clock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  return h ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
}

export function epLabel(n: number | null | undefined): string {
  if (n == null) return "–";
  return Number.isInteger(n) ? String(n) : n.toFixed(1);
}

/** Stable hue per title, for placeholder art. */
export function hue(s: string): number {
  let h = 0;
  for (const c of s) h = (h * 31 + c.charCodeAt(0)) % 360;
  return h;
}

export function formatLabel(f: string | null | undefined): string {
  const map: Record<string, string> = {
    TV: "TV",
    TV_SHORT: "TV Short",
    MOVIE: "Movie",
    OVA: "OVA",
    ONA: "ONA",
    SPECIAL: "Special",
    MUSIC: "Music",
  };
  return f ? map[f] ?? f : "";
}

/** 0..1 how far into an episode you are (1 when watched). */
export function fraction(p: Progress | null | undefined): number {
  if (!p) return 0;
  if (p.watched) return 1;
  return p.duration > 0 ? Math.min(1, p.position / p.duration) : 0;
}

export function inProgress(p: Progress | null | undefined): boolean {
  return !!p && !p.watched && p.position > 15;
}
