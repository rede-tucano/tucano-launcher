import { CrashDialog } from "./CrashDialog";
import { checkUpdate, installUpdate, openInstanceFolder } from "./ipc/launch";
import { WindowControls } from "./WindowControls";
import { AccountDialog } from "./AccountDialog";
import { AccountStore, activeAccount } from "./accounts";
import { useRuntime } from "./useRuntime";
import { openDiscord } from "./ipc/runtime";
import { isTauri } from "@tauri-apps/api/core";
import { useSyncExternalStore, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Box, Compass, FolderOpen, House, Settings } from "lucide-react";
import logo from "./assets/icone.png";
import { Home, ProfileInfo } from "./Home";
import { Pages } from "./Pages";
import { Players } from "./Players";
import { usePreferences, useServer, type Status } from "./useQol";
import { HeroAtmosphere } from "./HeroAtmosphere";
import { useAppearance } from "./appearance";
import type { Section } from "./Settings";
import hero from "./assets/hero.jpg";
import "./Shell.css";

export function DiscordIcon({ size = 21 }: { size?: number; strokeWidth?: number }) {
  return <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
    <path d="M20.317 4.369A19.79 19.79 0 0 0 15.43 2.85a.074.074 0 0 0-.078.037c-.211.375-.445.864-.609 1.249a18.27 18.27 0 0 0-5.487 0 12.64 12.64 0 0 0-.617-1.249.077.077 0 0 0-.078-.037 19.736 19.736 0 0 0-4.887 1.519.07.07 0 0 0-.033.028C.526 9.045-.327 13.579.091 18.057a.082.082 0 0 0 .031.056 19.9 19.9 0 0 0 5.993 3.029.077.077 0 0 0 .084-.027c.462-.63.874-1.295 1.226-1.994a.076.076 0 0 0-.041-.106 13.107 13.107 0 0 1-1.872-.892.077.077 0 0 1-.008-.128c.126-.094.252-.192.372-.291a.074.074 0 0 1 .077-.01c3.927 1.793 8.18 1.793 12.061 0a.074.074 0 0 1 .078.01c.12.099.246.197.373.291a.077.077 0 0 1-.006.128c-.599.35-1.225.646-1.873.891a.077.077 0 0 0-.04.107c.36.698.772 1.363 1.225 1.993a.076.076 0 0 0 .084.028 19.84 19.84 0 0 0 6.002-3.029.077.077 0 0 0 .031-.055c.5-5.177-.838-9.674-3.55-13.66a.061.061 0 0 0-.031-.03ZM8.02 15.332c-1.182 0-2.155-1.085-2.155-2.418 0-1.333.954-2.418 2.155-2.418 1.21 0 2.173 1.094 2.154 2.418 0 1.333-.954 2.418-2.154 2.418Zm7.975 0c-1.182 0-2.155-1.085-2.155-2.418 0-1.333.954-2.418 2.155-2.418 1.21 0 2.173 1.094 2.154 2.418 0 1.333-.944 2.418-2.154 2.418Z" />
  </svg>;
}

const navigation = [
  ["Início", House], ["Meus Mods", Box], ["Guias", Compass],
  ["Pasta", FolderOpen], ["Discord", DiscordIcon], ["Configurações", Settings],
] as const;
type Page = Exclude<typeof navigation[number][0], "Pasta" | "Discord" | "Configurações">;

export function ServerChip({ status }: { status: Status }) {
  const data = status.kind === "online" ? status : null;
  return <span className="status-chip" data-tauri-drag-region data-online={!!data}
    title={data?.pingMs == null ? "Ping indisponível" : undefined}>
    {data ? "Servidor Online" : "Aguardando servidor"}
    {data?.pingMs != null && <b data-tauri-drag-region> · {data.pingMs} ms</b>}
  </span>;
}
export function App() {
  const [epoch, setEpoch] = useState(0);
  return <Session key={epoch} reset={() => setEpoch(value => value + 1)} />;
}

