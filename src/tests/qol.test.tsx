import { encodeRequest } from "../ipc/request";
import { invoke } from "@tauri-apps/api/core";
import { renderToStaticMarkup as render } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import { clearCache, memorySchema, readHead, readServer, savePreference, serverSchema } from "../ipc/qol";
import { AvatarPreference, MemoryControl, Roster, statusLabel } from "../Qol";
import { preferenceQueue, isForeground, observeForeground, pollServer } from "../useQol";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const ipc = vi.mocked(invoke);
const uuid = "abcdecfa-beef-4456-a687-abc123abcdef";
const memory = {
  totalGiB: 16, availableGiB: 9, minGiB: 4, maxGiB: 8, ramGiB: 4, revision: 3, headsEnabled: false,
};
const preferences = { memory, message: "", busy: false, update: vi.fn() };
const online = {
  kind: "online", online: 50, max: 80, pingMs: null, sample: "partial",
  players: [{ name: "Tuca", uuid }],
} as const;

afterEach(() => {
  vi.useRealTimers();
  ipc.mockReset();
});

it("envia só a alteração e a revisão do perfil a cada gravação", async () => {
  ipc.mockResolvedValueOnce({ ...memory, ramGiB: 5, revision: 4 });
  const next = await savePreference(3, { ramGiB: 5 });
  expect(ipc).toHaveBeenCalledWith("set_memory", encodeRequest({ revision: 3, ramGiB: 5 }));
  ipc.mockResolvedValueOnce({ ...next, headsEnabled: true, revision: 5 });
  await savePreference(next.revision, { headsEnabled: true });
  expect(ipc).toHaveBeenCalledWith("set_heads_enabled", encodeRequest({ revision: 4, headsEnabled: true }));
  expect(render(<AvatarPreference preferences={preferences} />)).not.toContain("checked");
});

it("recusa limites adulterados e desabilita os dois botões com RAM insuficiente", () => {
  expect(memorySchema.safeParse({ ...memory, maxGiB: 17 }).success).toBe(false);
  expect(memorySchema.safeParse({ ...memory, totalGiB: 8 }).success).toBe(false);
  const low = { ...memory, availableGiB: 1, maxGiB: 0 };
  const html = render(<MemoryControl preferences={{ ...preferences, memory: low }} detailed />);
  expect(html).toContain("RAM insuficiente");
  expect(html.match(/<button disabled/g)).toHaveLength(2);
  expect(html).toContain("Medir novamente");
});

it("consulta sem destino da UI e distingue falta de configuração de timeout", async () => {
  ipc.mockResolvedValueOnce({ kind: "unconfigured" });
  const status = await readServer();
  expect(ipc).toHaveBeenCalledWith("server_status");
  expect(render(<Roster status={status} showHeads />)).toContain("Aguardando endereço oficial");
  expect(statusLabel({ kind: "unavailable", reason: "timeout" })).toBe("Sem resposta");
});

it("limita a amostra, respeita lista oculta e mantém a silhueta sem consentimento", () => {
  const sample = serverSchema.parse(online);
  const html = render(<Roster status={sample} showHeads={false} />);
  expect(html).toContain("Lista parcial");
  expect(html).toContain("Tuca");
  expect(html).not.toContain("<canvas");
  const hidden = serverSchema.parse({ ...online, sample: "hidden" });
  expect(render(<Roster status={hidden} showHeads />)).not.toContain("Tuca");
  expect(serverSchema.safeParse({ ...online, players: Array(51).fill(online.players[0]) }).success).toBe(false);
});

it("usa fallback local para UUID ausente ou inválido, falha, 429 e pixels inválidos", async () => {
  expect(await readHead(null)).toBeNull();
  expect(await readHead(uuid.replace("-4456", "-5456"))).toBeNull();
  expect(ipc).not.toHaveBeenCalled();
  ipc.mockResolvedValueOnce(null).mockRejectedValueOnce({ status: 429 }).mockResolvedValueOnce([1]);
  for (let i = 0; i < 3; i++) expect(await readHead(uuid)).toBeNull();
  ipc.mockResolvedValueOnce(Array(4096).fill(255));
  expect(await readHead(uuid)).toHaveLength(4096);
  expect(ipc).toHaveBeenLastCalledWith("player_head", encodeRequest({ uuid }));
});

