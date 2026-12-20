// Applies the appearance settings as CSS variables on <html>. Every colour in
// the interface comes from these variables, so a change shows at once.

import type { Settings } from "./api";
import { getCurrentWebview } from "@tauri-apps/api/webview";

type Tone = { surfaces: [string, string, string, string]; borders: [string, string]; text: [string, string, string] };

export const tones: Record<string, Tone & { label: string }> = {
  warm: {
    label: "Charcoal",
    surfaces: ["#100d0c", "#171311", "#1f1916", "#2a221e"],
    borders: ["#2a211d", "#3d3029"],
    text: ["#f4ece7", "#ae9f97", "#716560"],
  },
  neutral: {
    label: "Graphite",
    surfaces: ["#0f0f10", "#161618", "#1e1e21", "#28282c"],
    borders: ["#232326", "#36363b"],
    text: ["#f2f2f3", "#a3a3aa", "#6b6b72"],
  },
  cool: {
    label: "Slate",
    surfaces: ["#0b0f14", "#11161d", "#18202a", "#222c38"],
    borders: ["#1c2530", "#2d3a49"],
    text: ["#eef3f8", "#9aa8b8", "#627083"],
  },
  black: {
    label: "Black",
    surfaces: ["#000000", "#0b0b0b", "#151515", "#1f1f1f"],
    borders: ["#1b1b1b", "#2d2d2d"],
    text: ["#f5f5f5", "#a3a3a3", "#6b6b6b"],
  },
};

/** Accent presets; any other colour can be picked too. */
export const accents: { name: string; color: string }[] = [
  { name: "Ember", color: "#ff7a33" },
  { name: "Flame", color: "#ffb347" },
  { name: "Crimson", color: "#f43f5e" },
  { name: "Orchid", color: "#c084fc" },
  { name: "Iris", color: "#818cf8" },
  { name: "Sky", color: "#38bdf8" },
  { name: "Mint", color: "#34d399" },
  { name: "Lime", color: "#a3e635" },
];

function luminance(hex: string) {
  const n = parseInt(hex.slice(1), 16);
  const ch = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * ch[0]! + 0.7152 * ch[1]! + 0.0722 * ch[2]!;
}

let lastScale = 100;

export function applyTheme(s: Pick<Settings, "accent" | "tone" | "density" | "radius" | "font_scale" | "reduce_motion">) {
  const root = document.documentElement.style;
  const t = tones[s.tone] ?? tones.warm!;
  const accent = /^#[0-9a-f]{6}$/i.test(s.accent) ? s.accent : "#ff7a33";
  root.setProperty("--accent", accent);
  // Text on accent-coloured buttons: dark on light accents, white on dark ones.
  root.setProperty("--accent-ink", luminance(accent) > 0.3 ? "#1a0b03" : "#ffffff");
  ["--surface-0", "--surface-1", "--surface-2", "--surface-3"].forEach((v, i) => root.setProperty(v, t.surfaces[i]!));
  root.setProperty("--border", t.borders[0]);
  root.setProperty("--border-strong", t.borders[1]);
  root.setProperty("--text", t.text[0]);
  root.setProperty("--text-dim", t.text[1]);
  root.setProperty("--text-faint", t.text[2]);
  const r = Math.max(0, Math.min(24, s.radius));
  root.setProperty("--radius", `${r}px`);
  root.setProperty("--radius-sm", `${Math.round(r * 0.7)}px`);
  // Scales the whole interface, like browser zoom (sizes are in px throughout).
  if (lastScale !== s.font_scale) {
    lastScale = s.font_scale;
    getCurrentWebview().setZoom(s.font_scale / 100).catch(() => {});
  }
  document.documentElement.dataset.density = s.density;
  document.documentElement.dataset.motion = s.reduce_motion ? "reduce" : "full";
}
