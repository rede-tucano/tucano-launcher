import { afterEach, expect, it, vi } from "vitest";
import { appearanceAttributes, readAppearance, saveAppearance } from "../appearance";

it("calcula o período em Brasília e suspende os efeitos sem apagar preferências", () => {
  const dark = readAppearance();
  for (const [hour, period] of [["09", "morning"], ["15", "afternoon"], ["21", "night"]]) {
    expect(appearanceAttributes(dark, new Date("2026-04-05T" + hour + ":00Z")))
      .toMatchObject({ period, glass: "true", veil: "true" });
  }
  for (const mode of [{ theme: "oled" } as const, { performance: true }]) {
    expect(appearanceAttributes({ ...dark, ...mode })).toMatchObject({ glass: "false", veil: "false", glow: "false" });
  }
  expect(appearanceAttributes({ ...dark, glass: false, veil: false }))
    .toMatchObject({ glass: "false", veil: "false", glow: "true" });
});

afterEach(() => vi.unstubAllGlobals());

it("mantém Escuro/OLED, desempenho e brilho independentes entre sessões", () => {
  const entries = new Map<string, string>();
  vi.stubGlobal("window", { localStorage: {
    getItem: (key: string) => entries.get(key),
    setItem: (key: string, value: string) => entries.set(key, value),
  } });
  expect(readAppearance()).toEqual({ theme: "dark", performance: false, glow: true });
  for (const theme of ["oled", "dark"] as const) {
    for (const performance of [true, false]) {
      for (const glow of [false, true]) {
        const next = { theme, performance, glow };
        saveAppearance(next);
        expect(readAppearance()).toEqual(next);
      }
    }
  }
  const extra = { ...readAppearance(), nick: "privado" };
  saveAppearance(extra);
  expect(entries.size).toBe(1);
  expect([...entries.values()][0]).not.toContain("privado");
});

it.each(["{", "null", '{"theme":"other","glow":true,"performance":false}',
  '{"theme":"oled","glow":0,"performance":true}'])("descarta preferências inválidas %s", raw => {
  vi.stubGlobal("window", { localStorage: { getItem: () => raw } });
  expect(readAppearance()).toEqual({ theme: "dark", performance: false, glow: true });
});

it("tolera armazenamento bloqueado", () => {
  vi.stubGlobal("window", { get localStorage() { throw new Error("Bloqueado"); } });
  expect(() => saveAppearance(readAppearance())).not.toThrow();
});
