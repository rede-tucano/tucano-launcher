import { PackCard } from "./Pack";
import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { checkUpdate, getLaunchPrefs, installUpdate, setLaunchPrefs, type LaunchPrefs } from "./ipc/launch";
import {
  Check, Coffee, HardDrive, Info, LockKeyhole, Palette, Settings as Gear, ShieldCheck, X,
} from "lucide-react";
import { version } from "../package.json";
import type { Appearance } from "./appearance";
import { clearCache } from "./ipc/qol";
import { AvatarPreference, MemoryControl } from "./Qol";
import type { Preferences } from "./useQol";

import { provider, type AccountProps } from "./AccountDialog";

import { JavaCard } from "./Java";
import type { Runtime } from "./useRuntime";

export type SettingsProps = AccountProps & {
  initialSection?: Section;
  runtime?: Runtime;
  preferences: Preferences;
  appearance: Appearance;
  onAppearance: (next: Appearance) => void;
  onClose: () => void;
};

const sections = [
  ["Geral", Gear, "Gerencie a conta usada para iniciar o jogo."],
  ["Aparência", Palette, "Escolha o tema e os efeitos visuais."],
  ["Java", Coffee, "Ajuste a memória e confira a instalação do Java."],
  ["Armazenamento", HardDrive, "Confira o pack e gerencie os arquivos temporários."],
  ["Privacidade", ShieldCheck, "Controle o uso de serviços externos"],
  ["Sobre", Info, "Informações e atualizações do launcher"],
] as const;
export type Section = typeof sections[number][0];

function Group({ title, children }: { title: string; children: ReactNode }) {
  return <section className="settings-group">
    <h3>{title}</h3>
    <div className="settings-card">{children}</div>
  </section>;
}

function Storage({ runtime, preferences }: SettingsProps) {
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  async function clear() {
    setBusy(true);
    setNotice("Limpando cache…");
    try {
      await clearCache();
      setNotice("Cache de avatares limpo.");
    } catch {
      setNotice("Não foi possível limpar o cache. Tente novamente.");
    } finally {
      setBusy(false);
    }
  }
  return <Group title="Arquivos do jogo">
    <div className="settings-row">
      <div><strong>CDN do launcher</strong>
        <p className="cdn-url">{runtime?.pack?.cdnBaseUrl ?? preferences.memory?.cdnBaseUrl ?? "Indisponível"}</p>
      </div>
    </div>
    <PackCard runtime={runtime} />
    <div className="settings-row">
      <div><strong>Dados em cache</strong><p>Remove os avatares da memória e do disco.</p></div>
      <button disabled={busy} onClick={() => void clear()}>Limpar cache</button>
    </div>
    <p className="cache-notice" role="status">{notice}</p>
    <div className="protected-paths">
      <strong><LockKeyhole size={16} aria-hidden />Pastas Protegidas</strong>
      <p>O manifesto não pode incluir saves/, screenshots/, sidemods/ ou logs/.</p>
      <p>Também ficam fora do pack os nomes com prefixo <code>accounts.</code> e os arquivos sidemods.json, options.txt, servers.dat, tokens.bin, settings.json e runtime.json.</p>
      <p>Somente arquivos oficiais obsoletos e sem alterações em mods/ e resourcepacks/ podem ser removidos na sincronização.</p>
    </div>
  </Group>;
}

function LaunchOptions({ java = false, reload }: { java?: boolean; reload?: () => void }) {
  const [prefs, setPrefs] = useState<LaunchPrefs | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let active = true;
    if (isTauri()) void getLaunchPrefs().then(value => { if (active) setPrefs(value); })
      .catch(() => { if (active) setError("Não foi possível carregar as preferências."); });
    return () => { active = false; };
  }, [attempt]);
  async function save(next: LaunchPrefs) {
    if (busy) return;
    setBusy(true); setError("");
    try { setPrefs(await setLaunchPrefs(next)); reload?.(); }
    catch { setError("Não foi possível salvar. Tente novamente."); }
    finally { setBusy(false); }
  }
  if (!prefs) return <div role="status">{error || "Carregando preferências…"}{error && <button onClick={() => { setError(""); setAttempt(value => value + 1); }}>Tentar novamente</button>}</div>;
  return <Group title={java ? "Preset JVM" : "Inicialização"}>
    {java ? <label className="settings-row"><span>Preset JVM</span><select disabled={busy} value={prefs.jvmPreset}
      onChange={e => void save({ ...prefs, jvmPreset: e.currentTarget.value as LaunchPrefs["jvmPreset"] })}>
      <option value="cobblemonOptimized">Otimizado Cobblemon</option><option value="standard">Padrão</option></select></label> : <>
      <label className="settings-row"><span>Ao iniciar o jogo</span><select disabled={busy} value={prefs.onLaunch}
        onChange={e => void save({ ...prefs, onLaunch: e.currentTarget.value as LaunchPrefs["onLaunch"] })}>
        <option value="stay">Manter aberto</option><option value="minimize">Minimizar</option><option value="close">Fechar</option></select></label>
      <label className="settings-row"><span>Resolução inicial</span><select disabled={busy} value={prefs.resolution}
        onChange={e => void save({ ...prefs, resolution: e.currentTarget.value as LaunchPrefs["resolution"] })}>
        <option value="default">Padrão</option><option value="1280x720">1280 × 720</option><option value="1920x1080">1920 × 1080</option><option value="fullscreen">Tela cheia</option></select></label>
      <label className="settings-row"><span>Conectar automaticamente ao servidor</span><input type="checkbox" role="switch" className="switch" disabled={busy} checked={prefs.quickPlay}
        onChange={e => void save({ ...prefs, quickPlay: e.currentTarget.checked })} /></label>
    </>}
    {error && <p role="alert">{error}</p>}
  </Group>;
}

