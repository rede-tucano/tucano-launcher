import { invoke } from "@tauri-apps/api/core";
import {
  profileRequestSchema,
  profileSnapshotSchema,
  publicErrorSchema,
  type ProfileSnapshot,
  type PublicError,
} from "./contracts";

export type ProfileResult =
  | { status: "ready"; snapshot: ProfileSnapshot }
  | { status: "error"; error: PublicError };

export async function readProfileSnapshot(): Promise<ProfileResult> {
  const request = profileRequestSchema.parse({ profileId: "tucano-cobblemon" });
  try {
    const data = await invoke<unknown>("profile_snapshot", { request });
    const result = profileSnapshotSchema.safeParse(data);
    if (result.success) return { status: "ready", snapshot: result.data };
  } catch (reason: unknown) {
    const result = publicErrorSchema.safeParse(reason);
    if (result.success) return { status: "error", error: result.data };
  }
  return {
    status: "error",
    error: {
      code: "PROFILE_UNAVAILABLE",
      message: "Não foi possível ler o perfil local.",
      retryable: true,
    },
  };
}
