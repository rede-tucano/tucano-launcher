import { formatBytes } from "./progressFormat";
import { running, type Runtime } from "./useRuntime";
import type { PackCheck } from "./ipc/runtime";

const labels = {
  manifestKeyUnconfigured: "Chave do pack pendente",
  manifestUnavailable: "Pack ainda não publicado",
  manifestSignatureInvalid: "Assinatura do pack inválida. A atualização foi bloqueada.",
  updateAvailable: "Atualização disponível",
  upToDate: "Pack atualizado",
};

function counts({ fileCount, totalBytes }: Pick<PackCheck, "fileCount" | "totalBytes">) {
  return `${fileCount.toLocaleString("pt-BR")} ${fileCount === 1 ? "arquivo" : "arquivos"} · ${formatBytes(totalBytes)}`;
}

function failure({ check, packError, job, operation }: Runtime) {
  if (check?.state === "manifestSignatureInvalid") return labels.manifestSignatureInvalid;
  if (packError) return packError;
  if (job?.phase === "failed" && operation !== "java") {
    return operation === "sync" ? "Falha ao sincronizar o pack." : "A operação falhou.";
  }
}

function PackStatus({ runtime }: { runtime: Runtime }) {
  const { check, job, busy } = runtime;
  const error = failure(runtime);
  return <div className="pack-status" id="pack-status">
    <span aria-live="polite">
      {running(job) ? "Operação em andamento" : busy ? "Verificando pack…" : !error && check && <>
        {runtime.operation === "sync" && job?.phase === "cancelled" && "Operação cancelada · "}
        {labels[check.state]}
        {check.state === "updateAvailable" && <> · {counts(check)}</>}
      </>}
    </span>
    {error && <div role="alert">{error}</div>}
  </div>;
}

export function PackCard({ runtime }: { runtime: Runtime | undefined }) {
  const pack = runtime?.pack;
  return <div className="settings-row pack-card">
    <div><strong>Modpack oficial</strong>
      {pack ? <>
        <p className="pack-info">{pack.inventory ? <>Versão {pack.inventory.version} · {counts(pack.inventory)}</> :
          "Sem inventário local"}</p>
        <p>Chave Ed25519 {pack.manifestKeyConfigured ? "configurada" : "pendente"}</p>
      </> : <p>Inventário indisponível</p>}
      {runtime && <PackStatus runtime={runtime} />}
    </div>
    <button disabled={!runtime || runtime.busy || running(runtime.job)}
      aria-describedby={runtime ? "pack-status" : undefined} onClick={runtime?.checkPack}>
      {runtime && failure(runtime) ? "Tentar novamente" : "Verificar pack"}
    </button>
  </div>;
}
