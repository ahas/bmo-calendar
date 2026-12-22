import type { Calendar, CalendarEventRow, Company, Realm, Source } from "../../shared/types";

// The calendar service as the harness page's relay answers a reader the account service's relations give two
// companies (`docs/api.md`, 「Companies」, 「Calendars」 and 「Events」): the reader's own, which it writes in, and another,
// which it reads alone, its organization realm holding a calendar, one event in the week the tests open and a source
// another unit pushes schedules under (「Sources and schedules」). The reader's own realm holds one calendar. Every other
// read answers an empty list, and a write is refused.

/** The week the tests open, and the day in it the event stands on. */
export const DAY = "2026-11-18";

const OWN_COMPANY = "10";
export const OTHER_COMPANY = "20";

const COMPANIES: Company[] = [
  { id: OWN_COMPANY, name: "Hanbit", own: true, writes: true, manages: true },
  { id: OTHER_COMPANY, name: "Nuri", own: false, writes: false, manages: false }
];

function calendar(realm: Realm, company: string | null, id: string, name: string, color: Calendar["color"]): Calendar {
  return { id, realm, company, name, color, writers: realm === "mine" ? null : "creator", tell: realm === "mine" ? null : "creator", hidden: false, creator: "1", createdAt: 1 };
}

/** What one realm holds. */
interface Held {
  calendars: Calendar[];
  events?: CalendarEventRow[];
  sources?: Source[];
}

const MEETING: CalendarEventRow = {
  id: "event-other",
  realm: "organization",
  company: OTHER_COMPANY,
  calendarId: "company-other",
  title: "Nuri weekly meeting",
  description: "Third floor room",
  start: `${DAY}T10:00:00`,
  end: `${DAY}T11:00:00`,
  allDay: false,
  alarm: "none",
  repeat: "none",
  creator: "1",
  createdAt: 1,
  changedAt: 1,
  told: null,
  occurrence: null
};

const MINE: Held = { calendars: [calendar("mine", null, "personal", "Personal", "primary")] };

const ORGANIZATION: Record<string, Held> = {
  [OTHER_COMPANY]: {
    calendars: [calendar("organization", OTHER_COMPANY, "company-other", "Nuri company", "success")],
    events: [MEETING],
    sources: [{ id: "source-projects", name: "Project schedules", color: "warning", hidden: false, createdAt: 1 }]
  }
};

export interface Answer {
  status: number;
  body: unknown;
}

const items = (list: unknown[]): Answer => ({ status: 200, body: { items: list, more: false } });

/** The answer the stand-in gives a call: what it holds for a read, a refusal for any write. */
export function answerOf(method: string, path: string, query: URLSearchParams): Answer {
  if (method !== "GET") return { status: 403, body: { code: "forbidden", error: "The stand-in takes no write." } };
  if (path === "/organization/companies") return items(COMPANIES);

  const [realm, kind] = path.split("/").filter(Boolean) as [Realm, string];
  const held = realm === "mine" ? MINE : ORGANIZATION[query.get("company") ?? OWN_COMPANY];

  if (kind === "calendars") return items(held?.calendars ?? []);
  if (kind === "sources") return items(held?.sources ?? []);
  if (kind === "events") return items((held?.events ?? []).filter((row) => row.start < query.get("end")! && row.end > query.get("start")!));

  return items([]);
}
