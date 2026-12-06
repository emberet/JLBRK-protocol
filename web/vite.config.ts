import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// The Rust API serves the built app (one origin). In dev, proxy the API and
// WebSocket to a local `jlbrk-api --demo --fast`: port 8787 by default, or
// JLBRK_API (e.g. http://127.0.0.1:8790) to keep clear of a server on 8787.
const api = process.env.JLBRK_API ?? "http://127.0.0.1:8787";
const ws = api.replace(/^http/, "ws");

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    port: 5173,
    proxy: {
      "/api": api,
      "/reports": api,
      // The downloaded character pool (tools/fetch-avatars.py).
      "/models/pool": api,
      "/ws": { target: ws, ws: true },
    },
  },
  build: { outDir: "dist", sourcemap: false, chunkSizeWarningLimit: 1500 },
});
