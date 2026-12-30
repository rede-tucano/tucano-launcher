import { renderToStaticMarkup as render } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { version } from "../../package.json";
import { Mods, Pages } from "../Pages";
import { Settings, type SettingsProps } from "../Settings";

const props: SettingsProps = {
  appearance: { theme: "dark", performance: false, glow: true },
  preferences: { busy: false, memory: null, message: "", update: vi.fn() },
  onClose: vi.fn(),
  onAppearance: vi.fn(),
};

const sections = [
  ["Geral", "Gerenciar contas"],
  ["Aparência", "OLED"],
  ["Java", "Temurin JRE 21"],
  ["Armazenamento", "Pastas Protegidas"],
  ["Privacidade", "mc-heads.net"],
  ["Sobre", "Versão " + version],
] as const;

it.each(sections)("seleciona a aba %s e expõe o painel correspondente", (section, content) => {
  const html = render(<Settings {...props} initialSection={section} />);
  const index = sections.findIndex(([name]) => name === section);
  expect(html.match(/role="tab"/g)).toHaveLength(6);
  expect(html.match(/aria-selected="true"/g)).toHaveLength(1);
  expect(html).toContain('id="settings-tab-' + index + '" role="tab" aria-selected="true"');
  expect(html).toContain('id="settings-panel-' + index + '" role="tabpanel" aria-labelledby="settings-tab-' + index + '"');
  expect(html).toContain("<h2>" + section + "</h2>");
  expect(html).toContain(content);
  expect(html.includes("Medir novamente")).toBe(section === "Java");
  expect(html.includes("Verificar pack")).toBe(section === "Armazenamento");
  expect(html.includes("Carregando preferências")).toBe(section === "Geral" || section === "Java");
  expect(html).toContain('<main class="settings" tabindex="-1">');
  expect(html).not.toContain("<h1 tabindex");
  expect(html).toContain('aria-label="Fechar configurações"');
});

it("suspende o brilho no modo de desempenho", () => {
  const html = render(<Settings {...props} initialSection="Aparência" appearance={{ ...props.appearance, performance: true }} />);
  expect(html).toMatch(/aria-label="Modo de desempenho"[^>]*checked/);
  expect(html).toMatch(/aria-label="Brilho ambiente da arte"[^>]*disabled/);
  expect(html).not.toMatch(/aria-label="Brilho ambiente da arte"[^>]*checked/);
});

it("mostra o tema selecionado entre duas opções nativas", () => {
  const html = render(<Settings {...props} initialSection="Aparência" appearance={{ ...props.appearance, theme: "oled" }} />);
  expect(html.match(/type="radio"/g)).toHaveLength(2);
  expect(html).toMatch(/<input(?=[^>]*value="oled")(?=[^>]*checked)/);
});

it("oferece limpeza do cache sem simular dados do disco", () => {
  const html = render(<Settings {...props} initialSection="Armazenamento" />);
  expect(html).not.toMatch(/\d+ (GB|MB)/);
  expect(html).toMatch(/<button>Limpar cache/);
  for (const path of ["saves/", "screenshots/", "sidemods/", "logs/", "sidemods.json", "options.txt",
    "servers.dat", "tokens.bin", "settings.json", "runtime.json", "accounts.", "mods/", "resourcepacks/"]) {
    expect(html).toContain(path);
  }
  expect(html).not.toContain("shaderpacks");
});

it.each(["Grade", "Lista"] as const)("distingue os mods oficiais dos opcionais em %s", view => {
  const html = render(<Mods initialView={view} />);
  expect(html).toContain("Carregando mods instalados");
  expect(html).not.toContain("Ed25519");
  expect(html).toContain('aria-label="Buscar mods"');
});

it("oferece guias locais expansíveis sem incorporar páginas externas", () => {
  const html = render(<Pages {...props} page="Guias" />);
  const ids = [...html.matchAll(/aria-expanded="false" aria-controls="([^"]+)"/g)];
  expect(ids).toHaveLength(4);
  for (const [, id] of ids) expect(html).toContain(`id="${id}" hidden=""`);
  expect(html).toContain("GitBook");
  expect(html).toContain("Abrir guia");
  expect(html).not.toContain("<a ");
  expect(html).not.toMatch(/<(iframe|script|object|embed)\b/);
});

it("expõe efeitos independentes e suspende os três no OLED", () => {
  const dark = render(<Settings {...props} initialSection="Aparência"
    appearance={{ ...props.appearance, veil: false }} />);
  expect(dark.match(/role="switch"/g)).toHaveLength(4);
  expect(dark).toMatch(/aria-label="Transparência \(vidro fumê\)"[^>]*checked/);
  expect(dark).not.toMatch(/aria-label="Véu de horário \(Brasília\)"[^>]*checked/);
  const oled = render(<Settings {...props} initialSection="Aparência"
    appearance={{ ...props.appearance, theme: "oled" }} />);
  expect(oled.match(/role="switch"[^>]*disabled/g)).toHaveLength(3);
});

it("explica o compartilhamento e exige confirmação para apagar os dados", () => {
  const html = render(<Pages {...props} page="Configurações" initialSection="Privacidade" />);
  for (const fragment of ["mc-heads.net", "UUID", "outros jogadores", "IP", "apaga", "cache",
    "Apagar todos os dados locais", "<dialog", 'aria-describedby="delete-details"', "Cancelar",
    "cache do Minecraft e do Fabric", "opções do jogo serão preservados", "Excluir tudo"]) {
    expect(html).toContain(fragment);
  }
});

it("oferece verificação de atualizações e informa quando a chave não pode ser consultada", () => {
  const html = render(<Settings {...props} initialSection="Sobre" />);
  expect(html).toContain("Estado indisponível");
  expect(html).toContain("<button>Verificar atualizações");
});
