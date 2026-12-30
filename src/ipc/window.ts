import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

export type WindowAction = "minimize" | "toggleMaximize" | "close";

export function operateWindow(action: WindowAction) {
  return getCurrentWindow()[action]();
}

export function watchWindow(onMaximized: (value: boolean) => void, onError: (message: string) => void) {
  if (!isTauri()) return;
  const app = getCurrentWindow();
  let active = true;
  let unlisten: (() => void) | undefined;
  let sequence = 0;
  async function refresh() {
    const request = ++sequence;
    try {
      const maximized = await app.isMaximized();
      if (active && request === sequence) onMaximized(maximized);
    } catch {
      if (active) onError("Não foi possível consultar o tamanho da janela.");
    }
  }
  void refresh();
  void app.onResized(refresh).then(stop => {
    if (active) unlisten = stop;
    else stop();
  }).catch(() => {
    if (active) onError("Não foi possível acompanhar a janela.");
  });
  return () => { active = false; unlisten?.(); };
}

export function showAfterPaint(onError: (message: string) => void) {
  if (!isTauri()) return;
  let active = true;
  async function show() {
    try {
      await getCurrentWindow().show();
    } catch {
      if (active) onError("Falha ao exibir a janela. Tentando novamente…");
    } finally {
      active = false;
    }
  }
  let frame = requestAnimationFrame(() => {
    frame = requestAnimationFrame(() => { void show(); });
  });
  return () => { active = false; cancelAnimationFrame(frame); };
}
