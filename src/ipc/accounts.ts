import { encodeRequest } from "./request";
import { invoke } from "@tauri-apps/api/core";
import { z } from "zod";
import { accountsSchema, deviceLoginSchema, sessionStatusSchema } from "./contracts";

const progress = z.strictObject({ status: z.enum(["pending", "completed", "cancelled"]) });
const refreshed = z.strictObject({ status: sessionStatusSchema });

export async function listAccounts() {
  return accountsSchema.parse(await invoke<unknown>("list_accounts"));
}
export async function saveOffline(revision: number, nick: string, id?: string) {
  return accountsSchema.parse(await invoke<unknown>("save_offline_account", encodeRequest({ revision, nick, ...(id ? { id } : {}) })));
}
export async function changeAccount(action: "select" | "remove", revision: number, id: string) {
  return accountsSchema.parse(await invoke<unknown>(action + "_account", encodeRequest({ revision, id })));
}
export async function refreshAccount(id: string) {
  return refreshed.parse(await invoke<unknown>("refresh_account", encodeRequest({ id })));
}
export async function startLogin() {
  return deviceLoginSchema.parse(await invoke<unknown>("start_microsoft_login"));
}
export async function loginStatus(flowId: string) {
  return progress.parse(await invoke<unknown>("microsoft_login_status", encodeRequest({ flowId })));
}
export async function loginAction(action: "open" | "cancel", flowId: string) {
  z.null().parse(await invoke<unknown>(action + "_microsoft_login", encodeRequest({ flowId })));
}
