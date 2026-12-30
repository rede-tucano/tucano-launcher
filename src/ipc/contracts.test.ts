import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  inventorySchema,
  jobSnapshotSchema,
  manifestSchema,
  profileRequestSchema,
  publicErrorSchema,
  settingsSchema,
  sidemodsSchema,
} from "./contracts";

const documents = {
  manifest: manifestSchema,
  inventory: inventorySchema,
  sidemods: sidemodsSchema,
  settings: settingsSchema,
};

for (const kind of ["valid", "invalid"]) {
  const directory = new URL(`../../contracts/v1/fixtures/${kind}/`, import.meta.url);
  const names = readdirSync(directory);
  describe(`Contratos v1 · ${kind}`, () => {
    for (const [name, schema] of Object.entries(documents)) {
      const examples = names.filter((file) => file.startsWith(`${name}.`) && file.endsWith(".json"));
      if (examples.length === 0) throw new Error(`Faltam fixtures de ${name} em ${kind}.`);
      it.each(examples)("%s", (file) => {
        const input: unknown = JSON.parse(readFileSync(new URL(file, directory), "utf8"));
        const result = schema.safeParse(input);
        expect(result.success).toBe(kind === "valid");
        if (result.success) expect(result.data).toEqual(input);
      });
    }
  });
}

describe("DTOs de IPC", () => {
  const job = { jobId: "job-1", seq: 0, phase: "verifying", bytesDone: 0, filesDone: 0 };
  const error = { code: "FAILED", message: "Falha na verificação.", retryable: true };

  it("aceita atividade sem total e falha com erro público", () => {
    expect(jobSnapshotSchema.parse(job)).toEqual(job);
    const failure = { ...job, phase: "failed", error: { ...error, jobId: job.jobId } };
    expect(jobSnapshotSchema.parse(failure)).toEqual(failure);
  });

  it.each([
    { seq: Number.MAX_SAFE_INTEGER + 1 }, { filesDone: -1 }, { bytesDone: 0.5 },
    { bytesTotal: null }, { phase: "unknown" }, { error: { ...error, cause: "private" } },
  ])("rejeita alteração inválida em atividade (%j)", (invalid) => {
    expect(jobSnapshotSchema.safeParse({ ...job, ...invalid }).success).toBe(false);
  });

  it("rejeita campos extras, tipos inválidos e identificadores livres", () => {
    expect(publicErrorSchema.safeParse({ ...error, retryable: "yes" }).success).toBe(false);
    expect(profileRequestSchema.safeParse({ profileId: "other" }).success).toBe(false);
    expect(profileRequestSchema.safeParse({ profileId: "tucano-cobblemon", url: "" }).success).toBe(false);
  });
});
