import { running } from "./useRuntime";
import { useEffect, useState, type CSSProperties, type ReactNode } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { ChevronDown, ChevronLeft, ChevronRight, SlidersHorizontal, UserRound } from "lucide-react";
import type { Runtime } from "./useRuntime";
import { readProfileSnapshot, type ProfileResult } from "./ipc/profile";
import { type AccountProps } from "./AccountDialog";
import { Head, MemoryControl } from "./Qol";
import type { Preferences } from "./useQol";
import { formatBytes, formatProgress } from "./progressFormat";
import "./Home.css";

type Profile = ProfileResult | { status: "loading" | "preview" };

export function ProfileBadge({ profile, retry }: { profile: Profile; retry: () => void }) {
  if (profile.status === "ready") {
    const { minecraft, loader, cobblemon } = profile.snapshot;
    const versions = "Minecraft " + minecraft + " · Fabric " + loader.version + " · Cobblemon " + cobblemon;
    return <span data-tauri-drag-region className="versions" title={versions}>
      <span data-tauri-drag-region aria-hidden> · {minecraft} · Fabric</span>
      <span data-tauri-drag-region className="sr-only">{versions}</span>
    </span>;
  }
  if (profile.status === "error") {
    return <span data-tauri-drag-region role="alert" className="profile-error"><span data-tauri-drag-region>{profile.error.message}</span>
      {profile.error.retryable && <button onClick={retry}>Tentar novamente</button>}
    </span>;
  }
  return <span data-tauri-drag-region className="versions"> · {profile.status === "loading" ? "Lendo perfil…" : "Prévia no navegador"}</span>;
}

export function ProfileInfo() {
  const [profile, setProfile] = useState<Profile>({ status: typeof window !== "undefined" && isTauri() ? "loading" : "preview" });
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    void readProfileSnapshot().then(result => { if (active) setProfile(result); });
    return () => { active = false; };
  }, [attempt]);
  return <ProfileBadge profile={profile} retry={() => {
    setProfile({ status: "loading" });
    setAttempt(n => n + 1);
  }} />;
}

const stories = [
  { label: "Rede Tucano", title: "Tucano Cobblemon", text: "Explore o servidor oficial e monte sua equipe de Pokémon." },
];

export function nextIndex(current: number, step: number, count: number) {
  return (current + step + count) % count;
}

export function Carousel({ slides = stories }: { slides?: typeof stories }) {
  const [index, setIndex] = useState(0);
  const slide = slides[index];
  if (!slide) return null;
  const move = (step: number) => setIndex(i => nextIndex(i, step, slides.length));
  return <section className="story" aria-label="Destaques" aria-roledescription="carrossel">
    <div aria-live="polite" aria-atomic="true">
      <h1>{slide.title}</h1>
      <p>{slide.text}</p>
    </div>
    {slides.length > 1 && <div className="story-controls">
      <button aria-label="Destaque anterior" onClick={() => move(-1)}><ChevronLeft aria-hidden /></button>
      {slides.map(({ title }, i) => <button key={title} aria-label={`Mostrar destaque: ${title}`}
        aria-current={index === i ? "true" : undefined} onClick={() => setIndex(i)}><span /></button>)}
      <button aria-label="Próximo destaque" onClick={() => move(1)}><ChevronRight aria-hidden /></button>
    </div>}
  </section>;
}

export function validNick(value: string) {
  return /^[A-Za-z0-9_]{3,16}$/.test(value);
}

type Section = "Java" | "Sobre" | "Armazenamento";
type LaunchState =
  | { kind: "checking" }
  | { kind: "installJava"; repair: boolean }
  | { kind: "keyPending" }
  | { kind: "packUnavailable" }
  | { kind: "updateAvailable"; fileCount: number; totalBytes: number }
  | { kind: "working"; job: NonNullable<Runtime["job"]>; operation: Runtime["operation"] }
  | { kind: "ready" | "running" | "launching" }
  | { kind: "error"; section: Section; message: string; retry: () => void };

