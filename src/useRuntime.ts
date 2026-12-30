import { gameStatus, stopGame, type GameStatus } from "./ipc/launch";
import { launchGame } from "./ipc/runtime";
import { isTauri } from "@tauri-apps/api/core";
import { useEffect, useState, useSyncExternalStore } from "react";
import { checkModpack, syncModpack, syncStatus, type PackCheck, type SyncStatus } from "./ipc/runtime";
import { activeJob, cancelJob, installJava, runtimeStatus, watchJobs, type RuntimeJob, type RuntimeStatus } from "./ipc/runtime";

export function running(job: RuntimeJob | null): job is RuntimeJob & { phase: "verifying" | "downloading" | "committing" | "cancelling" } {
  return !!job && !["failed", "cancelled", "completed"].includes(job.phase);
}

type State = {
  pack: SyncStatus | null;
  check: PackCheck | null;
  packError: string | null;
  operation: "java" | "sync" | "launch" | null;
  game: GameStatus | null;
  status: RuntimeStatus | null;
  job: RuntimeJob | null;
  bytesPerSecond: number | null;
  busy: boolean;
  error: string | null;
};

export class RuntimeStore {
  private state: State = {
    status: null, job: null, bytesPerSecond: null, busy: true, error: null,
    operation: null, pack: null, check: null, packError: null, game: null,
  };
  private subscribers = new Set<() => void>();
  private epoch = 0;
  private stop: (() => void) | undefined;
  private timer?: ReturnType<typeof setTimeout>;
  private gameTimer?: ReturnType<typeof setTimeout>;
  private gameEpoch = 0;
  private sample: { id: string; at: number; bytes: number } | undefined;

  snapshot = () => this.state;
  subscribe = (notify: () => void) => {
    this.subscribers.add(notify);
    return () => this.subscribers.delete(notify);
  };
  private update(change: Partial<State>) {
    if (change.job !== undefined) change.bytesPerSecond = this.speed(change.job);
    this.state = { ...this.state, ...change };
    this.subscribers.forEach(notify => notify());
  }

  private speed(job: RuntimeJob | null) {
    if (job?.phase !== "downloading") {
      this.sample = undefined;
      return null;
    }
    const now = performance.now();
    const previous = this.sample;
    const next = { id: job.jobId, at: now, bytes: job.bytesDone };
    if (!previous || previous.id !== job.jobId || previous.bytes > job.bytesDone) {
      this.sample = next;
      return null;
    }
    const elapsed = now - previous.at;
    const rate = this.state.bytesPerSecond;
    if (elapsed < 250) return rate;
    this.sample = next;
    const instant = (job.bytesDone - previous.bytes) * 1000 / elapsed;
    // Time-based smoothing keeps the same response across event frequencies.
    return rate === null ? instant : rate + (instant - rate) * (1 - Math.exp(-elapsed / 1500));
  }

  dispose = () => {
    ++this.epoch;
    ++this.gameEpoch;
    clearTimeout(this.gameTimer);
    this.stop?.();
    this.stop = undefined;
    this.sample = undefined;
    clearTimeout(this.timer);
  };

  // Recover events missed while starting a job or during a WebView reload.
  private reconcile = async (epoch: number, error: string | null = null) => {
    clearTimeout(this.timer);
    try {
      const job = await activeJob();
      if (epoch !== this.epoch) return;
      if (running(job)) {
        const current = this.state.job;
        if (!current || job.jobId !== current.jobId || job.seq >= current.seq) {
          this.update({ job, busy: false, error, operation: current?.jobId === job.jobId ? this.state.operation : null });
        } else if (this.state.busy) {
          this.update({ busy: false });
        }
      } else {
        if (job?.jobId !== this.state.job?.jobId) this.update({ operation: null });
        await this.verify(job, error);
        return;
      }
    } catch {
      if (epoch !== this.epoch) return;
      this.update({ busy: false, error: "Não foi possível consultar a instalação." });
    }
    if (epoch === this.epoch && running(this.state.job)) {
      this.timer = setTimeout(() => void this.reconcile(epoch), 2000);
    }
  };

  private receive = (job: RuntimeJob) => {
    const current = this.state.job;
    if (!running(current) || current.jobId !== job.jobId || current.seq >= job.seq) return;
    if (running(job)) this.update({ job, error: null });
    else void this.verify(job);
  };

