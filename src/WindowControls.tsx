import { useEffect, useState } from "react";
import { Copy, Minus, Square, X } from "lucide-react";
import { isTauri } from "@tauri-apps/api/core";
import { operateWindow, showAfterPaint, watchWindow, type WindowAction } from "./ipc/window";

export function WindowControls() {
  const [maximized, setMaximized] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  useEffect(() => showAfterPaint(setMessage), []);
  useEffect(() => watchWindow(setMaximized, setMessage), []);

  async function run(action: WindowAction) {
    if (busy) return;
    setBusy(true);
    setMessage("");
    try {
      await operateWindow(action);
    } catch {
      setMessage("Não foi possível controlar a janela. Tente novamente.");
    } finally {
      setBusy(false);
    }
  }

  const actions = [
    ["minimize", "Minimizar", Minus],
    ["toggleMaximize", maximized ? "Restaurar" : "Maximizar", maximized ? Copy : Square],
    ["close", "Fechar", X],
  ] as const;
  return <div className="window-controls" aria-busy={busy}>
    {message && <span role="alert">{message}</span>}
    {actions.map(([action, label, Icon]) =>
      <button key={action} aria-label={label} title={label} disabled={busy || typeof window === "undefined" || !isTauri()}
        onClick={() => void run(action)}>
        <Icon size={action === "toggleMaximize" ? 13 : 17} strokeWidth={1.5} aria-hidden />
      </button>)}
  </div>;
}
