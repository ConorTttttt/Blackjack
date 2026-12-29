import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

export default defineConfig({
  plugins: [svelte()],
  // Relative base so the built assets work when Kangaroo serves them from the
  // webhapp root.
  base: "./",
  server: { port: 5188, strictPort: true },
  build: { target: "es2022", emptyOutDir: true },
});
