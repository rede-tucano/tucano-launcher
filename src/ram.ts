export function ramRisk(ramGiB: number, usableMiB: number, availableMiB: number) {
  const usable = usableMiB / 1024;
  return {
    danger: usable > 0 && (ramGiB >= Math.floor(usable) - 1 || ramGiB >= usable * 0.85),
    aboveFree: ramGiB > availableMiB / 1024,
  };
}

export function ramRecommendation(usableMiB: number): string {
  const usable = usableMiB / 1024;
  if (usable <= 6) return "3–4 GB";
  if (usable <= 10) return "4 GB";
  if (usable <= 18) return "6 GB";
  return "6–8 GB";
}
