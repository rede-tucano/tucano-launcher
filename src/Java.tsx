import { running, type Runtime } from "./useRuntime";

const phases = {
  verifying: "Verificando Java 21",
  downloading: "Baixando Java 21",
  committing: "Finalizando instalação",
  cancelling: "Cancelando",
  cancelled: "Instalação cancelada",
  completed: "Instalação concluída",
  failed: "Falha na instalação do Java 21",
};

function JavaControls({ runtime }: { runtime: Runtime | undefined }) {
  const { status, busy, error } = runtime ?? {};
  const job = runtime?.job ?? null;
  const active = running(job);
  const installing = active && runtime?.operation === "java";
  const check = error || !status || !status.supported;
  const retry = runtime?.operation === "java" && job?.phase === "failed";
  const label = check ? "Revalidar" : retry ? "Tentar novamente" : status.managedPresent ? "Reparar" : "Instalar Java 21";
  if (installing) {
    return <button disabled={busy || job.phase === "committing" || job.phase === "cancelling"}
      onClick={runtime.cancel} aria-describedby="java-status">Cancelar</button>;
  }
  return <>
    <button disabled={!runtime || busy || active} aria-describedby="java-status"
      onClick={check ? runtime?.revalidate : runtime?.install}>{label}</button>
    {!check && <button disabled={busy || active} onClick={runtime?.revalidate}>Revalidar</button>}
  </>;
}

function JavaStatus({ runtime }: { runtime: Runtime | undefined }) {
  const job = runtime?.operation === "java" ? runtime.job : null;
  const status = runtime?.status;
  const active = running(job);
  const result = !status ? "Estado indisponível" : !status.supported ? "Sistema sem suporte" :
    status.managedVersion ? "Java 21 pronto" :
      status.managedPresent ? "Java 21 precisa de reparo" : "Java 21 ausente";
  return <div className="java-status">
    <span id="java-status" aria-live="polite">
      {active ? phases[job.phase] : runtime?.busy && !status ? "Verificando Java 21…" :
        <>{job?.phase === "cancelled" && "Instalação cancelada · "}{result}</>}
    </span>
    {(runtime?.error || job?.phase === "failed") && <div role="alert">{runtime?.error ?? phases.failed}</div>}
    {active && <div className="java-progress">
      <progress aria-label={phases[job.phase]} max={job.bytesTotal || undefined}
        value={job.bytesTotal ? job.bytesDone : undefined} />
      {job.filesDone.toLocaleString("pt-BR")} {job.filesDone === 1 ? "arquivo" : "arquivos"} · {job.bytesDone.toLocaleString("pt-BR")}{job.bytesTotal ? " / " + job.bytesTotal.toLocaleString("pt-BR") : ""} bytes
    </div>}
  </div>;
}

export function JavaCard({ runtime }: { runtime: Runtime | undefined }) {
  const status = runtime?.status;
  return <div className="settings-row java-card">
    <div><strong>Temurin JRE 21</strong>
      <JavaStatus runtime={runtime} />
      {status && <p>Gerenciado · {status.managedVersion ?? (status.managedPresent ? "Inválido" : "Ausente")}<br />
        Sistema · {status.systemVersion ?? "Não detectado"} (apenas informativo)</p>}
    </div>
    <div className="java-buttons"><JavaControls runtime={runtime} /></div>
  </div>;
}
