import { invoke } from "@tauri-apps/api/core";
import { renderToStaticMarkup as render } from "react-dom/server";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { gameStatus } from "../ipc/launch";
import { LaunchBar, launchState } from "../Home";
import { Settings } from "../Settings";
import { encodeRequest } from "../ipc/request";
import { openGitbook, listInstalledMods, runtimeStatus, type RuntimeJob } from "../ipc/runtime";
import { RuntimeStore, type Runtime } from "../useRuntime";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), isTauri: () => true }));
vi.mock("../ipc/launch", async importOriginal => ({ ...await importOriginal<typeof import("../ipc/launch")>(), gameStatus: vi.fn() }));
const listen = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/event", () => ({ listen }));

const ipc = vi.mocked(invoke);
const profile = { profileId: "tucano-cobblemon" };
const status = {
  systemVersion: "21.0.9", managedVersion: null, supported: true,
  managedPresent: false, manifestKeyConfigured: false,
};
const ready = { ...status, managedPresent: true, managedVersion: "21.0.9" };
const pack = { cdnBaseUrl: "https://example.org", manifestUrl: "https://example.org/manifest.json",
  manifestKeyConfigured: false, inventory: null };
const check = { state: "manifestKeyUnconfigured", fileCount: 0, totalBytes: 0 };
const job: RuntimeJob = {
  jobId: "1c93e589-ed36-4df7-955a-21d184443f10", seq: 0, phase: "verifying", bytesDone: 0, filesDone: 0,
};
let store: RuntimeStore;
let emit: (payload: unknown) => void;
const stop = vi.fn();

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(gameStatus).mockResolvedValue({ state: "idle", pid: null, crash: null });
  store = new RuntimeStore();
  listen.mockImplementation(async (name, cb) => {
    expect(name).toBe("job-progress");
    emit = payload => cb({ payload });
    return stop;
  });
});
afterEach(() => store.dispose());

const model = (): Runtime => ({ ...store.snapshot(), cancel: store.cancel, install: store.install, launch: store.launch, stopGame: store.stopGame, revalidate: store.revalidate, sync: store.sync, checkPack: store.checkPack });
const dock = () => render(<LaunchBar foreground runtime={model()} />);
const settings = (section: "Sobre" | "Java" | "Armazenamento" | "Geral") => render(<Settings runtime={model()} initialSection={section}
  appearance={{ theme: "dark", performance: false, glow: true }} onAppearance={vi.fn()} onClose={vi.fn()}
  preferences={{ busy: false, memory: null, message: "", update: vi.fn() }} />);

it("valida o estado, distingue sistema de gerenciado e não requer conta", async () => {
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce(status).mockResolvedValueOnce(pack).mockResolvedValueOnce(check);
  await store.connect();
  expect(listen).toHaveBeenCalledBefore(ipc);
  expect(ipc).toHaveBeenCalledWith("runtime_status", encodeRequest(profile));
  expect(launchState(model()).kind).toBe("installJava");
  expect(dock()).toContain("Java 21 ausente");
  expect(dock()).toContain("Instalar Java 21");
  expect(dock()).not.toContain("JOGAR");
  expect(settings("Sobre")).toContain("Chave pública pendente");
  expect(settings("Java")).toContain("Sistema · 21.0.9");
  ipc.mockResolvedValueOnce({ ...status, managedVersion: "17" });
  await expect(runtimeStatus()).rejects.toThrow();
});

