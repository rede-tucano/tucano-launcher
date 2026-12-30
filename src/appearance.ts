import { useLayoutEffect, useState } from "react";
import { z } from "zod";

const schema = z.strictObject({
  theme: z.enum(["dark", "oled"]),
  performance: z.boolean(),
  glow: z.boolean(),
  glass: z.boolean().optional(),
  veil: z.boolean().optional(),
});
export type Appearance = z.infer<typeof schema>;

const key = "tucano.appearance.v1";

export function clearAppearance() {
  window.localStorage.removeItem(key);
}
const defaults: Appearance = { theme: "dark", performance: false, glow: true };

export function readAppearance(): Appearance {
  if (typeof window === "undefined") return defaults;
  try {
    const value: unknown = JSON.parse(window.localStorage.getItem(key) ?? "null");
    return schema.safeParse(value).data ?? defaults;
  } catch {
    return defaults;
  }
}

export function saveAppearance(next: Appearance) {
  const parsed = schema.safeParse(next);
  if (!parsed.success) return;
  try {
    window.localStorage.setItem(key, JSON.stringify(parsed.data));
  } catch {
    // Com armazenamento local bloqueado, a escolha vale só para esta sessão.
  }
}

const brasilia = new Intl.DateTimeFormat("pt-BR", {
  timeZone: "America/Sao_Paulo", hourCycle: "h23", hour: "2-digit",
});

export function appearanceAttributes(value: Appearance, now = new Date()) {
  const effects = value.theme === "dark" && !value.performance;
  const hour = Number(brasilia.format(now));
  return {
    theme: value.theme,
    perf: String(value.performance),
    glass: String(effects && value.glass !== false),
    glow: String(effects && value.glow),
    veil: String(effects && value.veil !== false),
    period: hour < 6 || hour >= 18 ? "night" : hour < 12 ? "morning" : "afternoon",
  };
}

export function applyAppearance(value: Appearance) {
  Object.assign(document.documentElement.dataset, appearanceAttributes(value));
}

export function useAppearance() {
  const [appearance, setAppearance] = useState(readAppearance);
  useLayoutEffect(() => {
    applyAppearance(appearance);
    if (appearanceAttributes(appearance).veil === "false") return;
    const clock = window.setInterval(() => applyAppearance(appearance), 60_000);
    return () => window.clearInterval(clock);
  }, [appearance]);
  function onAppearance(next: Appearance) {
    setAppearance(next);
    saveAppearance(next);
  }
  return { appearance, onAppearance };
}
