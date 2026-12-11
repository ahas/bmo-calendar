// The screen check (README.md, 「Screen check」): the bundle's screens as a Nuxt app over the preview service,
// the client as a layer and its relay calls proxied to the service with the console's credential and one
// reader's account key, as the console relays them.
const reader = { key: process.env.PREVIEW_KEY ?? "2" };
const service = process.env.PREVIEW_SERVICE;

if (!service) throw new Error("PREVIEW_SERVICE is not set: it names the address the preview service answers at, which the screens' relay calls are proxied to");

export default defineNuxtConfig({
  extends: [".."],
  compatibilityDate: "2025-09-01",
  devtools: { enabled: false },
  ssr: false,
  appConfig: { bmoUi: { relayBase: "/relay" } },
  // The dev server's cache under the client's own packages, never at the repository's root.
  vite: { cacheDir: "../node_modules/.cache/vite-preview" },
  nitro: {
    devProxy: {
      "/relay/calendar": {
        target: service,
        changeOrigin: true,
        headers: { Authorization: "Bearer console-token", "Owner-Key": reader.key }
      }
    }
  }
});