export function launchState(runtime?: Runtime): LaunchState {
  if (!runtime) return { kind: "checking" };
  const { job, operation, busy, error, packError, status, check } = runtime;
  if (runtime.game?.state === "running") return { kind: "running" };
  if (running(job) && job.stage === "launching") return { kind: "launching" };
  if (running(job)) return { kind: "working", job, operation };
  if (busy) return { kind: "checking" };
  if (error || !status?.supported) return {
    kind: "error", section: "Java", retry: runtime.revalidate,
    message: error ?? (status ? "Sistema sem suporte." : "Não foi possível verificar o Java."),
  };
  if (job?.phase === "failed") {
    if (operation === "launch") return { kind: "error", section: "Armazenamento", message: "Não foi possível iniciar o jogo.", retry: runtime.launch };
    if (operation === "java") return {
      kind: "error", section: "Java", message: "Falha ao instalar o Java 21.", retry: runtime.install,
    };
    return {
      kind: "error", section: "Armazenamento",
      message: operation === "sync" ? "Falha ao sincronizar o pack." : "A operação falhou.",
      retry: operation === "sync" && status.managedVersion && check?.state === "updateAvailable" ? runtime.sync : runtime.checkPack,
    };
  }
  if (!status.managedVersion) return { kind: "installJava", repair: status.managedPresent };
  if (packError || !check) return {
    kind: "error", section: "Armazenamento", message: packError ?? "Não foi possível verificar o pack.", retry: runtime.checkPack,
  };
  switch (check.state) {
    case "manifestKeyUnconfigured": return { kind: "keyPending" };
    case "manifestUnavailable": return { kind: "packUnavailable" };
    case "manifestSignatureInvalid": return {
      kind: "error", section: "Armazenamento", message: "Assinatura do pack inválida.", retry: runtime.checkPack,
    };
    case "updateAvailable": return { kind: "updateAvailable", fileCount: check.fileCount, totalBytes: check.totalBytes };
    case "upToDate": return { kind: runtime.game ? "ready" : "checking" };
  }
}

const number = new Intl.NumberFormat("pt-BR");
type Action = () => void | Promise<void> | undefined;
function describe(state: LaunchState, runtime?: Runtime): {
  label: string; section: Section; detail?: string; action?: Action | undefined; button?: string;
} {
  const pack = { section: "Armazenamento" as const, button: "Verificar pack", action: runtime?.checkPack };
  switch (state.kind) {
    case "checking": return { section: "Java", label: "Verificando arquivos", button: "Verificando…" };
    case "installJava": return {
      section: "Java", label: state.repair ? "Java 21 precisa de reparo" : "Java 21 ausente",
      button: "Instalar Java 21", action: runtime?.install,
    };
    case "keyPending": return { ...pack, section: "Sobre", label: "Chave pendente", detail: "Chave do pack pendente" };
    case "packUnavailable": return { ...pack, label: "Pack pendente", detail: "Pack ainda não publicado" };
    case "updateAvailable": return {
      ...pack, label: "Atualização disponível", button: "Atualizar", action: runtime?.sync,
      detail: number.format(state.fileCount) + (state.fileCount === 1 ? " arquivo" : " arquivos") + " · " + formatBytes(state.totalBytes),
    };
    case "running": return { section: "Java", label: "Jogo aberto", button: "Jogo aberto" };
    case "launching": return { section: "Java", label: "Abrindo jogo...", button: "Abrindo jogo..." };
    case "ready": return { ...pack, label: "Pronto", detail: "Java e pack prontos para jogar." };
    case "error": return { section: state.section, label: state.message, button: "Tentar novamente", action: state.retry };
    case "working": {
      const { job, operation } = state;
      const target = job.stage === "java" || operation === "java" ? "Java 21" : job.stage === "pack" || operation === "sync" ? "pack" : job.stage === "minecraft" ? "Minecraft e Fabric" : job.stage === "launching" ? "jogo" : "arquivos";
      const label = job.stage === "launching" ? "Iniciando jogo" : job.phase === "committing" ? "Aplicando alterações" : job.phase === "cancelling" ? "Cancelando" :
        (job.phase === "verifying" ? "Verificando " : "Baixando ") + target;
      return {
        section: operation === "java" ? "Java" : "Armazenamento", label,
        detail: formatProgress(job.bytesDone, job.bytesTotal, job.filesDone),
      };
    }
  }
}

