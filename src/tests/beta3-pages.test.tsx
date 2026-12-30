import { DiscordIcon } from "../App";
import { canAnimate } from "../HeroAtmosphere";
import { installedModsSchema } from "../ipc/contracts";
import { renderToStaticMarkup as render } from "react-dom/server";
import { expect, it } from "vitest";
import { filterMods, ModCards, Mods } from "../Pages";
import type { InstalledMod } from "../ipc/runtime";
import { ramRecommendation, ramRisk } from "../ram";

const items: InstalledMod[] = [
  { kind: "official", category: "mod", name: "Cobblemon", id: "cobblemon", path: "mods/cobblemon.jar", sizeBytes: 1000, verified: true, version: "1", description: "", authors: [] },
  { kind: "optional", category: "mod", name: "Mapa", id: "mapa", path: "mods/mapa.jar", sizeBytes: 2000, verified: false, version: "", description: "", authors: [] },
  { kind: "official", category: "config", name: "Config", id: "", path: "config/a.json", sizeBytes: 1, verified: true, version: "", description: "", authors: [] },
];

it("filtra mods por origem, nome, ID e arquivo", () => {
  expect(filterMods(items, "Todos", "")).toHaveLength(2);
  expect(filterMods(items, "Oficiais", "COBBLEMON")).toEqual([items[0]]);
  expect(filterMods(items, "Opcionais", "mapa.jar")).toEqual([items[1]]);
  expect(filterMods(items, "Oficiais", "mapa")).toEqual([]);
});

it("expõe a seleção de grade e lista com botões acessíveis", () => {
  for (const view of ["Grade", "Lista"] as const) {
    const html = render(<Mods initialView={view} />);
    expect(html).toContain(`title="${view}" aria-pressed="true"`);
    expect(html).toContain('aria-label="Buscar mods"');
    expect(html).toContain('aria-label="Filtrar mods"');
  }
});

it("identifica os avisos de RAM e recomendações por memória utilizável", () => {
  expect(ramRisk(15, 15.94 * 1024, 8 * 1024)).toEqual({ danger: true, aboveFree: true });
  expect(ramRisk(6, 16 * 1024, 8 * 1024)).toEqual({ danger: false, aboveFree: false });
  expect([6, 10, 16, 24].map(n => ramRecommendation(n * 1024))).toEqual(["3–4 GB", "4 GB", "6 GB", "6–8 GB"]);
});

it("renderiza somente a integridade confirmada e não aceita caminhos pessoais", () => {
  const data = installedModsSchema.parse({ schemaVersion: 1, items });
  for (const view of ["Grade", "Lista"] as const) {
    const html = render(<ModCards matches={filterMods(data.items, "Todos", "")} view={view} />);
    expect(html).toContain('data-view="' + view + '"');
    expect(html).toContain("Cobblemon");
    expect(html).toContain("Oficial · Ed25519");
    expect(html).toContain("SHA-256 conferido com o inventário local");
    expect(html).toContain("Opcional");
    expect(html).not.toContain("Config");
  }
  for (const path of ["X:/Profiles/test/a.jar", "../mods/a.jar", "/home/test"]) {
    expect(installedModsSchema.safeParse({ ...data, items: [{ ...items[0], path }] }).success).toBe(false);
  }
  expect(installedModsSchema.safeParse({ ...data, schemaVersion: 2 }).success).toBe(false);
  expect(installedModsSchema.safeParse({ ...data, items: [{ ...items[1], verified: true }] }).success).toBe(false);
});

it("usa o símbolo do Discord em SVG local", () => {
  const svg = render(<DiscordIcon />);
  expect(svg).toContain('fill="currentColor"');
  expect(svg).toContain('<path d="M20.317');
  expect(svg).not.toContain("href");
});

it("pausa toda a atmosfera fora da Home, sem foco, em OLED, desempenho, jogo e movimento reduzido", () => {
  const ready = { home: true, theme: "dark", performance: false, foreground: true, playing: false };
  expect(canAnimate(ready, true)).toBe(true);
  for (const change of [{ home: false }, { theme: "oled" }, { performance: true }, { foreground: false }, { playing: true }]) {
    expect(canAnimate({ ...ready, ...change }, true)).toBe(false);
  }
  expect(canAnimate(ready, false)).toBe(false);
});
