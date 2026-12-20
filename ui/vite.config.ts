import { defineConfig } from "vite";
import { standaloneContracts } from "./build/standalone-contracts";

export default defineConfig({
  plugins: [standaloneContracts()],
  server: {
    host: "127.0.0.1",
  },
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.startsWith("\0virtual:filterlight-")) {
            return id.slice("\0virtual:filterlight-".length);
          }
        },
      },
    },
    license: { fileName: "THIRD-PARTY-NOTICES.md" },
  },
});