it("só considera a janela em primeiro plano quando visível e com foco", () => {
  let focused = true;
  const page = Object.assign(new EventTarget(), { visibilityState: "visible", hasFocus: () => focused });
  const view = new EventTarget();
  vi.stubGlobal("document", page);
  vi.stubGlobal("window", view);
  try {
    const states: boolean[] = [];
    const unsubscribe = observeForeground(() => states.push(isForeground()));
    focused = false;
    view.dispatchEvent(new Event("blur"));
    page.visibilityState = "hidden";
    page.dispatchEvent(new Event("visibilitychange"));
    focused = true;
    view.dispatchEvent(new Event("focus"));
    page.visibilityState = "visible";
    page.dispatchEvent(new Event("visibilitychange"));
    unsubscribe();
    view.dispatchEvent(new Event("blur"));
    expect(states).toEqual([false, false, false, true]);
  } finally {
    vi.unstubAllGlobals();
  }
});

it("espera 30 s após resposta e interrompe as consultas ao sair do primeiro plano", async () => {
  vi.useFakeTimers();
  ipc.mockResolvedValue(online);
  const publish = vi.fn();
  const stop = pollServer(publish);
  await vi.advanceTimersByTimeAsync(29_999);
  expect(publish).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(1);
  expect(publish).toHaveBeenCalledTimes(2);
  stop();
  await vi.advanceTimersByTimeAsync(60_000);
  expect(ipc).toHaveBeenCalledTimes(2);
});

it("separa a RAM instalada, utilizável, livre e salva sem reduzir o teto", () => {
  const measured = memorySchema.parse({ ...memory, usableMiB: 16282, availableMiB: 1536, availableGiB: 1 });
  const html = render(<MemoryControl detailed preferences={{ ...preferences, memory: measured, draft: 7 }} />);
  for (const label of ["16 GB", "15,9 GB", "1,5 GB", "Preferência salva", "Máximo alocável",
    "Acima da RAM livre", 'step="1"', 'aria-valuemin="4"', 'aria-valuemax="8"', 'aria-valuenow="7"']) {
    expect(html).toContain(label);
  }
  const fixed = render(<MemoryControl detailed preferences={{ ...preferences, memory: { ...memory, maxGiB: 4 } }} />);
  expect(fixed).toContain("Medir novamente");
  expect(fixed).not.toContain(">6 GB</button>");
});

it("agrupa cliques e aguarda a revisão da gravação anterior", async () => {
  vi.useFakeTimers();
  const renderState = vi.fn();
  const queue = preferenceQueue(renderState, vi.fn());
  let finish!: (value: typeof memory) => void;
  ipc.mockResolvedValueOnce(memory).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }))
    .mockResolvedValueOnce({ ...memory, ramGiB: 8, revision: 5 });
  queue.update();
  await vi.advanceTimersByTimeAsync(0);
  queue.update({ ramGiB: 5 });
  queue.update({ ramGiB: 6 });
  await vi.advanceTimersByTimeAsync(249);
  expect(ipc).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(1);
  queue.update({ ramGiB: 8 });
  await vi.advanceTimersByTimeAsync(250);
  expect(ipc).toHaveBeenCalledTimes(2);
  expect(renderState).toHaveBeenLastCalledWith(expect.objectContaining({ draft: 8 }));
  finish({ ...memory, revision: 4, ramGiB: 6 });
  await vi.advanceTimersByTimeAsync(0);
  expect(ipc).toHaveBeenLastCalledWith("set_memory", encodeRequest({ revision: 4, ramGiB: 8 }));
  expect(renderState).toHaveBeenLastCalledWith(expect.objectContaining({ draft: null, busy: false }));
});

it("informa a limpeza incompleta após revogação persistida", async () => {
  vi.useFakeTimers();
  const renderState = vi.fn();
  const queue = preferenceQueue(renderState, vi.fn());
  ipc.mockResolvedValueOnce({ ...memory, headsEnabled: true })
    .mockRejectedValueOnce({ code: "cacheUnavailable", message: "Falha", retryable: true })
    .mockResolvedValueOnce({ ...memory, headsEnabled: false, revision: 4 });
  queue.update({ headsEnabled: false });
  await vi.advanceTimersByTimeAsync(0);
  expect(renderState).toHaveBeenLastCalledWith(expect.objectContaining({
    memory: expect.objectContaining({ headsEnabled: false }),
    message: expect.stringContaining("Limpar cache"),
  }));
});