function Updates() {
  const [result, setResult] = useState<{ version: string; available: string | null } | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  async function check() {
    setBusy(true); setMessage("");
    try { setResult(await checkUpdate()); } catch { setMessage("Não foi possível verificar atualizações. Tente novamente."); }
    finally { setBusy(false); }
  }
  async function install() {
    setBusy(true); setMessage("");
    try { await installUpdate(); setMessage("Atualização instalada."); }
    catch { setMessage("Não foi possível instalar a atualização. Tente novamente."); }
    finally { setBusy(false); }
  }
  return <div className="settings-row"><div><strong>Auto-Updater Ed25519</strong>
    <p role="status">{message || (result ? result.available ? `Versão ${result.available} disponível` : `Versão ${result.version} atualizada` : "Verifique atualizações assinadas.")}</p></div>
    <button disabled={busy} onClick={() => void (result?.available ? install() : check())}>{busy ? "Aguarde…" : result?.available ? "Instalar atualização" : "Verificar atualizações"}</button></div>;
}

function General({ account, onAccounts, preferences }: SettingsProps) {
  return <>
    <Group title="Contas">
      <div className="settings-row">
        <div><strong>{account?.nick ?? "Nenhuma conta ativa"}</strong><p>{account ? provider(account) : "Offline ou Microsoft"}</p></div>
        <button aria-haspopup="dialog" onClick={event => onAccounts?.(event.currentTarget)}>Gerenciar contas</button>
      </div>
    </Group>
    <LaunchOptions reload={preferences.update} />
  </>;
}

const effects = [
  ["performance", "Modo de desempenho", "Suspende efeitos visuais e animações."],
  ["glow", "Brilho ambiente da arte", "Realça a luz da ilustração de fundo."],
  ["glass", "Transparência (vidro fumê)", "Mostra a arte desfocada sob os painéis."],
  ["veil", "Véu de horário (Brasília)", "Adapta o tom da arte ao horário de Brasília."],
] as const;

function Theme({ appearance, onAppearance }: SettingsProps) {
  const reduced = appearance.performance || appearance.theme === "oled";
  return <>
    <fieldset className="theme-options">
      <legend>Tema</legend>
      {(["dark", "oled"] as const).map(theme => <label key={theme}>
        <input type="radio" name="theme" value={theme} checked={appearance.theme === theme}
          onChange={() => onAppearance({ ...appearance, theme })} />
        <span className="theme-preview" data-preview={theme} aria-hidden="true">
          <span /><span /><span />
        </span>
        <strong>{theme === "dark" ? "Escuro" : "OLED"}</strong>
        {appearance.theme === theme && <Check aria-hidden size={18} />}
      </label>)}
    </fieldset>
    <Group title="Efeitos visuais">
      {reduced && <p>O tema OLED e o modo de desempenho suspendem os efeitos. Suas escolhas ficam salvas.</p>}
      {effects.map(([key, name, hint]) => {
        const disabled = reduced && key !== "performance";
        return <label key={key} className="settings-row">
          <span><strong>{name}</strong><span id={key + "-hint"}>{hint}</span></span>
          <input type="checkbox" role="switch" className="switch" aria-label={name}
            aria-describedby={key + "-hint"} checked={!disabled && appearance[key] !== false}
            disabled={disabled}
            onChange={event => onAppearance({ ...appearance, [key]: event.currentTarget.checked })} />
        </label>;
      })}
    </Group>
  </>;
}

