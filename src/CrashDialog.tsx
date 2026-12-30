import { useEffect, useRef, useState } from "react";
import type { Preferences } from "./useQol";
import type { Runtime } from "./useRuntime";
import { openInstanceFolder } from "./ipc/launch";

export function CrashDialog({ runtime, preferences }: { runtime: Runtime; preferences?: Preferences | undefined }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [dismissed, setDismissed] = useState(false);
  const [notice, setNotice] = useState("");
  const crash = runtime.game?.state === "crashed" ? runtime.game.crash : null;
  useEffect(() => {
    if (!crash) { setDismissed(false); setNotice(""); dialog.current?.close(); return; }
    if (!dismissed && dialog.current && !dialog.current.open) dialog.current.showModal();
  }, [crash, dismissed]);
  const memory = preferences?.memory;
  return <dialog ref={dialog} className="delete-dialog" aria-labelledby="crash-title" onClose={() => setDismissed(true)}>
    <h2 id="crash-title">O jogo foi encerrado</h2>
    <p>{crash?.message}</p>
    {notice && <p role="status">{notice}</p>}
    <div>
      {memory && memory.ramGiB < memory.maxGiB && <button onClick={() => preferences?.update({ ramGiB: Math.min(memory.maxGiB, memory.ramGiB + 1) })}>Aumentar RAM</button>}
      <button onClick={() => void openInstanceFolder("logs").catch(() => setNotice("Não foi possível abrir os logs."))}>Abrir logs</button>
      <button onClick={() => void navigator.clipboard.writeText(crash?.report ?? "").then(() => setNotice("Relatório copiado.")).catch(() => setNotice("Não foi possível copiar o relatório."))}>Copiar relatório</button>
      <button disabled={preferences?.busy || runtime.busy} onClick={() => { dialog.current?.close(); void runtime.launch(); }}>Tentar novamente</button>
      <button onClick={() => dialog.current?.close()}>Fechar</button>
    </div>
  </dialog>;
}