it("preserva o rascunho ao falhar e usa a revisão recarregada", async () => {
  vi.useFakeTimers();
  const renderState = vi.fn();
  const queue = preferenceQueue(renderState, vi.fn());
  ipc.mockResolvedValueOnce(memory).mockRejectedValueOnce(new Error())
    .mockResolvedValueOnce({ ...memory, revision: 9 }).mockResolvedValueOnce({ ...memory, revision: 10, ramGiB: 6 });
  queue.update({ ramGiB: 6 });
  await vi.advanceTimersByTimeAsync(250);
  expect(renderState).toHaveBeenLastCalledWith(expect.objectContaining({ draft: 6, message: expect.stringContaining("Tente novamente") }));
  queue.update({ ramGiB: 6 });
  await vi.advanceTimersByTimeAsync(250);
  expect(ipc).toHaveBeenLastCalledWith("set_memory", encodeRequest({ revision: 9, ramGiB: 6 }));
});

it("explica o serviço de avatares, limpa cache e cancela gravação ao apagar os dados", async () => {
  const html = render(<AvatarPreference preferences={preferences} />);
  for (const label of ["UUID", "outros jogadores", "endereço IP", "mc-heads.net", "24 horas", "apaga"]) {
    expect(html).toContain(label);
  }
  vi.useFakeTimers();
  const reset = vi.fn();
  const removeItem = vi.fn();
  vi.stubGlobal("window", { localStorage: { removeItem } });
  try {
    ipc.mockResolvedValue(null);
    await clearCache();
    expect(ipc).toHaveBeenCalledWith("clear_cache", {});
    const queue = preferenceQueue(vi.fn(), reset);
    queue.update({ ramGiB: 5 });
    await queue.erase();
    await vi.advanceTimersByTimeAsync(300);
    expect(ipc).toHaveBeenCalledTimes(2);
    expect(ipc).toHaveBeenLastCalledWith("delete_all_local_data", encodeRequest({ confirmed: true }));
    expect(removeItem).toHaveBeenCalledWith("tucano.appearance.v1");
    expect(reset).toHaveBeenCalledOnce();
  } finally {
    vi.unstubAllGlobals();
  }
});

it("hachura apenas a parcela da seleção acima da RAM disponível em MiB", () => {
  const measured = { ...memory, usableMiB: 15360, availableMiB: 3072 };
  const dock = render(<MemoryControl preferences={{ ...preferences, memory: measured }} />);
  expect(dock).toContain("Instalada 16 GB · Utilizável 15 GB · Livre agora 3 GB · Selecionada 4 GB");
  expect(dock).toContain('class="ram-excess" style="left:75%"');
  expect(dock).toContain("Acima da RAM livre agora.");
  expect(render(<MemoryControl preferences={preferences} />)).not.toContain("ram-excess");
});

it("encaminha a identidade local v3 apenas ao comando de avatar", async () => {
  const local = uuid.replace("-4456", "-3456");
  ipc.mockResolvedValueOnce(Array(4096).fill(255));
  expect(await readHead(local)).toHaveLength(4096);
  expect(ipc).toHaveBeenCalledWith("player_head", encodeRequest({ uuid: local }));
});

it("permite 16 GB instalados com 15,94 GB utilizáveis e alerta sobre o risco", () => {
  const high = { ...preferences, memory: memorySchema.parse({ ...memory, usableMiB: 16320, minGiB: 2, maxGiB: 16, ramGiB: 16 }) };
  expect(memorySchema.safeParse({ ...high.memory, maxGiB: 17 }).success).toBe(false);
  expect(memorySchema.safeParse({ ...high.memory, usableMiB: 14500 }).success).toBe(false);
  const html = render(<MemoryControl preferences={high} detailed />);
  for (const text of ['max="16"', '16 GB instalados', 'Recomendado para o modpack <b>4–6 GB', 'Recomendado para o seu PC <b>6 GB', 'lentidão e travamentos']) expect(html).toContain(text);
  expect(html).not.toContain("Acima da RAM livre");
  expect(render(<MemoryControl preferences={high} />)).toContain("Risco de travamentos");
});