function DeleteData({ preferences }: { preferences: Preferences }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function confirm() {
    if (!preferences.erase || busy) return;
    setBusy(true);
    setError("");
    try {
      await preferences.erase();
    } catch {
      setError("Não foi possível concluir a exclusão. Tente novamente.");
      setBusy(false);
    }
  }
  return <Group title="Dados locais">
    <div className="settings-row delete-row">
      <p>Remove os dados do launcher neste computador.</p>
      <button aria-haspopup="dialog" onClick={() => {
        setError("");
        dialog.current?.showModal();
        cancel.current?.focus();
      }}>Apagar todos os dados locais</button>
      <dialog ref={dialog} className="delete-dialog" aria-labelledby="delete-title" aria-describedby="delete-details"
        onKeyDown={event => event.stopPropagation()} onCancel={event => { if (busy) event.preventDefault(); }}>
        <h2 id="delete-title">Apagar todos os dados locais?</h2>
        <p id="delete-details">As contas, credenciais salvas, preferências do launcher, Java gerenciado, cache do Minecraft e do Fabric, inventário, arquivos oficiais do pack e avatares em cache serão apagados deste computador. Seus mundos, capturas de tela, shaders pessoais e opções do jogo serão preservados. Esta ação é irreversível.</p>
        {error && <p role="alert">{error}</p>}
        <div>
          <button ref={cancel} disabled={busy} onClick={() => dialog.current?.close()}>Cancelar</button>
          <button disabled={busy} onClick={() => void confirm()}>{busy ? "Excluindo…" : "Excluir tudo"}</button>
        </div>
      </dialog>
    </div>
  </Group>;
}

function Content({ section, ...props }: SettingsProps & { section: Section }) {
  const configured = props.runtime?.pack?.manifestKeyConfigured ?? props.runtime?.status?.manifestKeyConfigured;
  switch (section) {
    case "Geral": return <General {...props} />;
    case "Aparência": return <Theme {...props} />;
    case "Java": return <>
      <Group title="Memória RAM">
        <div className="settings-control"><MemoryControl preferences={props.preferences} detailed /></div>
      </Group>
      <LaunchOptions java />
      <Group title="Ambiente de execução"><JavaCard runtime={props.runtime} /></Group>
    </>;
    case "Armazenamento": return <Storage {...props} />;
    case "Privacidade": return <><Group title="Avatares externos">
      <div className="settings-control">
        <AvatarPreference preferences={props.preferences} />
      </div>
    </Group>
      <DeleteData preferences={props.preferences} />
    </>;
    case "Sobre": return <Group title="Aplicativo">
      <div className="settings-row"><div><strong>Tucano Cobblemon</strong>
        <p>Versão {version} · Windows x64</p></div></div>
      <div className="settings-row"><div><strong>Assinatura Ed25519 do manifesto</strong>
        <p>{configured === undefined ? "Estado indisponível" : configured ?
          "Chave pública configurada" : "Chave pública pendente"}</p></div></div>
      <Updates />
    </Group>;
  }
}

export function Settings({ initialSection = "Geral", ...props }: SettingsProps) {
  const [section, setSection] = useState<Section>(initialSection);
  const tabs = useRef<(HTMLButtonElement | null)[]>([]);
  const panel = useRef<HTMLDivElement>(null);

  function select(next: Section) {
    setSection(next);
    if (panel.current) panel.current.scrollTop = 0;
  }

  function move(event: KeyboardEvent, index: number) {
    const total = sections.length;
    let next: number;
    switch (event.key) {
      case "Home": next = 0; break;
      case "End": next = total - 1; break;
      case "ArrowUp": case "ArrowLeft": next = (index + total - 1) % total; break;
      case "ArrowDown": case "ArrowRight": next = (index + 1) % total; break;
      default: return;
    }
    event.preventDefault();
    tabs.current[next]?.focus();
    const item = sections[next];
    if (item) select(item[0]);
  }

  return <main className="settings" tabIndex={-1}>
    <aside className="settings-menu">
      <h1>Ajustes</h1>
      <div role="tablist" aria-label="Configurações" aria-orientation="vertical">
        {sections.map(([name, Icon], index) => <button key={name}
          ref={element => { tabs.current[index] = element; }}
          id={`settings-tab-${index}`} role="tab" aria-selected={section === name}
          tabIndex={section === name ? 0 : -1} aria-controls={`settings-panel-${index}`}
          onClick={() => select(name)} onKeyDown={event => move(event, index)}>
          <Icon size={19} aria-hidden />{name}
        </button>)}
      </div>
    </aside>
    <button className="settings-close" aria-label="Fechar configurações" onClick={props.onClose}>
      <X size={18} aria-hidden />
    </button>
    <div className="settings-scroll" ref={panel}>
      <div className="settings-content">
        {sections.map(([name, , subtitle], index) => <div key={name}
          id={`settings-panel-${index}`} role="tabpanel" aria-labelledby={`settings-tab-${index}`}
          hidden={section !== name} tabIndex={0}>
          {section === name && <>
            <h2>{name}</h2><p>{subtitle}</p>
            <Content section={section} {...props} />
          </>}
        </div>)}
      </div>
    </div>
  </main>;
}
