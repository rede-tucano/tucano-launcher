import { readFileSync } from "node:fs";
import { afterEach, expect, it, vi } from "vitest";
import { showAfterPaint, watchWindow } from "../ipc/window";
import config from "../../src-tauri/tauri.conf.json";

const app = vi.hoisted(() => ({ show: vi.fn(), onResized: vi.fn(), isMaximized: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => app }));
afterEach(() => vi.unstubAllGlobals());

it("exibe a janela após o primeiro paint", () => {
  const frames: FrameRequestCallback[] = [];
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => frames.push(fn));
  showAfterPaint(vi.fn());
  frames.shift()?.(0);
  expect(app.show).not.toHaveBeenCalled();
  frames.shift()?.(16);
  expect(app.show).toHaveBeenCalledOnce();
});

it("remove o listener mesmo quando a inscrição resolve após a desmontagem", async () => {
  const stop = vi.fn();
  app.onResized.mockResolvedValue(stop);
  const update = vi.fn();
  watchWindow(update, vi.fn())?.();
  await Promise.resolve();
  expect(stop).toHaveBeenCalledOnce();
  expect(update).not.toHaveBeenCalled();
});

it("inicia oculta sem moldura e mantém recuperação nativa fora da WebView", () => {
  expect(config.app.windows[0]).toMatchObject({ visible: false, decorations: false, shadow: true, minWidth: 720, minHeight: 480 });
  expect(config.app.security.csp).toContain("font-src 'self'");
  const setup = readFileSync("src-tauri/src/lib.rs", "utf8");
  expect(setup).toMatch(/sleep\([\s\S]*?is_visible\(\)[\s\S]*?is_minimized\(\)[\s\S]*?window\.show\(\)/);
});
