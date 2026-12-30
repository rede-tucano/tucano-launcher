import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Check, Pencil, RefreshCw, Trash2, X } from "lucide-react";
import { nickError, type AccountState, type AccountStore } from "./accounts";
import type { Account } from "./ipc/contracts";
import "./Accounts.css";

export type AccountProps = { account?: Account | undefined; onAccounts?: (trigger: HTMLButtonElement) => void };
export function provider(account: Account) {
  return account.kind === "offline" ? "Offline" : "Microsoft";
}

type Props = { state: AccountState; store: AccountStore };

function List({ state: { data, busy, error }, store }: Props) {
  if (!data) return error ? <button data-initial onClick={() => void store.load()}>Tentar novamente</button> :
    <p role="status">Carregando contas…</p>;
  return <>
    {data.accounts.length === 0 && <p>Adicione uma conta para escolher seu perfil de jogo.</p>}
    {data.accounts.map(account => {
      const active = account.id === data.activeAccountId;
      const reauth = account.status === "needs_reauth";
      return <div key={account.id} className="account-row">
        <button className="account-select" disabled={busy || reauth} aria-pressed={active}
          onClick={() => void store.mutate("select", account)}>
          <span><strong>{account.nick}</strong><small>{provider(account)}{active && " · Ativa"}{reauth && " · Entre novamente"}</small></span>
          {active && <Check size={16} aria-hidden />}
        </button>
        {account.kind === "offline" ?
          <button disabled={busy} aria-label={"Editar " + account.nick} title="Editar nick" onClick={() => store.edit(account)}><Pencil size={16} /></button> :
          <button disabled={busy || !data.microsoftConfigured} aria-label={"Revalidar " + account.nick} title="Revalidar sessão"
            onClick={() => void store.mutate("refresh", account)}><RefreshCw size={16} /></button>}
        <button disabled={busy} aria-label={"Remover " + account.nick} title="Remover conta"
          onClick={() => store.confirmRemoval(account)}><Trash2 size={16} /></button>
      </div>;
    })}
    <button data-initial className="account-primary" disabled={busy} onClick={() => store.edit()}>Adicionar conta offline</button>
    {data.microsoftConfigured ?
      <button disabled={busy} onClick={() => void store.start()}>Entrar com Microsoft</button> :
      <p>Microsoft · Em breve. Neste beta, escolha um apelido para jogar offline.</p>}
  </>;
}

function Device({ screen, store, busy }: { screen: Extract<AccountState["screen"], { kind: "device" }>; store: AccountStore; busy: boolean }) {
  const { login, deadline } = screen;
  const [seconds, setSeconds] = useState(login.expiresIn);
  const [notice, setNotice] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const timer = setInterval(() => setSeconds(Math.max(0, Math.ceil((deadline - Date.now()) / 1000))), 1000);
    return () => clearInterval(timer);
  }, [deadline]);
  async function copy() {
    try {
      await navigator.clipboard.writeText(login.userCode);
      setNotice("Código copiado.");
    } catch {
      input.current?.select();
      setNotice("Pressione Ctrl+C para copiar.");
    }
  }
  return <>
    <p>Abra {login.verificationUri} e digite o código abaixo. Não compartilhe este código.</p>
    <div className="account-row">
      <input readOnly aria-label="Código Microsoft" ref={input} value={login.userCode} onFocus={e => e.currentTarget.select()} />
      <button data-initial onClick={() => void copy()}>Copiar</button>
    </div>
    {notice && <p role="status">{notice}</p>}
    <button className="account-primary" disabled={busy || !seconds} onClick={() => void store.open()}>Abrir navegador</button>
    <progress aria-label="Tempo restante" value={seconds} max={login.expiresIn} />
    <p>{seconds ? <>Aguardando autorização · {Math.floor(seconds / 60)}:{String(seconds % 60).padStart(2, "0")}</> :
      "Aguardando confirmação da Microsoft…"}</p>
    <button disabled={busy} onClick={() => void store.close()}>Cancelar</button>
  </>;
}

export function dialogKey(store: AccountStore, event: Pick<KeyboardEvent, "key" | "preventDefault" | "stopPropagation">) {
  if (event.key !== "Escape") return;
  event.preventDefault();
  event.stopPropagation();
  void store.close();
}

export function AccountDialog({ state, store }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const { screen, busy, error, data } = state;
  const visible = !!screen;
  const loaded = !!data;
  useLayoutEffect(() => {
    const node = dialog.current;
    // Só após a remoção do modal o botão de origem deixa de estar inerte.
    if (!visible) return store.restoreFocus();
    if (!node) return;
    node.showModal();
    return () => node.close();
  }, [visible, store]);
  useLayoutEffect(() => {
    dialog.current?.querySelector<HTMLElement>("[data-initial]")?.focus();
  }, [screen?.kind, loaded]);
  if (!screen) return null;
  const offline = screen.kind === "offline" ? screen : null;
  const invalid = offline && nickError(data, offline.nick, offline.id);
  return <dialog className="accounts" ref={dialog} aria-labelledby="accounts-title"
    onCancel={event => { event.preventDefault(); void store.close(); }}
    onKeyDown={event => dialogKey(store, event)}>
    <header><h2 id="accounts-title">{offline ? offline.id ? "Editar conta offline" : "Conta offline" :
      screen.kind === "remove" ? "Remover conta?" : screen.kind === "list" ? "Contas" : "Entrar com Microsoft"}</h2>
      <button aria-label="Fechar contas" disabled={busy} onClick={() => void store.close(true)}><X size={18} /></button></header>
    {error && <p role="alert">{error}</p>}
    {screen.kind === "list" && <List store={store} state={state} />}
    {offline && <form onSubmit={e => { e.preventDefault(); void store.mutate("save"); }}>
      <label htmlFor="offline-nick">Nick do jogador</label>
      <input id="offline-nick" autoComplete="off" spellCheck={false} data-initial value={offline.nick}
        onChange={e => store.type(e.target.value)} disabled={busy} aria-invalid={!!offline.nick && !!invalid} aria-describedby="nick-help" />
      <p id="nick-help" aria-live="polite">{invalid || "Nick disponível."}</p>
      <p>Sem autenticação Microsoft. Use apenas em servidores com online-mode=false.</p>
      <div className="account-actions">
        <button disabled={busy} type="button" onClick={() => void store.close()}>Cancelar</button>
        <button className="account-primary" disabled={busy || !!invalid || !data}>Salvar e usar</button>
      </div>
    </form>}
    {screen.kind === "remove" && <>
      <p>Remover <strong>{screen.account.nick}</strong> deste launcher? {screen.account.kind === "microsoft" && "A sessão salva será apagada."}</p>
      <div className="account-actions">
        <button data-initial disabled={busy} onClick={() => void store.close()}>Cancelar</button>
        <button className="account-danger" disabled={busy} onClick={() => void store.mutate("remove")}>Remover</button>
      </div>
    </>}
    {screen.kind === "starting" && <><p role="status">Solicitando código…</p><button data-initial onClick={() => void store.close()}>Cancelar</button></>}
    {screen.kind === "device" && <Device screen={screen} store={store} busy={busy} />}
  </dialog>;
}
