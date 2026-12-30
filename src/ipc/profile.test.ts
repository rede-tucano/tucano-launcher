import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { readProfileSnapshot } from "./profile";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const snapshot = {
  profileId: "tucano-cobblemon",
  minecraft: "test",
  loader: { id: "fabric-loader", version: "test" },
  cobblemon: "test",
  revision: 0,
  activeJobs: [],
};

it("solicita somente o perfil conhecido e valida a resposta", async () => {
  vi.mocked(invoke).mockResolvedValueOnce(snapshot);
  await expect(readProfileSnapshot()).resolves.toEqual({ status: "ready", snapshot });
  expect(invoke).toHaveBeenCalledWith("profile_snapshot", { request: { profileId: snapshot.profileId } });
});

it("preserva o erro público válido", async () => {
  const error = { code: "PROFILE_NOT_FOUND", message: "Perfil ausente.", retryable: false };
  vi.mocked(invoke).mockRejectedValueOnce(error);
  await expect(readProfileSnapshot()).resolves.toEqual({ status: "error", error });
});

it("omite respostas e erros fora do contrato", async () => {
  vi.mocked(invoke)
    .mockResolvedValueOnce({ ...snapshot, loader: { ...snapshot.loader, token: "private" } })
    .mockRejectedValueOnce(new Error("private"));
  for (let attempt = 0; attempt < 2; attempt++) {
    const result = await readProfileSnapshot();
    expect(result).toMatchObject({ status: "error", error: { code: "PROFILE_UNAVAILABLE" } });
    expect(JSON.stringify(result)).not.toContain("private");
  }
});
