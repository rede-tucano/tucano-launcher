import { encodeRequest } from "./request";
import { invoke } from "@tauri-apps/api/core";
import { z } from "zod";

const uint = z.int().nonnegative();
export const memorySchema = z.strictObject({
  totalGiB: uint, availableGiB: uint, minGiB: uint.positive(), maxGiB: uint,
  ramGiB: uint.positive(), revision: uint, headsEnabled: z.boolean(),
  usableMiB: uint.optional(), availableMiB: uint.optional(),
  cdnBaseUrl: z.url({ protocol: /^https$/ }).refine(value => {
    const url = new URL(value);
    return !url.username && !url.password && !/[?#]/.test(value) && value.endsWith("/");
  }).optional(),
}).refine(m => {
  const usable = m.usableMiB ?? m.totalGiB * 1024;
  return (m.availableMiB ?? m.availableGiB * 1024) <= usable &&
    m.availableGiB <= Math.floor(usable / 1024) &&
    m.maxGiB <= m.totalGiB &&
    m.maxGiB <= (usable < 2048 ? Math.floor(usable / 1024) : Math.round(usable / 1024));
});

export async function clearCache() {
  z.null().parse(await invoke<unknown>("clear_cache", {}));
}

export async function deleteAllLocalData() {
  z.null().parse(await invoke<unknown>("delete_all_local_data", encodeRequest({ confirmed: true })));
}

const publicUuid = z.uuidv4();
export const serverSchema = z.discriminatedUnion("kind", [
  z.strictObject({ kind: z.literal("unconfigured") }),
  z.strictObject({ kind: z.literal("unavailable"), reason: z.enum(["timeout", "offline", "protocol", "configuration"]) }),
  z.strictObject({
    kind: z.literal("online"), online: uint.nullable(), max: uint.nullable(), pingMs: uint.nullable(),
    players: z.array(z.strictObject({
      name: z.string().regex(/^[a-zA-Z0-9_]{1,16}$/),
      uuid: publicUuid.nullable().catch(null),
    })).max(50),
    sample: z.enum(["hidden", "partial", "complete"]),
  }),
]);

export type Memory = z.infer<typeof memorySchema>;
export type Server = z.infer<typeof serverSchema>;
export type Change = { ramGiB: number } | { headsEnabled: boolean };

export async function readMemory() {
  return memorySchema.parse(await invoke<unknown>("memory_limits"));
}

export async function savePreference(revision: number, change: Change) {
  const command = "ramGiB" in change ? "set_memory" : "set_heads_enabled";
  return memorySchema.parse(await invoke<unknown>(command, encodeRequest({ revision, ...change })));
}

export async function readServer(): Promise<Server> {
  try {
    return serverSchema.parse(await invoke<unknown>("server_status"));
  } catch {
    return { kind: "unavailable", reason: "protocol" };
  }
}

export const headSize = 32;
export async function readHead(uuid: string | null): Promise<Uint8ClampedArray<ArrayBuffer> | null> {
  if (!z.union([publicUuid, z.uuid({ version: "v3" })]).safeParse(uuid).success) return null;
  try {
    const bytes = await invoke<unknown>("player_head", encodeRequest({ uuid }));
    if (!Array.isArray(bytes) || bytes.length !== headSize * headSize * 4 ||
      !bytes.every((v: unknown) => typeof v === "number" && Number.isInteger(v) && v >= 0 && v <= 255)) return null;
    return new Uint8ClampedArray(bytes);
  } catch {
    return null;
  }
}
