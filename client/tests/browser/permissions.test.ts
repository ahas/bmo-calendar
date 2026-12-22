import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync } from "node:fs";

import { chromium } from "playwright-core";

import en from "../../i18n/en.json";
import { buildHarness, openScreen } from "./harness";
import { DAY, OTHER_COMPANY } from "./stand-in";

import type { Browser, Page } from "playwright-core";
import type { Built } from "./harness";

// What a reader of several companies may not do in another company (`docs/design.md`, 「The console」), its calendar
// screen drawn by a real browser over the harness page, the stand-in answering the service: no calendar offered to
// add or set, no calendar or source to hide, and an event's form holding every field and offering no save and no
// delete. Skipped where the browser build is not on the machine.

function browserReady(): boolean {
  try {
    return existsSync(chromium.executablePath());
  } catch {
    return false;
  }
}

const ready = browserReady();

// How long the harness is given to build and the browser to start, and a test to run.
const HOOK_MS = 300_000;
const TEST_MS = 120_000;

const words = en.calendar;
// The console's word the form's save is drawn in (`screens-harness.ts`).
const SAVE = "Save";

let built: Built;
let browser: Browser;

beforeAll(async () => {
  if (!ready) return;

  built = buildHarness();
  browser = await chromium.launch();
}, HOOK_MS);

afterAll(async () => {
  await browser?.close();
  built?.remove();
}, HOOK_MS);

/** Opens the week the stand-in's events stand in on the other company, once the screen reads it as read-only. */
async function openOther() {
  const opened = await openScreen(browser, built, `/calendar/week/${DAY}?company=${OTHER_COMPANY}`);
  const { page } = opened;

  await page.getByRole("img", { name: words.label.read_only, exact: true }).waitFor();
  await page.getByText("Project schedules").first().waitFor();

  return opened;
}

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const checkbox = (page: Page, name: string) => page.getByRole("checkbox", { name, exact: true });

describe("another company's calendar screen", () => {
  test.skipIf(!ready)(
    "offers no calendar to add or set, and none of its calendars or sources to hide",
    async () => {
      const { context, page } = await openOther();

      try {
        // Only the reader's own realm offers a calendar to add and its calendar to set.
        expect(await button(page, words.action.add_calendar).count()).toBe(1);
        expect(await button(page, words.aria.settings_named.replace("{name}", "Personal")).count()).toBe(1);
        expect(await button(page, words.aria.settings_named.replace("{name}", "Nuri company")).count()).toBe(0);

        expect(await checkbox(page, "Nuri company").isDisabled()).toBe(true);
        expect(await checkbox(page, "Project schedules").isDisabled()).toBe(true);
        expect(await checkbox(page, "Personal").isDisabled()).toBe(false);
      } finally {
        await context.close();
      }
    },
    TEST_MS
  );

  test.skipIf(!ready)(
    "opens an event's form with every field held, no save and no delete",
    async () => {
      const { context, page } = await openOther();

      try {
        await page.locator("[data-event]", { hasText: "Nuri weekly meeting" }).first().click();

        const form = page.locator("form");

        await form.waitFor();
        expect(await form.locator("textarea").inputValue()).toBe("Third floor room");

        const open = await form.evaluate((node) =>
          [...node.querySelectorAll("input, textarea, button, [role=spinbutton]")]
            .filter((control) => !((control as HTMLInputElement).disabled || control.getAttribute("aria-disabled") === "true" || control.hasAttribute("data-disabled")))
            .map((control) => control.outerHTML.slice(0, 80))
        );

        expect(open).toEqual([]);
        expect(await form.getByRole("button", { name: SAVE, exact: true }).count()).toBe(0);
        expect(await form.getByRole("button", { name: words.action.delete, exact: true }).count()).toBe(0);
      } finally {
        await context.close();
      }
    },
    TEST_MS
  );
});
