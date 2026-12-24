import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import path from "node:path";

// The dev server proxies the rqbit API so the app can be developed against a
// real session (kubectl port-forward deploy/rqbit 3030:3030). RQBIT_URL and
// RQBIT_AUTH (user:pass) override the target and inject Basic auth.
const target = process.env.RQBIT_URL ?? "http://127.0.0.1:3030";
const auth = process.env.RQBIT_AUTH;

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": path.resolve(__dirname, "./src") } },
  build: { outDir: "dist", emptyOutDir: true },
  server: {
    port: 3033,
    proxy: {
      "/api": {
        target,
        changeOrigin: true,
        rewrite: (p) => p.replace(/^\/api/, ""),
        configure: (proxy) => {
          if (!auth) return;
          const header = "Basic " + Buffer.from(auth).toString("base64");
          proxy.on("proxyReq", (proxyReq) => {
            proxyReq.setHeader("Authorization", header);
          });
        },
      },
    },
  },
});
