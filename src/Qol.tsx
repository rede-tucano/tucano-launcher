import { useEffect, useRef, useState } from "react";
import { Minus, Plus, RefreshCw, UserRound, Users } from "lucide-react";
import { ramRecommendation, ramRisk } from "./ram";
import { headSize, readHead } from "./ipc/qol";
import type { Preferences, Status } from "./useQol";

const reasons = {
  timeout: "Sem resposta",
  offline: "Servidor indisponível",
  protocol: "Resposta inválida",
  configuration: "Endereço inválido",
};

export function statusLabel(status: Status) {
  switch (status.kind) {
    case "online": return "Online";
    case "unavailable": return reasons[status.reason];
    case "unconfigured": return "Aguardando servidor";
    case "preview": return "Prévia no navegador";
    case "loading": return "Consultando…";
  }
}

const formatGB = new Intl.NumberFormat("pt-BR", { maximumFractionDigits: 2 });
function MemoryRuler({ total, usable, free, value }: { total: number; usable?: number | undefined; free: number; value: number }) {
  const percent = (n: number) => Math.min(100, 100 * n / total) + "%";
  const label = "Instalada " + total + " GB · Utilizável " +
    (usable == null ? "indisponível" : formatGB.format(usable) + " GB") +
    " · Livre agora " + formatGB.format(free) + " GB · Selecionada " + value + " GB";
  return <div className="ram-ruler" role="img" aria-label={label} title={label}>
    {usable != null && <span className="ram-usable" style={{ width: percent(usable) }} />}
    <span className="ram-free" style={{ width: percent(free) }} />
    <span className="ram-selected" style={{ width: percent(value) }}>
      {value > free && <span className="ram-excess" style={{ left: free * 100 / value + "%" }} />}
    </span>
  </div>;
}
export function MemoryControl({ preferences, detailed = false }: { preferences: Preferences; detailed?: boolean }) {
  const { memory, busy, message, update, draft } = preferences;
  const value = draft ?? memory?.ramGiB ?? 0;
  const min = memory?.minGiB ?? 0;
  const max = memory?.maxGiB ?? 0;
  const free = memory && (memory.availableMiB ?? memory.availableGiB * 1024) / 1024;
  const usable = memory?.usableMiB ?? (memory?.totalGiB ?? 0) * 1024;
  const risk = ramRisk(value, usable, (free ?? 0) * 1024);
  const insufficient = max < min;
  const blocked = !memory || insufficient;
  const selected = Math.min(max, Math.max(min, value));
  const select = (ramGiB: number) => update({ ramGiB });
  const hint = message || (insufficient ? "RAM insuficiente para o jogo." :
    value > max ? "Reduza para até " + max + " GB." :
    value < min ? "Aumente para pelo menos " + min + " GB." :
    !detailed && risk.danger ? "Risco de travamentos." :
    !detailed && risk.aboveFree ? "Acima da RAM livre agora." : "");
  return <div className={detailed ? "memory memory-detail" : "memory"}>
    <div className="ram-row">
      {detailed ? <strong>RAM para o jogo{memory && ` · ${memory.totalGiB} GB instalados`}</strong> : <span>RAM{memory && <small> / {memory.totalGiB} GB</small>}</span>}
      <div className="ram-stepper" role="group" aria-label="Memória do jogo">
        <button disabled={blocked || value <= min} aria-label="Diminuir RAM"
          onClick={() => select(Math.min(max, value - 1))}><Minus size={15} /></button>
        <output>{memory ? value + " GB" : "—"}</output>
        <button disabled={blocked || value >= max} aria-label="Aumentar RAM"
          onClick={() => select(Math.max(min, value + 1))}><Plus size={15} /></button>
      </div>
    </div>
    {!detailed && memory && free != null && memory.totalGiB > 0 &&
      <MemoryRuler value={value} total={memory.totalGiB} free={free}
        usable={memory.usableMiB == null ? undefined : memory.usableMiB / 1024} />}
    {detailed && (!memory ? <p>Total e limite seguro indisponíveis</p> : <>
      {!insufficient && <>
        <input className="ram-range" type="range" aria-label="RAM para o jogo" step={1}
          min={min} max={max} value={selected} disabled={min === max}
          aria-valuemin={min} aria-valuemax={max} aria-valuenow={selected} aria-valuetext={selected + " GB"}
          onChange={event => select(event.currentTarget.valueAsNumber)} />
        <div className="ram-presets">
          {[4, 6, 8].filter(n => n >= min && n <= max).map(n =>
            <button key={n} aria-pressed={value === n} onClick={() => select(n)}>{n} GB</button>)}
        </div>
      </>}
      <div className="ram-advice">
        <p>Recomendado para o modpack <b>4–6 GB</b> · Tucano Cobblemon 1.21.1 + Fabric</p>
        <p>Recomendado para o seu PC <b>{ramRecommendation(usable)}</b> · Deixa folga para o Windows e outros apps.</p>
        {risk.aboveFree && !risk.danger && <p className="ram-warning">Acima da RAM livre agora — feche outros programas antes de jogar.</p>}
        {risk.danger && <p className="ram-danger" role="alert">Cuidado: usar quase toda ou toda a RAM pode causar lentidão e travamentos no Windows e no jogo.</p>}
      </div>
      <div className="ram-metrics">
        <p>Instalada <b>{memory.totalGiB} GB</b></p>
        <p>Utilizável <b>{memory.usableMiB == null ? "—" : formatGB.format(memory.usableMiB / 1024) + " GB"}</b></p>
        <p>Disponível agora <b>{formatGB.format(free ?? 0)} GB</b></p>
        <p>Preferência salva <b>{memory.ramGiB} GB</b></p>
        <p>Máximo alocável <b>{max} GB</b></p>
      </div>
    </>)}
    <div className="ram-info">
      <div className="ram-hint" data-danger={risk.danger} role="status">{hint}</div>
      <button className="remeasure" title="Medir novamente" aria-label="Medir novamente" disabled={busy} onClick={() => update()}>
        <RefreshCw aria-hidden size={14} /><span>Medir novamente</span>
      </button>
      {message && draft != null && !blocked && draft === selected &&
        <button className="remeasure" disabled={busy} onClick={() => select(draft)}>Tentar salvar de novo</button>}
    </div>
  </div>;
}

