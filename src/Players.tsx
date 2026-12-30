import { useRef, useState } from "react";
import { ChevronRight, Users, X } from "lucide-react";
import { Head, Roster } from "./Qol";
import type { Preferences, Status } from "./useQol";

export function closeDrawer(dialog: Pick<HTMLDialogElement, "close">, trigger: Pick<HTMLButtonElement, "focus">) {
  dialog.close();
  trigger.focus();
}

export function outsideDialog(rect: Pick<DOMRect, "left" | "right" | "top" | "bottom">, x: number, y: number) {
  return x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom;
}

interface PlayersProps {
  status: Status;
  foreground: boolean;
  preferences: Preferences;
}

export function Players({ status, foreground, preferences }: PlayersProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const data = status.kind === "online" ? status : null;
  const showHeads = foreground && !preferences.busy && preferences.memory?.headsEnabled === true;
  const sample = data && data.sample !== "hidden" ? data.players.slice(0, 3) : [];

  function dismiss() {
    setOpen(false);
    if (dialog.current && trigger.current) closeDrawer(dialog.current, trigger.current);
  }

  return <>
    <button type="button" ref={trigger} className="player-summary" aria-haspopup="dialog" aria-expanded={open}
      onClick={() => { dialog.current?.showModal(); setOpen(true); }}>
      {sample.length ? <span className="mini-heads" aria-hidden>
        {sample.map(({ name, uuid }) => <span key={name}>
          {showHeads && uuid && !open ? <Head key={uuid} uuid={uuid} /> : name.charAt(0).toUpperCase()}
        </span>)}
      </span> : <Users size={15} aria-hidden />}
      <span>Jogadores online{data?.online != null
        ? <>: <b>{data.online}{data.max != null && "/" + data.max}</b></>
        : " · " + (status.kind === "unconfigured" ? "Sem endereço" : "Indisponível")}</span>
      <ChevronRight size={15} aria-hidden />
    </button>
    <dialog ref={dialog} aria-labelledby="players-title" className="player-drawer"
      onClick={event => {
        const element = event.currentTarget;
        if (event.target === element && outsideDialog(element.getBoundingClientRect(), event.clientX, event.clientY)) dismiss();
      }}
      onCancel={event => { event.preventDefault(); dismiss(); }}>
      <header>
        <h2 id="players-title">Jogadores online</h2>
        <button aria-label="Fechar lista de jogadores" onClick={dismiss}><X size={18} /></button>
      </header>
      {data?.online != null && data.max != null && <p>{data.online} de {data.max} vagas ocupadas</p>}
      <Roster status={status} showHeads={open && showHeads} />
    </dialog>
  </>;
}
