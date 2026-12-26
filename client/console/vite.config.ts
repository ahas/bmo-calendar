import { join } from "node:path";
import { fileURLToPath } from "node:url";

import tailwindcss from "@tailwindcss/vite";
import vue from "@vitejs/plugin-vue";
import { consoleBundle } from "bmo-ui/bundle/console-bundle.js";
import { layerComponent, libraryComponent, readWords, wordsAsset } from "bmo-ui/bundle/console-parts.js";
import AutoImport from "unplugin-auto-import/vite";
import Components from "unplugin-vue-components/vite";
import { defineConfig } from "vite";

// The served bundle's build, on bmo-ui's bundle build (bmo-ui's `docs/console-bundles.md`, "The layer a
// bundle is built on"): the pages' routes as one browser module, the utility classes they use as one
// stylesheet, the language pack as one words object and the layer the bundle is built on, all written into
// `dist/`, which the service answers under its manifest. The libraries a console shares stay imports of the
// package's own path, as bmo-ui's plugin leaves them. The same sources are typechecked as a Nuxt project, so
// what a Nuxt build supplies without an import is imported here.

const root = fileURLToPath(new URL("..", import.meta.url));

const WORDS = readWords(join(root, "i18n"));

export default defineConfig({
  root,
  resolve: { alias: { "#build": join(root, ".nuxt") } },
  plugins: [
    consoleBundle({ name: "calendar", words: WORDS }),
    AutoImport({
      imports: [
        "vue",
        { "nuxt/app": ["navigateTo", "useAppConfig", "useFetch", "useHead", "useRoute", "useRouter", "useRuntimeConfig"] },
        { [join(root, "console/page-meta.ts")]: ["definePageMeta"] }
      ],
      dts: false
    }),
    Components({ dirs: [join(root, "app/components")], resolvers: [libraryComponent, layerComponent], dts: false }),
    vue(),
    tailwindcss(),
    wordsAsset(WORDS)
  ],
  build: {
    outDir: join(root, "dist"),
    emptyOutDir: true,
    lib: { entry: join(root, "console/routes.ts"), formats: ["es"], fileName: () => "bundle.js", cssFileName: "bundle" }
  }
});