it("instala uma vez, filtra eventos e confirma cancelamento pelo backend", async () => {
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce(status).mockResolvedValueOnce(pack).mockResolvedValueOnce(check).mockResolvedValueOnce(job).mockResolvedValueOnce(job);
  await store.connect();
  await Promise.all([store.install(), store.install()]);
  expect(ipc.mock.calls.map(([name]) => name)).toEqual(["active_job", "runtime_status", "sync_status", "check_modpack", "install_java21", "active_job"]);
  emit({ ...job, seq: 2, phase: "downloading", bytesDone: 23, bytesTotal: 50 });
  emit({ ...job, seq: 1 });
  emit({ ...job, seq: 3, jobId: "4c93e589-ed36-4df7-955a-21d184443f10" });
  emit({ ...job, seq: 4, bytesDone: -1 });
  expect(launchState(model()).kind).toBe("working");
  expect(dock()).toContain('aria-valuenow="46"');
  expect(dock()).toContain("23 B / 50 B");
  expect(dock().match(/role="progressbar"/g)).toHaveLength(1);
  expect(dock()).toContain('class="job-text job-text-filled" aria-hidden="true"');
  expect(dock().match(/<span>23 B \/ 50 B/g)).toHaveLength(2);
  expect(dock()).toContain("Cancelar");
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce({ ...job, seq: 3, phase: "cancelling" });
  await store.cancel();
  expect(ipc).toHaveBeenCalledWith("cancel_job", encodeRequest({ ...profile, jobId: job.jobId }));
  expect(dock()).toMatch(/class="cancel-job" disabled/);
  ipc.mockResolvedValueOnce(status).mockResolvedValueOnce(pack).mockResolvedValueOnce(check);
  emit({ ...job, seq: 4, phase: "cancelled" });
  await vi.waitFor(() => expect(dock()).toContain("Instalação cancelada"));
  store.dispose();
  expect(stop).toHaveBeenCalledOnce();
});

it("retoma job, bloqueia cancelamento no commit, permite repetir falha e revalida", async () => {
  ipc.mockResolvedValueOnce({ ...job, phase: "committing" });
  await store.connect();
  expect(dock()).toMatch(/class="cancel-job" disabled/);
  await store.cancel();
  expect(ipc).toHaveBeenCalledOnce();
  ipc.mockResolvedValueOnce(status).mockResolvedValueOnce(pack).mockResolvedValueOnce(check);
  emit({ ...job, seq: 1, phase: "failed" });
  await vi.waitFor(() => { expect(dock()).toContain("Tentar novamente"); expect(store.snapshot().busy).toBe(false); });
  const done = { ...job, seq: 2, phase: "completed" };

  ipc.mockResolvedValueOnce(job).mockResolvedValueOnce(done).mockResolvedValueOnce(ready).mockResolvedValueOnce(pack).mockResolvedValueOnce(check);
  await store.install();
  expect(dock()).toContain("Chave do pack pendente");
  expect(settings("Java")).toContain("Reparar");
  ipc.mockResolvedValueOnce(done).mockResolvedValueOnce(status).mockResolvedValueOnce(pack).mockResolvedValueOnce(check);
  await store.revalidate();
  expect(dock()).toContain("Java 21 ausente");
});

it("remove inscrição assíncrona mesmo se desmontado antes da resposta", async () => {
  const pending = store.connect();
  store.dispose();
  await pending;
  expect(stop).toHaveBeenCalledOnce();
  expect(ipc).not.toHaveBeenCalled();
});

it.each([
  ["manifestKeyUnconfigured", "Chave do pack pendente", "Verificar pack", "keyPending"],
  ["manifestUnavailable", "Pack ainda não publicado", "Verificar pack", "packUnavailable"],
  ["manifestSignatureInvalid", "Assinatura do pack inválida", "Tentar novamente", "error"],
  ["updateAvailable", "Atualização disponível", "Atualizar", "updateAvailable"],
  ["upToDate", "Pronto", "Jogar", "ready"],
])("apresenta %s na barra e em configurações", async (state, label, action, kind) => {
  const inventory = { version: "2026.1", fileCount: 5, totalBytes: 1234 };
  const configured = state !== "manifestKeyUnconfigured";
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce(ready)
    .mockResolvedValueOnce({ ...pack, inventory, manifestKeyConfigured: configured })
    .mockResolvedValueOnce({ ...check, state });
  await store.connect();
  expect(launchState(model()).kind).toBe(kind);
  expect(dock()).toContain(label);
  expect(dock()).toContain(action);
  expect(dock()).not.toContain("JOGAR");
  expect(settings("Geral")).not.toContain("Versão 2026.1");
  const html = settings("Armazenamento");
  expect(html).toContain("Versão 2026.1 · 5 arquivos · 1 KB");
  expect(html).toContain(configured ? "Chave Ed25519 configurada" : "Chave Ed25519 pendente");
  expect(html).toContain(state === "upToDate" ? "Pack atualizado" : label);
  expect(html).toContain(state === "manifestSignatureInvalid" ? "Tentar novamente" : "Verificar pack");
});

