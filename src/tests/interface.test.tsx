import { renderToStaticMarkup as render } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { App, ServerChip } from "../App";
import { Carousel, nextIndex, ProfileBadge, validNick } from "../Home";
import { readAppearance } from "../appearance";
import { closeDrawer, outsideDialog, Players } from "../Players";
import { Pages } from "../Pages";

describe("Conta local", () => {
  it.each(["abc", "A_0", "A".repeat(16)])("aceita %s", nick => expect(validNick(nick)).toBe(true));
  it.each(["", "ab", "a".repeat(17), "n ick", "ação", "abc!", "abc\n"])("rejeita %s", nick =>
    expect(validNick(nick)).toBe(false));
});

it("usa as versões do snapshot", () => {
  const html = render(<ProfileBadge retry={vi.fn()} profile={{ status: "ready", snapshot: {
    profileId: "tucano-cobblemon", minecraft: "A", loader: { id: "fabric-loader", version: "B" },
    cobblemon: "C", activeJobs: [], revision: 1,
  } }} />);
  expect(html).toContain("A · Fabric");
});
it("carrossel circular com controles apenas para vários destaques", () => {
  expect(nextIndex(0, -1, 3)).toBe(2);
  expect(nextIndex(2, 1, 3)).toBe(0);
  expect(render(<Carousel />)).not.toContain("Próximo destaque");
  expect(render(<Carousel slides={[{ title: "A", text: "B", label: "C" }, { title: "D", text: "E", label: "F" }]} />))
    .toContain("Próximo destaque");
  expect(render(<Carousel slides={[{ title: "A", text: "B", label: "C" }]} />)).not.toContain("<button");
});
it("ao cancelar o drawer por Escape, fecha antes de devolver o foco", () => {
  const calls: string[] = [];
  closeDrawer({ close: () => calls.push("close") }, { focus: () => calls.push("focus") });
  expect(calls).toEqual(["close", "focus"]);
});
it("não simula jogadores ou latência", () => {
  const html = render(<App />);
  expect(html).toContain("Nenhum jogador listado");
  expect(html).toContain("Ping indisponível");
  expect(html).toContain('aria-current="page"');
});
it.each(["Meus Mods", "Guias", "Configurações"] as const)("exibe %s sem conteúdo incorporado", page => {
  const html = render(<Pages page={page} appearance={readAppearance()} onAppearance={vi.fn()} onClose={vi.fn()} preferences={{ busy: false, memory: null, message: "", update: vi.fn() }} />);
  expect(html).not.toContain("<iframe");
  expect(html).toContain(page === "Meus Mods" ? "<h1>Meus Mods</h1>" : "<h2");
});
it("mantém o dock e a lista disponíveis sem servidor configurado", () => {
  const html = render(<App />);
  expect(html).toContain('aria-label="SideMods"');
  expect(html).toContain('aria-label="Diminuir RAM"');
  expect(html).toContain('aria-haspopup="dialog" aria-expanded="false"');
  expect(html).toContain('aria-labelledby="players-title"');
  expect(html).toContain("<h1>Tucano Cobblemon</h1>");
  expect(html.match(/Rede Tucano/g)).toHaveLength(1);
  expect(html.match(/class="status-chip"/g)).toHaveLength(1);
  expect(html).not.toContain("<canvas");
  const chip = render(<ServerChip status={{ kind: "unconfigured" }} />);
  expect(chip).toContain("Aguardando servidor");
  expect(chip).toContain('data-online="false"');
  expect(chip).not.toContain(" ms");
});
it("mostra contagem e latência reais, preservando zero e distinguindo ausência", () => {
  const server = { kind: "online", online: 0, max: 80, pingMs: 0, sample: "complete" } as const;
  const html = render(<ServerChip status={{ ...server, players: [] }} />);
  expect(html).toContain('data-online="true"');
  expect(html).toContain('Servidor Online<b data-tauri-drag-region="true"> · 0 ms');
  const hidden = render(<ServerChip status={{ ...server, players: [], online: null, pingMs: null }} />);
  expect(hidden).toContain("Ping indisponível");
  expect(hidden).not.toContain("0 online");
});

it("mantém a amostra parcial e não pede avatares sem consentimento", () => {
  const html = render(<Players foreground preferences={{ busy: false, memory: null, message: "", update: vi.fn() }}
    status={{ kind: "online", online: 7, max: 12, pingMs: null, sample: "partial",
      players: [{ name: "Tuca", uuid: "b29433cf-6b17-42bc-a01f-905d32d7575b" }] }} />);
  expect(html).toContain("7/12");
  expect(html).toContain("Tuca");
  expect(html).toContain("Lista parcial");
  expect(html).not.toContain("<canvas");
  expect(html).not.toContain("b29433cf");
});

it("só fecha com clique além dos limites do popover", () => {
  const rect = { left: 10, top: 20, right: 50, bottom: 60 };
  expect(outsideDialog(rect, 10, 20)).toBe(false);
  expect(outsideDialog(rect, 9, 30)).toBe(true);
  expect(outsideDialog(rect, 49, 60)).toBe(true);
});