  connect = async () => {
    this.dispose();
    const epoch = this.epoch;
    void this.pollGame(this.gameEpoch);
    this.update({ busy: true, error: null });
    try {
      const stop = await watchJobs(job => {
        if (this.stop === stop) this.receive(job);
      });
      if (epoch !== this.epoch) return stop();
      this.stop = stop;
      await this.reconcile(epoch);
    } catch {
      if (epoch === this.epoch) this.update({ busy: false, error: "Não foi possível acompanhar a instalação." });
    }
  };

  private async verify(job: RuntimeJob | null, error: string | null = null) {
    const epoch = ++this.epoch;
    clearTimeout(this.timer);
    this.update({ job, busy: true, error: null, check: null, packError: null });
    if (job?.phase === "completed" && (this.state.operation === "launch" || job.stage === "launching")) {
      clearTimeout(this.gameTimer);
      await this.pollGame(++this.gameEpoch);
      if (epoch !== this.epoch) return;
    }
    const [status, pack] = await Promise.all([runtimeStatus().catch(() => null), syncStatus().catch(() => null)]);
    if (epoch !== this.epoch) return;
    const check = pack ? await checkModpack().catch(() => null) : null;
    if (epoch === this.epoch) this.update({
      status, pack, check, busy: false,
      error: status ? error : "Não foi possível verificar o Java.",
      packError: check ? null : "Não foi possível verificar o pack.",
    });
  }

  private pollGame = async (epoch: number) => {
    try {
      const game = await gameStatus();
      if (epoch === this.gameEpoch) this.update({ game });
    } catch { /* Keep the last known state when temporarily disconnected. */ }
    if (epoch === this.gameEpoch) this.gameTimer = setTimeout(() => void this.pollGame(epoch), 2000);
  };

  stopGame = async () => {
    try { await stopGame(); } catch { this.update({ error: "Não foi possível encerrar o jogo." }); }
  };
  launch = () => this.start("launch");

  checkPack = () => {
    if (this.state.busy || running(this.state.job)) return;
    return this.stop ? this.verify(null) : this.connect();
  };

  revalidate = () => {
    if (!this.state.busy && !running(this.state.job)) return this.connect();
  };

  install = () => this.start("java");
  sync = () => this.start("sync");

  private async start(operation: "java" | "sync" | "launch") {
    const { busy, job: current, status, check } = this.state;
    if (this.state.game?.state === "running" || busy || running(current) || !status?.supported || !this.stop) return;
    if (operation === "launch" && (!this.state.game || !status.managedVersion || check?.state !== "upToDate")) return;
    if (operation === "sync" && (!status.managedVersion || check?.state !== "updateAvailable")) return;
    const epoch = ++this.epoch;
    this.update({ busy: true, job: null, operation, error: null, packError: null });
    try {
      const job = await (operation === "java" ? installJava() : operation === "sync" ? syncModpack() : launchGame());
      if (epoch !== this.epoch) return;
      if (!running(job)) return this.verify(job);
      this.update({ busy: false, job });
      await this.reconcile(epoch);
    } catch {
      if (epoch === this.epoch) {
        await this.reconcile(epoch);
        if (epoch + 1 === this.epoch && !this.state.busy && !this.state.error) {
          this.update(operation === "sync" ? { packError: "Não foi possível iniciar a sincronização." }
            : { error: "Não foi possível iniciar a instalação." });
        }
      }
    }
  }

  cancel = async () => {
    const { busy, job } = this.state;
    if (busy || !job || !["downloading", "verifying"].includes(job.phase)) return;
    clearTimeout(this.timer);
    const epoch = ++this.epoch;
    this.update({ busy: true });
    try {
      await cancelJob(job.jobId);
      if (epoch === this.epoch) await this.reconcile(epoch);
    } catch {
      if (epoch === this.epoch) await this.reconcile(epoch, "Não foi possível cancelar.");
    }
  };
}

export function useRuntime() {
  const [store] = useState(() => new RuntimeStore());
  const state = useSyncExternalStore(store.subscribe, store.snapshot, store.snapshot);
  useEffect(() => {
    if (isTauri()) void store.connect();
    return store.dispose;
  }, [store]);
  return { ...state, install: store.install, launch: store.launch, stopGame: store.stopGame, cancel: store.cancel, revalidate: store.revalidate,
    checkPack: store.checkPack, sync: store.sync };
}
export type Runtime = ReturnType<typeof useRuntime>;
