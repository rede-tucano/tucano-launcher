import { useEffect, useState } from "react";
import {
  BookOpen, ChevronRight, ExternalLink, LayoutGrid, List, LockKeyhole, PackageOpen, Search,
} from "lucide-react";
import { listInstalledMods, openGitbook, type InstalledMod } from "./ipc/runtime";
import { running } from "./useRuntime";
import { formatBytes } from "./progressFormat";
import { Settings, type SettingsProps } from "./Settings";
import "./Pages.css";

const views = [["Grade", LayoutGrid], ["Lista", List]] as const;
type View = typeof views[number][0];

export function filterMods(items: InstalledMod[], filter: string, search: string) {
  return items.filter(item => item.category === "mod" &&
    (filter === "Todos" || (filter === "Oficiais" ? item.kind === "official" : item.kind === "optional")) &&
    `${item.name} ${item.id} ${item.path}`.toLocaleLowerCase("pt-BR").includes(search.trim().toLocaleLowerCase("pt-BR")));
}

export function Mods({ initialView = "Grade", pending = false }: { initialView?: View; pending?: boolean }) {
  const [filter, setFilter] = useState("Todos");
  const [search, setSearch] = useState("");
  const [view, setView] = useState<View>(initialView);
  const [items, setItems] = useState<InstalledMod[]>([]);
  const [state, setState] = useState<"loading" | "ready" | "error">("loading");
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (pending) return;
    let active = true;
    void listInstalledMods().then(result => {
      if (active) { setItems(result.items); setState("ready"); }
    }).catch(() => { if (active) setState("error"); });
    return () => { active = false; };
  }, [attempt, pending]);
  const matches = filterMods(items, filter, search);
  return <>
    <div className="mods-toolbar">
      <label className="mods-search">
        <Search size={18} aria-hidden />
        <input type="search" aria-label="Buscar mods" placeholder="Buscar nome, ID ou arquivo" value={search}
          onChange={event => setSearch(event.currentTarget.value)} />
      </label>
      <div role="group" aria-label="Visualização dos mods">
        {views.map(([name, Icon]) =>
          <button key={name} aria-label={name} title={name} aria-pressed={view === name} onClick={() => setView(name)}>
            <Icon size={18} aria-hidden />
          </button>)}
      </div>
    </div>
    <div className="mods-filters" role="group" aria-label="Filtrar mods">
      {["Todos", "Oficiais", "Opcionais"].map(name =>
        <button key={name} aria-pressed={filter === name} onClick={() => setFilter(name)}>{name}</button>)}
    </div>
    <div role="status">
      {pending || state === "loading" ? <p className="mods-message">Carregando mods instalados…</p> : state === "error" ?
        <div className="mods-empty"><h2>Não foi possível carregar os mods</h2><p>Confira a instalação e tente novamente.</p>
          <button onClick={() => { setState("loading"); setAttempt(value => value + 1); }}>Tentar novamente</button></div> : matches.length === 0 ? <div className="mods-empty">
        <span><PackageOpen size={28} aria-hidden /></span>
        <h2>{filter === "Opcionais" && !search ? "Nenhum mod opcional instalado" : "Nenhum mod encontrado"}</h2>
        <p>{filter === "Opcionais" && !search ? "Seus SideMods aparecerão aqui." : "Confira a busca e o filtro selecionado."}</p>
      </div> : <ModCards matches={matches} view={view} />}
    </div>
  </>;
}

export function ModCards({ matches, view }: { matches: InstalledMod[]; view: View }) {
  return <div className="mod-categories" data-view={view}>
        {matches.map(item => <section key={item.path}>
          <h3>{item.name}</h3>
          <small className="mod-badge" title={item.verified ? "SHA-256 conferido com o inventário local. A assinatura Ed25519 do manifesto é verificada ao sincronizar e iniciar o jogo." : undefined}>{item.verified ? <><LockKeyhole size={13} aria-hidden />Oficial · Ed25519</> : item.kind === "official" ? "Oficial" : "Opcional"}</small>
          <p title={item.description}>{item.description || item.path.split("/").at(-1)}</p>
          <small>{[item.version, formatBytes(item.sizeBytes), item.kind === "official" && !item.verified ? "Integridade não confirmada" : ""].filter(Boolean).join(" · ")}</small>
        </section>)}
  </div>;
}

const guides = [
  ["Como escolher um apelido?", "Em Ajustes, abra Geral, clique em Gerenciar contas e escolha Adicionar conta offline. Use de 3 a 16 letras de A a Z sem acentos, números ou sublinhado (_)."],
  ["Como ajustar a memória do jogo?", "Em Ajustes, abra Java e use o controle de memória RAM ou escolha um valor predefinido. O limite corresponde à memória utilizável do computador. Deixe espaço para o Windows e outros programas."],
  ["O que são SideMods?", "São mods opcionais do jogador. Em Meus Mods, use o filtro Opcionais para separá-los dos mods oficiais."],
  ["Como controlar os avatares?", "Em Ajustes, abra Privacidade e escolha se deseja carregar avatares externos."],
] as const;

function Guides() {
  const [open, setOpen] = useState<number | null>(null);
  const [error, setError] = useState(false);
  return <article className="launcher-guides">
    <h2>Primeiros passos</h2>
    {guides.map(([title, text], index) => <section key={title}>
      <h3>
        <button aria-expanded={open === index} aria-controls={`answer-${index}`}
          onClick={() => setOpen(open === index ? null : index)}>
          {title}<ChevronRight size={18} aria-hidden />
        </button>
      </h3>
      <p id={`answer-${index}`} hidden={open !== index}>{text}</p>
    </section>)}
    <aside><BookOpen size={20} aria-hidden /><strong>Guia completo no GitBook</strong>
      <button onClick={() => { setError(false); void openGitbook().catch(() => setError(true)); }}>Abrir guia <ExternalLink size={15} aria-hidden /></button>
      {error && <p role="alert">Não foi possível abrir o guia. Tente novamente.</p>}</aside>
  </article>;
}

export function Pages({ page, ...props }: SettingsProps & {
  page: "Meus Mods" | "Guias" | "Configurações";
}) {
  if (page === "Configurações") return <Settings {...props} />;
  return <main className="secondary-page" tabIndex={-1}>
    <div>
      <h1>{page}</h1>
      {page === "Meus Mods" ? <Mods pending={!!props.runtime?.busy || (!!props.runtime?.job && running(props.runtime.job))} /> : <Guides />}
    </div>
  </main>;
}
