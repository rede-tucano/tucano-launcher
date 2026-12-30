import { isTauri } from "@tauri-apps/api/core";
import { useEffect, useState, useSyncExternalStore } from "react";
import { publicErrorSchema } from "./ipc/contracts";
import { clearAppearance } from "./appearance";
import { deleteAllLocalData, readMemory, readServer, savePreference, type Change, type Memory, type Server } from "./ipc/qol";

export function isForeground() {
  return document.visibilityState === "visible" && document.hasFocus();
}

export function observeForeground(update: () => void) {
  document.addEventListener("visibilitychange", update);
  window.addEventListener("focus", update);
  window.addEventListener("blur", update);
  return () => {
    document.removeEventListener("visibilitychange", update);
    window.removeEventListener("focus", update);
    window.removeEventListener("blur", update);
  };
}

export type Status = Server | { kind: "loading" | "preview" };

export function pollServer(publish: (status: Server) => void) {
  let active = true;
  let timer: ReturnType<typeof setTimeout>;
  async function refresh() {
    const status = await readServer();
    if (!active) return;
    publish(status);
    // Rust enforces the cooldown across focus changes and backs off on failure.
    if (status.kind !== "unconfigured") timer = setTimeout(refresh, 30_000);
  }
  timer = setTimeout(refresh, 0);
  return () => { active = false; clearTimeout(timer); };
}

export function useServer() {
  const foreground = useSyncExternalStore(observeForeground, isForeground, () => false);
  const [status, setStatus] = useState<Status>({ kind: typeof window !== "undefined" && isTauri() ? "loading" : "preview" });
  useEffect(() => {
    if (foreground && isTauri()) return pollServer(setStatus);
  }, [foreground]);
  return { status, foreground };
}

type PreferenceState = {
  memory: Memory | null;
  busy: boolean;
  message: string;
  draft?: number | null;
};

export type Preferences = PreferenceState & {
  update: (change?: Change) => void;
  erase?: () => Promise<void>;
};

const initial: PreferenceState = { memory: null, busy: false, message: "" };

export function preferenceQueue(render: (state: PreferenceState) => void, reset: () => void) {
  let state = initial;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let tail = Promise.resolve();
  let pending = 0;
  let deleting = false;
  let edit = 0;

  function patch(next: Partial<PreferenceState>) {
    state = { ...state, ...next };
    render(state);
  }

  function enqueue(change?: Change, version?: number) {
    pending++;
    patch({ busy: true });
    tail = tail.then(async () => {
      if (deleting || (version !== undefined && version !== edit)) return;
      try {
        const current = state.memory ?? await readMemory();
        const memory = change ? await savePreference(current.revision, change)
          : state.memory ? await readMemory() : current;
        const saved = version !== undefined && version === edit;
        patch({ memory, ...(saved ? { draft: null } : {}),
          message: saved || state.draft == null ? "" : state.message });
      } catch (error) {
        const code = publicErrorSchema.safeParse(error).data?.code;
        const message = code === "revisionConflict" ? "Preferências alteradas em outra janela. Confira os novos valores." :
          code === "cacheUnavailable" ? "Avatares desativados. A limpeza ficou incompleta. Tente novamente em Limpar cache." :
          code === "invalidMemory" ? "O limite de RAM mudou. Confira a memória disponível." :
            "Não foi possível acessar as preferências. Tente novamente.";
        const memory = change ? await readMemory().catch(() => state.memory) : state.memory;
        patch({ memory, message });
      }
    }).finally(() => patch({ busy: --pending > 0 }));
  }

  function update(change?: Change) {
    if (deleting) return;
    if (change && "ramGiB" in change) {
      clearTimeout(timer);
      const version = ++edit;
      patch({ draft: change.ramGiB, message: "" });
      timer = setTimeout(() => enqueue(change, version), 250);
    } else enqueue(change);
  }

  async function erase() {
    if (deleting) return;
    deleting = true;
    clearTimeout(timer);
    await tail;
    try {
      await deleteAllLocalData();
      clearAppearance();
      reset();
    } catch (error) {
      deleting = false;
      patch({ draft: null, memory: await readMemory().catch(() => null) });
      throw error;
    }
  }
  return { update, erase, dispose: () => clearTimeout(timer) };
}

export function usePreferences(reset: () => void): Preferences {
  const [state, render] = useState(initial);
  const [queue] = useState(() => preferenceQueue(render, reset));
  useEffect(() => {
    if (isTauri()) queue.update();
    return queue.dispose;
  }, [queue]);
  return { ...state, update: queue.update, erase: queue.erase };
}