export function AvatarPreference({ preferences }: { preferences: Preferences }) {
  const { memory, busy, update, message } = preferences;
  return <div className="avatar-setting">
    <label className="avatar-choice">
      <span>Mostrar avatares dos jogadores</span>
      <input className="switch" type="checkbox" role="switch" aria-describedby="avatar-notice"
        checked={memory?.headsEnabled ?? false} disabled={!memory || busy}
        onChange={event => update({ headsEnabled: event.currentTarget.checked })} />
    </label>
    <p id="avatar-notice">Ao ativar, o launcher consulta a Mojang com seu nick local para descobrir o UUID oficial. Envia esse UUID ou o da conta Microsoft ativa e os UUIDs dos outros jogadores exibidos ao mc-heads.net. Os serviços consultados recebem seu endereço IP. O cache vale por até 24 horas. Arquivos vencidos são removidos na próxima leitura ou inicialização. Desativar interrompe novas consultas e apaga esse cache.</p>
    {message && <p role="alert">{message}</p>}
  </div>;
}

export function Head({ uuid }: { uuid: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [ready, setReady] = useState(false);
  useEffect(() => {
    let active = true;
    let retry: number | undefined;
    async function refresh() {
      const bytes = await readHead(uuid);
      if (!active) return;
      if (!bytes) {
        retry = window.setTimeout(() => { void refresh(); }, 300_000);
        return;
      }
      const context = canvas.current?.getContext("2d");
      if (!context) return;
      context.putImageData(new ImageData(bytes, headSize, headSize), 0, 0);
      setReady(true);
    }
    void refresh();
    return () => { active = false; window.clearTimeout(retry); };
  }, [uuid]);
  return <>
    {!ready && <UserRound size={20} />}
    <canvas ref={canvas} hidden={!ready} width={headSize} height={headSize} />
  </>;
}

export function Roster({ status, showHeads }: { status: Status; showHeads: boolean }) {
  if (status.kind !== "online" || status.sample === "hidden" || !status.players.length) {
    const empty = status.kind === "unconfigured" ? "Aguardando endereço oficial" :
      status.kind === "unavailable" ? statusLabel(status) :
      status.kind === "online" && status.sample !== "complete" ? "Lista indisponível" : "Nenhum jogador listado";
    return <div className="empty-roster">
      <span><Users size={26} strokeWidth={1.5} /></span>{empty}
    </div>;
  }
  return <>
    {status.sample === "partial" && <p className="ram-total">Lista parcial · {status.players.length} exibidos</p>}
    <ul className="online-list" aria-label="Jogadores online" tabIndex={0}>
      {status.players.map(({ name, uuid }) =>
        <li key={name}>
          <span aria-hidden="true">
            {showHeads && uuid ? <Head key={uuid} uuid={uuid} /> : <UserRound size={20} />}
          </span>
          {name}
        </li>)}
    </ul>
  </>;
}
