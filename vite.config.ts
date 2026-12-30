import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  root: "src",
  publicDir: false,
  plugins: [react(), tailwindcss()],
  server: {
    host: "127.0.0.1",
    port: 1420,
    strictPort: true,
    fs: {
      allow: ["./src", "./node_modules"].map((dir) =>
        fileURLToPath(new URL(dir, import.meta.url)),
      ),
    },
  },
  build: { sourcemap: false, outDir: "../dist/launcher", emptyOutDir: true },
});
