import { encodeRequest } from "../ipc/request";
import { invoke } from "@tauri-apps/api/core";
import { renderToStaticMarkup as render } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import { AccountDialog, dialogKey } from "../AccountDialog";
import { AccountStore, activeAccount } from "../accounts";
import { LaunchBar } from "../Home";
import { accountsSchema, deviceLoginSchema, type Account } from "../ipc/contracts";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), isTauri: () => true }));
const ipc = vi.mocked(invoke);
const id = "abcdecfa-beef-3456-a687-abc123abcdef";
const uuid = "abcdecfa-beef-4456-a687-abc123abcdef";
const offline: Account = { id, uuid: id, kind: "offline", nick: "Tuca", ownsJava: null, status: "ready", createdAt: 1, updatedAt: 1 };
const microsoft: Account = { ...offline, id: uuid, uuid, kind: "microsoft", nick: "Player", ownsJava: true };
const data = { accounts: [offline, microsoft], activeAccountId: id, microsoftConfigured: true, settingsRevision: 8 };
const login = { flowId: uuid, userCode: "ABC-123", verificationUri: "https://microsoft.com/devicelogin", interval: 5, expiresIn: 60 };
const request = encodeRequest({ flowId: uuid });
afterEach(() => { vi.useRealTimers(); ipc.mockReset(); });

async function setup(configured = true) {
  const sync = vi.fn();
  const focus = vi.fn();
  const store = new AccountStore(sync);
  ipc.mockResolvedValue({ ...data, microsoftConfigured: configured });
  store.show({ focus });
  await store.load();
  ipc.mockClear();
  return { store, sync, focus, html: () => render(<AccountDialog store={store} state={store.snapshot()} />) };
}

it("seleciona uma vez mesmo com clique duplo, sincroniza e devolve foco", async () => {
  const { store, focus, sync } = await setup();
  ipc.mockResolvedValueOnce({ ...data, activeAccountId: uuid });
  await Promise.all([store.mutate("select", microsoft), store.mutate("select", microsoft)]);
  expect(ipc).toHaveBeenCalledExactlyOnceWith("select_account", encodeRequest({ revision: 8, id: uuid }));
  expect(activeAccount(store.snapshot().data)).toEqual(microsoft);
  expect(sync).toHaveBeenCalledOnce();
  expect(focus).not.toHaveBeenCalled();
  store.restoreFocus();
  store.restoreFocus();
  expect(focus).toHaveBeenCalledOnce();
});

it("valida nick imediatamente, preserva rascunho em conflito e usa a revisão nova", async () => {
  const { store, html } = await setup();
  store.edit();
  expect(html()).toContain("online-mode=false");
  store.type("a!");
  expect(html()).toContain('aria-invalid="true"');
  store.type("tUcA");
  expect(html()).toContain("já está em uso");
  await store.mutate("save");
  expect(ipc).not.toHaveBeenCalled();
  store.type("Tuca2");
  ipc.mockRejectedValueOnce({ code: "revisionConflict", message: "Conflito", retryable: true })
    .mockResolvedValueOnce({ ...data, settingsRevision: 10 });
  await store.mutate("save");
  expect(html()).toContain("Tuca2");
  expect(html()).toContain("Confira os dados");
  await store.mutate("save");
  expect(ipc).toHaveBeenLastCalledWith("save_offline_account", encodeRequest({ revision: 10, nick: "Tuca2" }));
});

it.each([false, true])("aceita o mesmo nick da Microsoft no offline (edição %s)", async editing => {
  const { store, html } = await setup();
  store.edit(editing ? offline : undefined);
  store.type(microsoft.nick);
  expect(html()).toContain("Nick disponível");
  await store.mutate("save");
  expect(ipc).toHaveBeenCalledExactlyOnceWith("save_offline_account", encodeRequest({ revision: 8, nick: microsoft.nick, ...(editing ? { id } : {}) }));
});

it("exige confirmação de remoção, mantém Tab nativo e intercepta Escape", async () => {
  const { store, focus, html } = await setup();
  store.confirmRemoval(microsoft);
  expect(html()).toMatch(/data-initial="true"[^>]*>Cancelar/);
  const event = { key: "Tab", preventDefault: vi.fn(), stopPropagation: vi.fn() };
  dialogKey(store, event);
  expect(event.preventDefault).not.toHaveBeenCalled();
  dialogKey(store, { ...event, key: "Escape" });
  expect(event.stopPropagation).toHaveBeenCalledOnce();
  expect(store.snapshot().screen?.kind).toBe("list");
  expect(ipc).not.toHaveBeenCalled();
  store.confirmRemoval(microsoft);
  await store.mutate("remove");
  expect(ipc).toHaveBeenCalledExactlyOnceWith("remove_account", encodeRequest({ revision: 8, id: uuid }));
  dialogKey(store, { ...event, key: "Escape" });
  store.restoreFocus();
  expect(focus).toHaveBeenCalledOnce();
});

