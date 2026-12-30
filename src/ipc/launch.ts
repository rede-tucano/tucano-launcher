import { invoke } from "@tauri-apps/api/core";
import { z } from "zod";
import { encodeRequest } from "./request";

const profile = { profileId: "tucano-cobblemon" };
export const launchPrefsSchema = z.strictObject({
  onLaunch: z.enum(["stay", "minimize", "close"]),
  jvmPreset: z.enum(["standard", "cobblemonOptimized"]),
  resolution: z.enum(["default", "1280x720", "1920x1080", "fullscreen"]),
  quickPlay: z.boolean(),
});
export type LaunchPrefs = z.infer<typeof launchPrefsSchema>;
const gameSchema = z.strictObject({
  state: z.enum(["idle", "running", "crashed"]), pid: z.int().positive().nullable(),
  crash: z.strictObject({ cause: z.enum(["ram", "mod", "java", "graphics", "other"]),
    message: z.string().max(4096), report: z.string().max(140000) }).nullable(),
});
export type GameStatus = z.infer<typeof gameSchema>;
export async function gameStatus() { return gameSchema.parse(await invoke<unknown>("game_status", encodeRequest(profile))); }
export async function stopGame() { z.null().parse(await invoke<unknown>("stop_game", encodeRequest(profile))); }
export async function openInstanceFolder(folder: "instance" | "mods" | "logs" | "crashReports") {
  z.null().parse(await invoke<unknown>("open_instance_folder", encodeRequest({ ...profile, folder })));
}
export async function getLaunchPrefs() { return launchPrefsSchema.parse(await invoke<unknown>("launch_prefs_get", encodeRequest(profile))); }
export async function setLaunchPrefs(prefs: LaunchPrefs) {
  return launchPrefsSchema.parse(await invoke<unknown>("launch_prefs_set", encodeRequest({ ...profile, ...launchPrefsSchema.parse(prefs) })));
}
export async function checkUpdate() {
  return z.strictObject({ version: z.string().min(1).max(128), available: z.string().max(128).nullable() }).parse(await invoke<unknown>("check_update"));
}
export async function installUpdate() { z.null().parse(await invoke<unknown>("install_update")); }