function LaunchAction({ state, runtime, onPlay }: { state: LaunchState; runtime?: Runtime | undefined; onPlay: (element: HTMLButtonElement) => void }) {
  const { label, action, button, detail } = describe(state, runtime);
  if (state.kind !== "working") {
    if (state.kind === "ready") return <button className="play"
      disabled={runtime?.busy} title={detail} aria-describedby="launch-status" onClick={event => onPlay(event.currentTarget)}>Jogar</button>;
    return <button className="play" data-state={state.kind} disabled={!action} title={detail} aria-describedby="launch-status" onClick={action}>{button}</button>;
  }
  const { job } = state;
  const percent = job.bytesTotal && Number.isFinite(job.bytesDone) && Number.isFinite(job.bytesTotal)
    ? Math.max(0, Math.min(100, Math.floor(job.bytesDone * 100 / job.bytesTotal))) : undefined;
  const cancel = !runtime?.busy && (job.phase === "verifying" || job.phase === "downloading");
  const speed = runtime?.bytesPerSecond;
  const phase = job.phase === "committing" ? "Finalizando" : job.phase === "cancelling" ? "Cancelando"
    : job.stage === "java" || state.operation === "java" ? "Java 21"
    : job.stage === "pack" || state.operation === "sync" ? "Modpack"
    : job.stage === "minecraft" ? "Minecraft" : "Finalizando";
  const progress = formatProgress(job.bytesDone, job.bytesTotal, job.filesDone);
  const rate = speed != null && Number.isFinite(speed) ? " · " + formatBytes(speed) + "/s" : "";
  const line = progress + rate;
  const content = <><b>{phase} {percent == null ? "" : percent + "%"}</b><span><span>{progress}</span>{rate}</span></>;
  return <div className="job-control" style={{ "--progress": (percent ?? 0) + "%" } as CSSProperties}>
    <div className="job-fill" aria-hidden="true" data-complete={percent === 100} />
    <div className="job-data" role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100}
      aria-valuenow={percent} aria-valuetext={line} title={detail}>
      <div className="job-text">{content}</div>
      <div className="job-text job-text-filled" aria-hidden="true" data-complete={percent === 100}>{content}</div>
    </div>
    <button className="cancel-job" disabled={!cancel} onClick={runtime?.cancel} aria-label="Cancelar" title="Cancelar">×</button>
  </div>;
}

type DockProps = AccountProps & {
  runtime?: Runtime; preferences?: Preferences; foreground?: boolean; players?: ReactNode;
  onMods?: () => void; onSettings?: (section: Section) => void;
};
export function LaunchBar({ runtime, account, onAccounts, preferences, onMods, players, foreground, onSettings }: DockProps) {
  const valid = account?.status === "ready";
  const state = launchState(runtime);
  const { section, detail, label } = describe(state, runtime);
  const cancelled = runtime?.job?.phase === "cancelled" && !runtime.busy;
  return <>
    <div className="launch">
      <button className="account" aria-haspopup="dialog" title={account && !preferences?.memory?.headsEnabled ? "Ative os avatares em Ajustes → Privacidade" : account?.nick ?? "Contas"}
        onClick={e => onAccounts?.(e.currentTarget)}>
        <span className="account-head" aria-hidden>
          {foreground && account && valid && preferences?.memory?.headsEnabled && !preferences.busy ?
            <Head key={account.uuid} uuid={account.uuid} /> : <UserRound size={20} />}
        </span>
        <span>{account?.nick ?? "Contas"}{!valid && <small>{account ? "Reconectar" : "Escolher conta"}</small>}</span>
        <ChevronDown aria-hidden size={15} />
      </button>
      {preferences && <div className="dock-memory"><MemoryControl preferences={preferences} /></div>}
      {onMods && <button className="side-mods" onClick={onMods} aria-label="SideMods" title="SideMods">
        <SlidersHorizontal size={17} aria-hidden /><span>SideMods</span>
      </button>}
      <LaunchAction state={state} runtime={runtime} onPlay={element => {
        if (!valid) onAccounts?.(element); else void runtime?.launch();
      }} />
    </div>
    <footer className="home-footer">
      {state.kind === "running" ?
        <span className="runtime-status" data-state="running" id="launch-status" role="status">{label}</span> :
        <button className="runtime-status" data-runtime-settings data-state={state.kind}
        title={(detail ? detail + " · " : "") + "Abrir ajustes de " + section} onClick={() => onSettings?.(section)}>
        <span id="launch-status" aria-live="polite">
          {cancelled && (runtime.operation === "java" ? "Instalação cancelada · " : "Operação cancelada · ")}
          {state.kind === "working" && runtime?.error && runtime.error + " "}{label}
        </span>
        </button>}
      {players}
    </footer>
  </>;
}

export function Home(props: DockProps) {
  return <main className="home" tabIndex={-1}>
    <Carousel />
    <LaunchBar {...props} />
  </main>;
}
