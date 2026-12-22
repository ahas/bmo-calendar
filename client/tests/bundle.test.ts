import { describe, expect, test } from "bun:test";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

import { PACKS, keysOf, word } from "./words";

// The bundle as a console finds it: the words every key the screens ask for, in every locale, under the
// bundle's namespace. The manifest is the service's, read through bmo-ui's
// own reading by the service's tests.

const root = new URL("..", import.meta.url).pathname;

function files(folder: string): string[] {
  return readdirSync(folder).flatMap((name) => {
    const path = join(folder, name);

    return statSync(path).isDirectory() ? files(path) : [path];
  });
}

const sources = [...files(join(root, "app")), ...files(join(root, "shared")), ...files(join(root, "console"))].filter((path) => /\.(ts|vue)$/.test(path));

describe("the words", () => {
  test("every locale holds the same keys, all under the bundle's namespace", () => {
    const shipped = readdirSync(join(root, "i18n")).filter((name) => name.endsWith(".json")).map((name) => name.replace(/\.json$/, "")).sort();

    expect(shipped).toEqual(Object.keys(PACKS).sort());

    for (const [locale, pack] of Object.entries(PACKS)) expect([locale, keysOf(pack).sort()]).toEqual([locale, keysOf(PACKS.ko).sort()]);

    expect(keysOf(PACKS.ko).every((key) => key.startsWith("calendar."))).toBe(true);
  });

  test("every locale keeps the marks its words are filled at", () => {
    const marks = (text: string | undefined) => [...(text ?? "").matchAll(/\{(\w+)\}/g)].map((match) => match[1]).sort();

    for (const [locale, pack] of Object.entries(PACKS)) {
      for (const key of keysOf(PACKS.en)) expect([locale, key, marks(word(pack, key))]).toEqual([locale, key, marks(word(PACKS.en, key))]);
    }
  });

  test("every key the screens ask for is held", () => {
    const asked = new Set(sources.flatMap((path) => [...readFileSync(path, "utf8").matchAll(/["'`](calendar\.(?:label|action|aria|placeholder|status|message|error|notice)\.[a-z_.]+)["'`]/g)].map((match) => match[1]!)));

    expect(asked.size).toBeGreaterThan(40);

    for (const key of asked) expect([key, word(PACKS.ko, key)]).toEqual([key, expect.any(String)]);
  });
});
