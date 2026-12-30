import { changeAccount, listAccounts, loginAction, loginStatus, refreshAccount, saveOffline, startLogin } from "./ipc/accounts";
import { nicknameSchema, publicErrorSchema, type Account, type Accounts, type DeviceLogin } from "./ipc/contracts";

type Screen =
  | { kind: "list" }
  | { kind: "offline"; nick: string; id: string | undefined }
  | { kind: "remove"; account: Account }
  | { kind: "starting" }
  | { kind: "device"; login: DeviceLogin; deadline: number };

export type AccountState = {
  data: Accounts | null;
  screen: Screen | null;
  busy: boolean;
  error: string;
};

export function activeAccount(data: Accounts | null) {
  return data?.accounts.find(a => a.id === data.activeAccountId);
}

export function nickError(data: Accounts | null, nick: string, id?: string) {
  if (!nicknameSchema.safeParse(nick.trim()).success) return "Use 3–16 letras sem acento, números ou _.";
  return data?.accounts.some(a => a.kind === "offline" && a.id !== id && a.nick.toLowerCase() === nick.trim().toLowerCase())
    ? "Este nick já está em uso." : "";
}

function message(error: unknown) {
  const failure = publicErrorSchema.safeParse(error).data;
  if (failure?.code === "revisionConflict") return "As contas ou preferências mudaram. Confira os dados e tente novamente.";
  return failure?.message ?? "Não foi possível acessar as contas. Tente novamente.";
}

// One store per app window. A native dialog in App serves both Home and Settings.
export class AccountStore {
  private state: AccountState = { data: null, screen: null, busy: false, error: "" };
  private listeners = new Set<() => void>();
  private timer?: ReturnType<typeof setTimeout>;
  private trigger: Pick<HTMLButtonElement, "focus"> | undefined;
  private readGeneration = 0;

  constructor(private syncPreferences: () => void) {}
  snapshot = () => this.state;
  subscribe = (notify: () => void) => {
    this.listeners.add(notify);
    return () => { this.listeners.delete(notify); };
  };

  private set(patch: Partial<AccountState>) {
    this.state = { ...this.state, ...patch };
    this.listeners.forEach(notify => notify());
  }

  async load(revision?: number) {
    if (revision !== undefined && this.state.data?.settingsRevision === revision) return;
    const generation = ++this.readGeneration;
    try {
      const data = await listAccounts();
      if (generation === this.readGeneration) this.set({ data, ...(!this.state.data ? { error: "" } : {}) });
    } catch (error) {
      if (generation === this.readGeneration) this.set({ data: null, error: message(error) });
    }
  }

  show(trigger: Pick<HTMLButtonElement, "focus">) {
    this.trigger = trigger;
    this.set({ screen: { kind: "list" }, error: "" });
    void this.load();
  }

  edit(account?: Account) {
    this.set({ screen: { kind: "offline", nick: account?.nick ?? "", id: account?.id }, error: "" });
  }

  type(nick: string) {
    const { screen } = this.state;
    if (screen?.kind === "offline") this.set({ screen: { ...screen, nick }, error: "" });
  }

  confirmRemoval(account: Account) {
    this.set({ screen: { kind: "remove", account }, error: "" });
  }

  async close(all = false) {
    const { screen, busy } = this.state;
    if (!screen || busy) return;
    if (screen.kind === "device") {
      clearTimeout(this.timer);
      this.set({ busy: true });
      try {
        await loginAction("cancel", screen.login.flowId);
      } catch (error) {
        this.set({ busy: false, screen: { kind: "list" }, error: message(error) });
        await this.load();
        this.syncPreferences();
        return;
      }
      // Completion may have won the race with cancellation.
      await this.load();
      this.syncPreferences();
    }
    if (all || screen.kind === "list") {
      this.set({ screen: null, busy: false, error: "" });
    } else {
      this.set({ screen: { kind: "list" }, busy: false, error: "" });
    }
  }

  restoreFocus() {
    if (this.state.screen) return;
    this.trigger?.focus();
    this.trigger = undefined;
  }

  dispose() {
    clearTimeout(this.timer);
    const { screen } = this.state;
    this.set({ screen: null });
    if (screen?.kind === "device") void loginAction("cancel", screen.login.flowId).catch(() => {});
  }

  async mutate(action: "save" | "remove" | "select" | "refresh", account?: Account) {
    const { screen, busy, data } = this.state;
    if (!data || busy || !screen) return;
    const revision = data.settingsRevision;
    this.set({ busy: true, error: "" });
    try {
      let next: Accounts;
      if (action === "save" && screen.kind === "offline" && !nickError(data, screen.nick, screen.id)) {
        next = await saveOffline(revision, screen.nick.trim(), screen.id);
      } else if (action === "remove" && screen.kind === "remove") {
        next = await changeAccount(action, revision, screen.account.id);
      } else if (action === "select" && account) {
        next = await changeAccount(action, revision, account.id);
      } else if (action === "refresh" && account) {
        await refreshAccount(account.id);
        next = await listAccounts();
      } else return;
      ++this.readGeneration;
      this.set({ data: next, screen: { kind: "list" } });
      if (action === "select" || action === "save") {
        this.set({ busy: false });
        await this.close();
      }
    } catch (error) {
      this.set({ error: message(error) });
      await this.load();
    } finally {
      this.set({ busy: false });
      this.syncPreferences();
    }
  }

  async start() {
    if (this.state.screen?.kind !== "list" || !this.state.data?.microsoftConfigured || this.state.busy) return;
    const starting = { kind: "starting" } as const;
    this.set({ screen: starting, error: "" });
    try {
      const login = await startLogin();
      if (this.snapshot().screen !== starting) {
        await loginAction("cancel", login.flowId);
        return;
      }
      const screen = { kind: "device", login, deadline: Date.now() + login.expiresIn * 1000 } as const;
      this.set({ screen });
      this.schedule(screen);
    } catch (error) {
      if (this.snapshot().screen === starting) this.set({ screen: { kind: "list" }, error: message(error) });
    }
  }

  async open() {
    const { screen } = this.state;
    if (screen?.kind !== "device") return;
    try {
      await loginAction("open", screen.login.flowId);
    } catch (error) {
      if (this.state.screen === screen) this.set({ error: message(error) });
    }
  }

  private schedule(screen: Extract<Screen, { kind: "device" }>) {
    // Rust owns OAuth polling and rate limits. This reads only its local status.
    this.timer = setTimeout(async () => {
      const current = () => this.state.screen === screen && !this.state.busy;
      if (!current()) return;
      try {
        const { status } = await loginStatus(screen.login.flowId);
        if (!current()) return;
        if (status === "pending") {
          this.schedule(screen);
          return;
        }
        this.set({ screen: { kind: "list" }, error: "" });
        if (status === "completed") {
          await this.load();
          this.syncPreferences();
          if (!this.state.error && this.state.screen?.kind === "list") await this.close();
        }
      } catch (error) {
        if (!current()) return;
        this.set({ screen: { kind: "list" }, error: message(error) });
        await this.load();
        this.syncPreferences();
      }
    }, 1000);
  }
}
