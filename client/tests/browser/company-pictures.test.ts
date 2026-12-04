import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync } from "node:fs";

import { chromium } from "playwright-core";

import en from "../../i18n/en.json";
import { buildHarness, openScreen } from "./harness";
import { DAY, OTHER_COMPANY, OWN_COMPANY, PICTURE_MOMENT } from "./stand-in";

import type { Browser, Locator, Page } from "playwright-core";
import type { Built, Width } from "./harness";

// A company's picture wherever the bundle's screens show or choose companies (`docs/design.md`, 「The console」):
// the calendar screen's company rows and the booking screen's company list each lead a row with the company's
// picture where it keeps one and with the organization's mark where it keeps none. A picture-keeping company and
// picture-less ones stand together in every place, read at a wide width and a narrow one.

const ready = (() => {
  try {
    return existsSync(chromium.executablePath());
  } catch {
    return false;
  }
})();

// How long the harness is given to build and the browser to start, and a test to run.
const HOOK_MS = 300_000;
const TEST_MS = 120_000;
// How long a screen is given to draw what it reads.
const DRAWS_MS = 30_000;

// The wide width and the narrowest phone the screens are laid out for.
const WIDTHS: Width[] = ["desktop", "narrow"];

const words = en.calendar;

let built: Built;
let browser: Browser;

beforeAll(async () => {
  if (!ready) return;

  built = buildHarness();
  browser = await chromium.launch({ ignoreDefaultArgs: ["--hide-scrollbars"] });
}, HOOK_MS);

afterAll(async () => {
  await browser?.close();
  built?.remove();
}, HOOK_MS);

const button = (page: Page, name: string): Locator => page.getByRole("button", { name, exact: true });

/** The picture a row leads with: drawn from the company's own address and loaded whole, named by the company.
 *  The layer's face carries its mark on the picture itself, as UAvatar binds the attributes to its image. */
async function drawsPicture(row: Locator): Promise<void> {
  const face = row.locator("img[data-company-face]").first();

  await face.waitFor({ timeout: DRAWS_MS });
  // An image just put in can read as complete before its file is decoded, so the check waits on its decoding; a
  // file that cannot be drawn is let through to the check below, which names it.
  await face.evaluate((img: HTMLImageElement) => img.decode().catch(() => undefined));

  expect(
    await face.evaluate((img: HTMLImageElement) => {
      const address = new URL(img.currentSrc || img.src, location.href);

      return { drawn: img.naturalWidth > 0, from: address.pathname, moment: address.searchParams.get("v"), alt: img.alt };
    })
  ).toEqual({
    drawn: true,
    from: expect.stringContaining(`/units/${OWN_COMPANY}/picture`),
    moment: PICTURE_MOMENT,
    alt: "Hanbit"
  });
}

/** The mark a row leads with where its company keeps no picture: the face's own mark, drawn in its place, and no
 *  picture. That the mark is the organization's own is the lead's to say (`tests/company-face.test.ts`). */
async function drawsMark(row: Locator): Promise<void> {
  await row.locator("[data-company-face-mark]").first().waitFor({ timeout: DRAWS_MS });
  expect(await row.locator("img").count()).toBe(0);
}

// A company's row in the calendar screen's list, by its value.
const companyRow = (scope: Page | Locator, value: string): Locator => scope.locator(`[data-company-row="${value}"]`);
// A company's row in the booking screen's list, by its value.
const choiceRow = (scope: Page | Locator, value: string): Locator => scope.locator(`[data-choice-sidebar-row="${value}"]`);

/** The calendars' list the company rows stand in: the page itself at a wide width, the calendars' sheet at a narrow one. */
async function calendarsList(page: Page, width: Width): Promise<Locator> {
  if (width === "desktop") {
    await companyRow(page, OWN_COMPANY).first().waitFor({ timeout: DRAWS_MS });

    return page;
  }

  await button(page, words.action.calendars).click();
  const sheet = page.getByRole("dialog");

  await sheet.waitFor();
  await companyRow(sheet, OWN_COMPANY).first().waitFor({ timeout: DRAWS_MS });

  return sheet;
}

/** The booking screen's company list: beside the body at a wide width, in the drawer opened from its button at a narrow one. */
async function companiesList(page: Page, width: Width): Promise<Locator> {
  if (width === "desktop") {
    const list = page.locator("[data-choice-sidebar-list]");

    await choiceRow(list, OWN_COMPANY).first().waitFor({ timeout: DRAWS_MS });

    return list;
  }

  const opener = page.locator("[data-choice-sidebar-open]");

  await opener.waitFor({ timeout: DRAWS_MS });
  await opener.click();
  const drawer = page.getByRole("dialog", { name: words.label.organizations });

  await drawer.locator("[data-choice-sidebar-list]").waitFor({ timeout: DRAWS_MS });
  await choiceRow(drawer, OWN_COMPANY).first().waitFor({ timeout: DRAWS_MS });

  return drawer.locator("[data-choice-sidebar-list]");
}

describe.each(WIDTHS)("a company's picture at a %s's width", (width) => {
  test.skipIf(!ready)(
    "the calendar screen's company rows lead each company with its picture or the organization's mark",
    async () => {
      const { context, page } = await openScreen(browser, built, width, `/calendar/week/${DAY}`);

      try {
        const list = await calendarsList(page, width);

        // The own company keeps a picture: its row leads with it, drawn from the company's own address.
        await drawsPicture(companyRow(list, OWN_COMPANY).first());
        // The other company and the platform's own keep none: their rows lead with the organization's mark.
        await drawsMark(companyRow(list, OTHER_COMPANY).first());
        await drawsMark(companyRow(list, "platform").first());
      } finally {
        await context.close();
      }
    },
    TEST_MS
  );

  test.skipIf(!ready)(
    "the booking screen's company list leads each company with its picture or the organization's mark, and its search still narrows the rows",
    async () => {
      const { context, page } = await openScreen(browser, built, width, `/calendar/bookings?date=${DAY}`);

      try {
        const list = await companiesList(page, width);

        await drawsPicture(choiceRow(list, OWN_COMPANY).first());
        await drawsMark(choiceRow(list, OTHER_COMPANY).first());
        await drawsMark(choiceRow(list, "platform").first());

        // The list's own search is the rows' narrowing, the picture drawn with the row it belongs to.
        await list.locator("[data-choice-sidebar-search]").fill("Nuri");
        await choiceRow(list, OWN_COMPANY).first().waitFor({ state: "detached" });
        await drawsMark(choiceRow(list, OTHER_COMPANY).first());
      } finally {
        await context.close();
      }
    },
    TEST_MS
  );
});