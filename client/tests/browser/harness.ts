import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";

import { OWN_COMPANY, answerOf } from "./stand-in";

import type { Reader } from "./stand-in";

import type { Browser, BrowserContext, Page, Route } from "playwright-core";

// The harness page (`screens-harness.ts`) built and opened in a real browser: the build written into a scratch
// folder, and a page at a desktop's width or a phone's whose calls to the calendar service the stand-in answers as it
// answers a reader of several companies. Nothing outside the page is reached; every address is answered here, the service's
// event stream by a stream that tells nothing.

const ROOT = new URL("../../", import.meta.url).pathname;
const ORIGIN = "http://page.test";
const RELAY = "/relay/calendar";
const PAGE = `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<script src="/screens-harness.js" defer></script></head><body><div id="page"></div></body></html>`;

const TYPES: Record<string, string> = { ".js": "text/javascript", ".css": "text/css", ".woff2": "font/woff2" };

// A grey square PNG, wide enough that the smallest place a picture is drawn in still reads it at a width of a
// pixel or more; the one the sibling units' unit-picture tests draw.
const PICTURE = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAAAAACPAi4CAAAAKUlEQVR42u3MQREAAAwCIKMb3RD77SAA6VEEAoFAIBAIBAKBQCAQfA8G320AeXC6efoAAAAASUVORK5CYII=", "base64");

export type Width = "desktop" | "console" | "phone" | "narrow";

export const WIDTHS: Width[] = ["desktop", "phone"];

// A desktop's window, the same window with the console's navigation and its right panel open beside the screen, a
// Galaxy S25 held upright, the phone the screens are designed against, and the narrowest phone a screen is laid out
// for, 360 pixels wide.
const CONTEXTS = {
  desktop: { viewport: { width: 1280, height: 800 } },
  console: { viewport: { width: 1280, height: 800 } },
  phone: { viewport: { width: 412, height: 915 }, deviceScaleFactor: 2.625, isMobile: true, hasTouch: true },
  narrow: { viewport: { width: 360, height: 780 }, deviceScaleFactor: 3, isMobile: true, hasTouch: true }
};

// What the console stands beside the screen at each width, in pixels: at the console's, its navigation and its right
// panel, which leave the screen 688 of the window's 1280 (`screens-harness.ts`).
const ASIDES: Partial<Record<Width, { navigation: number; panel: number }>> = { console: { navigation: 256, panel: 336 } };

/** The built page: the folder its files stand in, and the way to take it away. */
export interface Built {
  folder: string;
  remove(): void;
}

/** Builds the harness page into a scratch folder; a failed build throws with what the build said. */
export function buildHarness(): Built {
  const folder = mkdtempSync(join(tmpdir(), "calendar-screens-"));
  const built = Bun.spawnSync(
    ["bun", "x", "vite", "build", "--configLoader", "runner", "--config", "tests/browser/screens-harness.config.ts", "--outDir", folder, "--logLevel", "error"],
    { cwd: ROOT, env: { ...process.env, NODE_ENV: "production", VITE_CONFIG_NATIVE_IGNORE_WARNING: "true" } }
  );

  if (built.exitCode !== 0) {
    rmSync(folder, { recursive: true, force: true });
    throw new Error(`the harness build failed: ${built.stderr.toString()}`);
  }

  return { folder, remove: () => rmSync(folder, { recursive: true, force: true }) };
}

/** A page opened on the harness, and its context to close. */
export interface Opened {
  context: BrowserContext;
  page: Page;
}

/** Who the page is read by, and a wait the companies' answer is held behind until the test lets it go. */
export interface Reading {
  reader?: Reader;
  companiesHeld?: Promise<void>;
}

/** Opens the harness at one width on the address given, the stand-in answering the service as it answers the reader. */
export async function openScreen(browser: Browser, built: Built, width: Width, address: string, reading: Reading = {}): Promise<Opened> {
  const context = await browser.newContext(CONTEXTS[width]);
  const asides = ASIDES[width];

  if (asides) await context.addInitScript((widths) => Object.assign(window, { consoleAsides: widths }), asides);

  const page = await context.newPage();
  const files = new Set(readdirSync(built.folder));

  await page.route(
    (url) => url.origin === ORIGIN,
    async (route: Route) => {
      const url = new URL(route.request().url());
      const path = url.pathname;

      if (path === `${RELAY}/events`) return route.fulfill({ contentType: "text/event-stream", body: "retry: 86400000\n\n" });

      if (path.startsWith(`${RELAY}/`)) {
        if (path === `${RELAY}/organization/companies`) await reading.companiesHeld;

        // A company's picture: the bytes for the company that keeps one, none for any other, as the service
        // answers it.
        const picture = /^\/units\/([^/]+)\/picture$/.exec(path.slice(RELAY.length));

        if (picture !== null) {
          return decodeURIComponent(picture[1]!) === OWN_COMPANY
            ? route.fulfill({ status: 200, contentType: "image/png", body: PICTURE })
            : route.fulfill({ status: 404, contentType: "application/json", body: JSON.stringify({ code: "not-found", error: "Not found." }) });
        }

        const answer = answerOf(route.request().method(), path.slice(RELAY.length), url.searchParams, reading.reader);

        return route.fulfill({ status: answer.status, contentType: "application/json", body: JSON.stringify(answer.body) });
      }

      const file = path.slice(1);

      if (files.has(file)) return route.fulfill({ contentType: TYPES[extname(file)] ?? "application/octet-stream", body: readFileSync(join(built.folder, file)) });
      if (path.startsWith("/calendar")) return route.fulfill({ contentType: "text/html; charset=utf-8", body: PAGE });

      return route.fulfill({ status: 404, body: "" });
    }
  );

  await page.goto(`${ORIGIN}${address}`);
  await page.locator("[data-console-frame]").waitFor();

  return { context, page };
}