it("mede a taxa por job e suaviza sem inventar percentual ou velocidade", async () => {
  expect(launchState(model()).kind).toBe("checking");
  ipc.mockResolvedValueOnce(job);
  await store.connect();
  const clock = vi.spyOn(performance, "now");
  try {
    clock.mockReturnValue(0);
    emit({ ...job, seq: 1, phase: "downloading" });
    expect(dock()).not.toContain("aria-valuenow");
    expect(model().bytesPerSecond).toBeNull();
    clock.mockReturnValue(1000);
    emit({ ...job, seq: 2, phase: "downloading", bytesDone: 1000 });
    expect(model().bytesPerSecond).toBe(1000);
    expect(dock()).toContain("1.000 B/s");
    clock.mockReturnValue(2000);
    emit({ ...job, seq: 3, phase: "downloading", bytesDone: 3000, bytesTotal: 3000 });
    expect(model().bytesPerSecond).toBeGreaterThan(1000);
    expect(model().bytesPerSecond).toBeLessThan(2000);
    expect(dock()).toContain('data-complete="true"');
    emit({ ...job, seq: 4, phase: "committing" });
    expect(model().bytesPerSecond).toBeNull();
  } finally {
    clock.mockRestore();
  }
});

it("verifica sem Java, trata falhas e rejeita contratos inválidos", async () => {
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce(status).mockResolvedValueOnce(pack).mockRejectedValueOnce("segredo");
  await store.connect();
  expect(settings("Armazenamento")).toContain("Sem inventário local");
  expect(settings("Geral")).not.toContain("segredo");
  expect(dock()).toContain("Instalar Java 21");
  ipc.mockResolvedValueOnce(ready).mockResolvedValueOnce(pack).mockResolvedValueOnce({ ...check, state: "invalid" });
  await store.checkPack();
  expect(dock()).toContain("Não foi possível verificar o pack");
  expect(dock()).toContain("Tentar novamente");
  ipc.mockResolvedValueOnce(ready).mockResolvedValueOnce({ ...pack, cdnBaseUrl: "http://example.org" });
  await store.checkPack();
  expect(store.snapshot().pack).toBeNull();
});

it("sincroniza uma vez, bloqueia Java, exibe progresso e revalida ao concluir", async () => {
  const configured = { ...pack, manifestKeyConfigured: true };
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce(ready).mockResolvedValueOnce(configured)
    .mockResolvedValueOnce({ state: "updateAvailable", fileCount: 2, totalBytes: 3000 })
    .mockResolvedValueOnce(job).mockResolvedValueOnce(job);
  await store.connect();
  expect(dock()).toContain(">Atualizar<");
  await store.launch();
  expect(dock()).toContain("2 arquivos · 3 KB");
  await Promise.all([store.sync(), store.sync(), store.install(), store.checkPack()]);
  expect(ipc).toHaveBeenCalledWith("sync_modpack", encodeRequest(profile));
  expect(ipc).toHaveBeenCalledTimes(6);
  expect(dock()).toContain("Verificando pack");
  emit({ ...job, seq: 1, phase: "downloading", bytesTotal: 3000, bytesDone: 1000, filesDone: 1 });
  expect(dock()).toContain("Baixando pack");
  expect(dock()).toContain("1.000 B / 3 KB");
  expect(dock()).toContain("Cancelar");
  emit({ ...job, seq: 2, phase: "committing" });
  expect(dock()).toMatch(/class="cancel-job" disabled/);
  ipc.mockResolvedValueOnce(ready).mockResolvedValueOnce({ ...configured, inventory: {
    version: "1", fileCount: 2, totalBytes: 3000,
  } }).mockResolvedValueOnce({ ...check, state: "upToDate" });
  emit({ ...job, seq: 3, phase: "completed" });
  await vi.waitFor(() => expect(dock()).toContain("Pronto"));
  expect(dock()).toContain(">Jogar<");
  expect(settings("Armazenamento")).toContain("Versão 1");
});

