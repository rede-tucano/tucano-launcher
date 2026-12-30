const integer = new Intl.NumberFormat("pt-BR", { maximumFractionDigits: 0 });
const mb = new Intl.NumberFormat("pt-BR", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const gb = new Intl.NumberFormat("pt-BR", { minimumFractionDigits: 2, maximumFractionDigits: 2 });

export function formatBytes(value: number): string {
  const n = Number.isFinite(value) ? Math.max(0, value) : 0;
  if (n < 1024) return integer.format(n) + " B";
  if (n < 1024 ** 2) return integer.format(n / 1024) + " KB";
  if (n < 1024 ** 3) return mb.format(n / 1024 ** 2) + " MB";
  return gb.format(n / 1024 ** 3) + " GB";
}

export function formatProgress(done: number, total?: number | null, filesDone = 0, filesTotal?: number | null): string {
  if (total != null && Number.isFinite(total) && total > 0) return formatBytes(done) + " / " + formatBytes(total);
  if (filesTotal != null && Number.isFinite(filesTotal) && filesTotal > 0)
    return integer.format(Math.max(0, Number.isFinite(filesDone) ? filesDone : 0)) + " / " + integer.format(filesTotal) + " arq.";
  return formatBytes(done) + " baixado";
}