it("não inicia Microsoft sem configuração", async () => {
  const { store, html } = await setup(false);
  expect(html()).toContain("Microsoft · Em breve");
  expect(html()).not.toContain("Entrar com Microsoft");
  await store.start();
  expect(ipc).not.toHaveBeenCalled();
});

it("device code abre apenas por flowId, aguarda Rust e recarrega contas", async () => {
  vi.useFakeTimers();
  const { store, html, sync } = await setup();
  ipc.mockResolvedValueOnce(login).mockResolvedValueOnce(null)
    .mockResolvedValueOnce({ status: "pending" }).mockResolvedValueOnce({ status: "completed" })
    .mockResolvedValueOnce({ ...data, activeAccountId: uuid });
  await store.start();
  expect(html()).toContain(login.userCode);
  expect(html()).toContain("Copiar");
  await store.open();
  expect(ipc).toHaveBeenLastCalledWith("open_microsoft_login", request);
  await vi.advanceTimersByTimeAsync(1000);
  expect(ipc).toHaveBeenLastCalledWith("microsoft_login_status", request);
  await vi.advanceTimersByTimeAsync(1000);
  expect(store.snapshot().screen).toBeNull();
  expect(activeAccount(store.snapshot().data)).toEqual(microsoft);
  expect(sync).toHaveBeenCalledOnce();
  expect(vi.getTimerCount()).toBe(0);
});

it("aguarda o resultado do Rust após zerar o timer sem cancelar ou acelerar a consulta", async () => {
  vi.useFakeTimers();
  const { store } = await setup();
  ipc.mockResolvedValueOnce({ ...login, expiresIn: 1 })
    .mockResolvedValueOnce({ status: "pending" })
    .mockResolvedValueOnce({ status: "completed" })
    .mockResolvedValueOnce({ ...data, activeAccountId: uuid });
  await store.start();
  await vi.advanceTimersByTimeAsync(1999);
  expect(store.snapshot().screen?.kind).toBe("device");
  expect(ipc).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(1);
  expect(activeAccount(store.snapshot().data)).toEqual(microsoft);
  expect(ipc).not.toHaveBeenCalledWith("cancel_microsoft_login", request);
  expect(vi.getTimerCount()).toBe(0);
});

it("cancela sem manter o código nem o timer", async () => {
  vi.useFakeTimers();
  const { store, html } = await setup();
  ipc.mockResolvedValueOnce(login).mockResolvedValueOnce(null);
  await store.start();
  await store.close();
  expect(ipc).toHaveBeenCalledWith("cancel_microsoft_login", request);
  expect(html()).not.toContain(login.userCode);
  expect(vi.getTimerCount()).toBe(0);
});

it("recusa campos secretos e domínio de verificação forjado", () => {
  expect(accountsSchema.safeParse({ ...data, accounts: [{ ...offline, accessToken: "privado" }] }).success).toBe(false);
  expect(deviceLoginSchema.safeParse({ ...login, deviceCode: "privado" }).success).toBe(false);
  expect(deviceLoginSchema.safeParse({ ...login, verificationUri: "https://microsoft.com.evil.test/" }).success).toBe(false);
});

it("mostra apenas o nick no Dock e monta avatares com consentimento", () => {
  const dock = (account: Account, headsEnabled: boolean) => render(<LaunchBar account={account} foreground
    preferences={{ busy: false, message: "", update: vi.fn(), memory: {
      totalGiB: 16, availableGiB: 9, minGiB: 4, maxGiB: 8, ramGiB: 4, revision: 3, headsEnabled,
    } }} />);
  expect(dock(offline, true)).toContain("<canvas");
  expect(dock(offline, false)).not.toContain("<canvas");
  expect(dock(offline, true)).not.toContain("Offline");
  expect(dock(microsoft, false)).not.toContain("<canvas");
  expect(dock({ ...microsoft, status: "needs_reauth" }, true)).not.toContain("<canvas");
  expect(dock(microsoft, true)).toContain("<canvas");
});