it("retoma sem presumir o tipo, informa falha e permite nova verificação", async () => {
  ipc.mockResolvedValueOnce(job);
  await store.connect();
  expect(dock()).toContain("Verificando arquivos");
  expect(dock()).not.toContain("Verificando Java");
  ipc.mockResolvedValueOnce(ready).mockResolvedValueOnce(pack).mockResolvedValueOnce(check);
  emit({ ...job, seq: 1, phase: "failed" });
  await vi.waitFor(() => expect(store.snapshot().busy).toBe(false));
  expect(dock()).toContain("A operação falhou.");
  expect(dock()).toContain("Tentar novamente");
  ipc.mockResolvedValueOnce(ready).mockResolvedValueOnce(pack).mockResolvedValueOnce(check);
  await store.checkPack();
  expect(dock()).toContain("Chave do pack pendente");
  expect(dock()).not.toContain("A operação falhou.");
});


it("aguarda o PID da sessão ao reabrir a interface antes de permitir Jogar", async () => {
  type Game = Awaited<ReturnType<typeof gameStatus>>;
  let finish!: (value: Game) => void;
  const pending = new Promise<Game>(resolve => { finish = resolve; });
  vi.mocked(gameStatus).mockReturnValueOnce(pending);
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce(ready).mockResolvedValueOnce(pack)
    .mockResolvedValueOnce({ ...check, state: "upToDate" });
  await store.connect();
  expect(launchState(model()).kind).toBe("checking");
  await store.launch();
  finish({ state: "running", pid: 42, crash: null });
  await pending;
  expect(launchState(model()).kind).toBe("running");
  expect(ipc.mock.calls.some(([name]) => name === "launch_game")).toBe(false);
});

it("inicia apenas um lançamento quando há cliques simultâneos", async () => {
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce(ready).mockResolvedValueOnce(pack)
    .mockResolvedValueOnce({ ...check, state: "upToDate" }).mockResolvedValueOnce(job).mockResolvedValueOnce(job);
  await store.connect();
  await Promise.all([store.launch(), store.launch()]);
  expect(ipc.mock.calls.filter(([name]) => name === "launch_game")).toHaveLength(1);
  expect(ipc).toHaveBeenCalledWith("launch_game", encodeRequest(profile));
});

it("acompanha o mesmo lançamento do Java ao processo sem exigir outro clique", async () => {
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce(ready).mockResolvedValueOnce(pack)
    .mockResolvedValueOnce({ ...check, state: "upToDate" }).mockResolvedValueOnce(job).mockResolvedValueOnce(job);
  await store.connect();
  await store.launch();
  let seq = 0;
  for (const [stage, label] of [["java", "Java 21"], ["pack", "pack"], ["minecraft", "Minecraft e Fabric"], ["launching", "Abrindo jogo..."]]) {
    emit({ ...job, stage, seq: ++seq });
    expect(dock()).toContain(label);
    expect(dock()).not.toContain(">Jogar<");
  }
  expect(launchState(model()).kind).toBe("launching");
  const playing = { ...model(), game: { state: "running" as const, pid: 42, crash: null } };
  expect(launchState(playing).kind).toBe("running");
  const html = render(<LaunchBar runtime={playing} />);
  expect(html).toMatch(/class="play" data-state="running" disabled[^>]*>Jogo aberto/);
  expect(html).toContain('class="runtime-status" data-state="running"');
  expect(html).not.toContain(">Jogar<");
  expect(ipc.mock.calls.filter(([name]) => name === "launch_game")).toHaveLength(1);
});

it("abre somente o guia fixo e limita a leitura dos mods ao perfil", async () => {
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce({ schemaVersion: 1, items: [] });
  await openGitbook();
  await listInstalledMods();
  expect(ipc.mock.calls).toEqual([["open_gitbook"], ["list_installed_mods", encodeRequest(profile)]]);
});

it("formata MB no inventário e GB na atualização", async () => {
  const inventory = { version: "1", fileCount: 4, totalBytes: 244198577 };
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce(ready)
    .mockResolvedValueOnce({ ...pack, inventory, manifestKeyConfigured: true })
    .mockResolvedValueOnce({ state: "updateAvailable", fileCount: 3, totalBytes: 2 ** 30 });
  await store.connect();
  const html = settings("Armazenamento");
  expect(html).toContain("232,9 MB");
  expect(html).toContain("1,00 GB");
  expect(html).not.toContain(" bytes");
});
