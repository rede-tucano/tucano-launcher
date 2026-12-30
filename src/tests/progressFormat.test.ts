import { describe, expect, it } from "vitest";
import { formatBytes, formatProgress } from "../progressFormat";
import { readFileSync } from "node:fs";

describe("formatação do progresso", () => {
  it("mantém as camadas de texto sem caixa opaca", () => {
    const styles = readFileSync("src/Home.css", "utf8");
    for (const selector of [".job-data", ".job-text", ".job-text-filled"]) {
      const blocks = styles.split(selector + " {").slice(1);
      expect(blocks.length).toBeGreaterThan(0);
      for (const block of blocks) expect(block.split("}")[0]).not.toMatch(/background|box-shadow|border:/);
    }
  });
  it("usa unidades legíveis e trata números inválidos", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(100)).toBe("100 B");
    expect(formatBytes(480 * 1024)).toBe("480 KB");
    expect(formatBytes(48.2 * 1024 ** 2)).toBe("48,2 MB");
    expect(formatBytes(1.15 * 1024 ** 3)).toBe("1,15 GB");
    expect(formatBytes(Number.NaN)).toBe("0 B");
    expect(formatBytes(Infinity)).toBe("0 B");
  });
  it("trata total ausente sem mostrar zero dividido por zero", () => {
    expect(formatProgress(0, 0)).toBe("0 B baixado");
    expect(formatProgress(1024)).toBe("1 KB baixado");
    expect(formatProgress(0, undefined, 1240, 3890)).toBe("1.240 / 3.890 arq.");
  });
});
