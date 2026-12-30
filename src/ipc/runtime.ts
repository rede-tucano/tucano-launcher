import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { z } from "zod";
import { installedModsSchema, jobSnapshotSchema, url } from "./contracts";
import { encodeRequest } from "./request";

const profile = { profileId: "tucano-cobblemon" };
export async function openDiscord() {
  z.null().parse(await invoke<unknown>("open_discord"));
}
export async function openGitbook() {
  z.null().parse(await invoke<unknown>("open_gitbook"));
}
export type InstalledMod = z.infer<typeof installedModsSchema>["items"][number];
export async function listInstalledMods() {
  return installedModsSchema.parse(await invoke<unknown>("list_installed_mods", encodeRequest(profile)));
}
const version = z.string().max(32).regex(/^21(?:\.\d+)*$/).nullable();
const status = z.strictObject({
  managedVersion: version,
  systemVersion: version,
  managedPresent: z.boolean(),
  manifestKeyConfigured: z.boolean(),
  supported: z.boolean(),
}).refine(s => !s.managedVersion || s.managedPresent);

const snapshot = jobSnapshotSchema.extend({
  jobId: z.uuidv4(),
  stage: z.enum(["java", "pack", "minecraft", "launching"]).optional(),
  phase: z.enum(["verifying", "downloading", "committing", "cancelling", "cancelled", "completed", "failed"]),
}).refine(j => j.bytesTotal === undefined || j.bytesDone <= j.bytesTotal);
export type RuntimeStatus = z.infer<typeof status>;
export type RuntimeJob = z.infer<typeof snapshot>;

export async function runtimeStatus() {
  return status.parse(await invoke<unknown>("runtime_status", encodeRequest(profile)));
}
export async function installJava() {
  return snapshot.parse(await invoke<unknown>("install_java21", encodeRequest(profile)));
}
export async function activeJob() {
  return snapshot.nullable().parse(await invoke<unknown>("active_job", encodeRequest(profile)));
}
export async function cancelJob(jobId: string) {
  z.null().parse(await invoke<unknown>("cancel_job", encodeRequest({ ...profile, jobId: z.uuidv4().parse(jobId) })));
}
export function watchJobs(receive: (job: RuntimeJob) => void) {
  return listen<unknown>("job-progress", ({ payload }) => {
    const parsed = snapshot.safeParse(payload);
    if (parsed.success) receive(parsed.data);
  });
}

const counts = { fileCount: z.int().nonnegative(), totalBytes: z.int().nonnegative() };
const sync = z.strictObject({
  cdnBaseUrl: url,
  manifestUrl: url,
  manifestKeyConfigured: z.boolean(),
  inventory: z.strictObject({ version: z.string().min(1).max(128), ...counts }).nullable(),
});
const check = z.strictObject({
  state: z.enum(["manifestKeyUnconfigured", "manifestUnavailable", "manifestSignatureInvalid", "upToDate", "updateAvailable"]),
  ...counts,
}).refine(v => v.state === "updateAvailable" || (v.fileCount === 0 && v.totalBytes === 0));

export type SyncStatus = z.infer<typeof sync>;
export type PackCheck = z.infer<typeof check>;

export async function syncStatus() {
  return sync.parse(await invoke<unknown>("sync_status", encodeRequest(profile)));
}
export async function checkModpack() {
  return check.parse(await invoke<unknown>("check_modpack", encodeRequest(profile)));
}
export async function syncModpack() {
  return snapshot.parse(await invoke<unknown>("sync_modpack", encodeRequest(profile)));
}

export async function launchGame() {
  return snapshot.parse(await invoke<unknown>("launch_game", encodeRequest(profile)));
}