function Session({ reset }: { reset: () => void }) {
  const [page, setPage] = useState<Page>("Início");
  const [inviteError, setInviteError] = useState(false);
  const [settings, setSettings] = useState<Section | null>(null);
  const preferences = usePreferences(reset);
  const runtime = useRuntime();
  const [store] = useState(() => new AccountStore(() => preferences.update()));
  const accountState = useSyncExternalStore(store.subscribe, store.snapshot, store.snapshot);
  const account = activeAccount(accountState.data);
  const onAccounts = (trigger: HTMLButtonElement) => store.show(trigger);
  useEffect(() => {
    if (isTauri()) void store.load(preferences.memory?.revision);
  }, [store, preferences.memory?.revision]);
  useEffect(() => () => store.dispose(), [store]);
  const [available, setAvailable] = useState<string | null>(null);
  const [installing, setInstalling] = useState(false);
  const [updateFailed, setUpdateFailed] = useState(false);
  useEffect(() => {
    let active = true;
    if (isTauri()) void checkUpdate().then(result => {
      if (active) setAvailable(result.available);
    }).catch(() => undefined);
    return () => { active = false; };
  }, []);
  async function upgrade() {
    setInstalling(true);
    try { await installUpdate(); setAvailable(null); }
    catch { setUpdateFailed(true); }
    finally { setInstalling(false); }
  }
  const server = useServer();
  const { appearance, onAppearance } = useAppearance();
  const root = useRef<HTMLDivElement>(null);
  const nextFocus = useRef<string | null>(null);

  useLayoutEffect(() => {
    if (nextFocus.current) root.current?.querySelector<HTMLElement>(nextFocus.current)?.focus();
    nextFocus.current = null;
  }, [page, settings]);

  useEffect(() => {
    if (settings || page !== "Início" || appearance.theme === "oled" || appearance.performance || !server.foreground || !runtime.game || runtime.game.state === "running") return;
    const dock = root.current?.querySelector<HTMLElement>(".launch");
    if (!dock) return;
    const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
    let frame = 0;
    function move(event: PointerEvent) {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        if (!dock) return;
        const rect = dock.getBoundingClientRect();
        dock.style.setProperty("--mouse-x", event.clientX - rect.left + "px");
        dock.style.setProperty("--mouse-y", event.clientY - rect.top + "px");
      });
    }
    const update = () => {
      cancelAnimationFrame(frame);
      if (motion.matches) dock.removeEventListener("pointermove", move);
      else dock.addEventListener("pointermove", move);
    };
    update();
    motion.addEventListener("change", update);
    return () => {
      cancelAnimationFrame(frame);
      motion.removeEventListener("change", update);
      dock.removeEventListener("pointermove", move);
    };
  }, [settings, page, appearance.theme, appearance.performance, server.foreground, runtime.game?.state]);

  function navigate(next: Page) {
    if (next === page) return;
    nextFocus.current = "main";
    setPage(next);
  }

  function openSettings(section: Section) {
    nextFocus.current = "main";
    setSettings(section);
  }

  function closeSettings() {
    nextFocus.current = settings === "Geral" ? "[data-settings]" : "[data-runtime-settings]";
    setSettings(null);
  }

  const props = { runtime, account, onAccounts, preferences, appearance, onAppearance, onClose: closeSettings };
  const home = !settings && page === "Início";
  return <div ref={root} className="launcher" data-theme={appearance.theme} data-performance={appearance.performance}
    data-foreground={server.foreground}
    onKeyDown={event => {
      if (settings && event.key === "Escape" && !event.defaultPrevented &&
          !(event.target instanceof Element && event.target.closest("dialog"))) closeSettings();
    }}>
    <div className="launcher-shell" data-home={home} data-settings-open={!!settings}>
      <div className="shell-art" aria-hidden>
        <div className="hero-frame">
          <img src={hero} alt="" fetchPriority="high" />
          <HeroAtmosphere home={home} theme={appearance.theme} performance={appearance.performance}
            foreground={server.foreground && runtime.game !== null} playing={runtime.game?.state === "running"} />
        </div>
      </div>
      <header className="shell-top" data-tauri-drag-region>
        <strong data-tauri-drag-region>Rede Tucano</strong>
        <ProfileInfo />
        <ServerChip status={server.status} />
        <WindowControls />
      </header>
      {!settings && <nav className="rail" aria-label="Navegação principal">
        <div className="rail-logo" data-tauri-drag-region><img src={logo} alt="" /></div>
        <span className="rail-marker" aria-hidden data-page={page} />
        {navigation.map(([label, Icon]) => {
          const config = label === "Configurações";
          return <button key={label} data-settings={config || undefined}
            aria-current={page === label ? "page" : undefined}
            aria-label={config ? "Ajustes, Configurações" : label} title={label}
            onClick={() => {
              if (config) openSettings("Geral");
              else if (label === "Pasta") {
                void openInstanceFolder("instance").catch(() => setInviteError(true));
              } else if (label === "Discord") {
                setInviteError(false);
                void openDiscord().catch(() => setInviteError(true));
              } else navigate(label);
            }}>
            <Icon size={21} strokeWidth={1.5} aria-hidden />
            {config ? "Ajustes" : label === "Meus Mods" ? "Mods" : label}
          </button>;
        })}
      </nav>}
      {settings ? <Pages page="Configurações" initialSection={settings} {...props} /> :
        page === "Início" ? <Home runtime={runtime} account={account} onAccounts={onAccounts} preferences={preferences}
          onMods={() => navigate("Meus Mods")} foreground={server.foreground} onSettings={openSettings}
          players={<Players {...server} preferences={preferences} />} /> :
        <Pages key={page} page={page} {...props} />}
    </div>
    <CrashDialog runtime={runtime} preferences={preferences} />
    {available && !settings && runtime.game?.state !== "running" && <button className="invite-error update-notice"
      disabled={installing || runtime.busy} onClick={() => {
        if (updateFailed) { setAvailable(null); openSettings("Sobre"); } else void upgrade();
      }}>
      {installing ? "Verificando e instalando…" : updateFailed ? "Falha na atualização. Abrir Sobre" : "Atualizar launcher para " + available}
    </button>}
    <AccountDialog store={store} state={accountState} />
    {inviteError && <button className="invite-error" role="alert" onClick={() => setInviteError(false)}>
      Não foi possível abrir o item solicitado. Fechar
    </button>}
  </div>;
}
