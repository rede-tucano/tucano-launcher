import { readdirSync, readFileSync } from "node:fs";
import { manifestSchema } from "../../src/ipc/contracts";
import Ajv from "ajv";
import addFormats from "ajv-formats";
import { describe, expect, it } from "vitest";

const ajv = addFormats(new Ajv({ strict: true, allErrors: true }));
const read = (path: string): unknown =>
  JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));

const validators = new Map(
  readdirSync(new URL("./schemas/", import.meta.url)).map((filename) => {
    const schema = read(`./schemas/${filename}`);
    if (!schema || typeof schema !== "object") throw new Error(filename);
    return [filename.replace(/\.schema\.json$/, ""), ajv.compile(schema)];
  }),
);

it("limita o manifesto e rejeita aliases Windows no schema e no cliente", () => {
  const input = manifestSchema.parse(read("./fixtures/valid/manifest.valid.json"));
  const first = input.files[0];
  if (!first) throw new Error("fixture sem arquivo");
  const validate = validators.get("manifest");
  if (!validate) throw new Error("schema ausente");
  for (const change of [
    { version: "a".repeat(129) },
    { files: Array.from({ length: 10001 }, () => first) },
    ...["CON.jar", "nul.json", "CoM8", "a.", "a ", "x:y", "a\u2028", "a\u0085", "a".repeat(1025)]
      .map((part) => ({ files: [{ ...first, path: "mods/" + part + "/file" }] })),
  ]) {
    const candidate = { ...input, ...change };
    expect(validate(candidate)).toBe(false);
    expect(manifestSchema.safeParse(candidate).success).toBe(false);
  }
});

for (const group of ["valid", "invalid"]) {
  describe(`JSON Schema v1 / ${group}`, () => {
    const path = `./fixtures/${group}/`;
    const files = readdirSync(new URL(path, import.meta.url));
    it("cobre os cinco documentos", () => {
      expect(validators.size).toBe(5);
      expect(new Set(files.map((file) => file.split(".")[0]))).toEqual(
        new Set(validators.keys()),
      );
    });
    it.each(files)("%s", (filename) => {
      const validate = validators.get(filename.split(".")[0] ?? "");
      if (!validate) throw new Error(filename);
      const accepted = validate(read(path + filename));
      expect(accepted, ajv.errorsText(validate.errors)).toBe(group === "valid");
    });
  });
}
