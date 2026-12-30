import { spawnSync } from "node:child_process";
import { homedir, tmpdir } from "node:os";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const prefixes = [
  [homedir(), "/home/build"],
  [tmpdir(), "/tmp"],
  [process.env.RUSTUP_HOME, "/rustup"],
  [process.env.CARGO_HOME, "/cargo"],
  [resolve(root), "/launcher"],
];
const remap = prefixes.flatMap(([path, replacement]) =>
  path ? [...new Set([path, path.replaceAll("\\", "/")])].map(
    prefix => "--remap-path-prefix=" + prefix + "=" + replacement
  ) : []
);
const flags = process.env.CARGO_ENCODED_RUSTFLAGS?.split("\x1f")
  ?? process.env.RUSTFLAGS?.split(/\s+/).filter(Boolean) ?? [];
const cli = resolve(root, "node_modules/@tauri-apps/cli/tauri.js");
const args = [cli, "build", "--ci", "--bundles", "nsis"];
if (process.argv.includes("--local")) {
  args.push("--no-sign", "--config", JSON.stringify({ bundle: { createUpdaterArtifacts: false } }));
}
const result = spawnSync(process.execPath, args, {
  cwd: root,
  stdio: "inherit",
  env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: [...flags, ...remap].join("\x1f") },
});
process.exitCode = result.status ?? 1;
