import { addDays, addMinutes, differenceInMinutes } from "date-fns";

import { toDate, toDateTime } from "./dates";

import type { CalendarDate, Time } from "@internationalized/date";

// The period a form's date and time fields name, for an event and a booking alike.

interface PeriodFields {
  allDay: boolean;
  startDate?: CalendarDate;
  startTime?: Time;
  endDate?: CalendarDate;
  endTime?: Time;
}

/** The period as it is saved: an all-day one ends at the midnight after its last day. */
export function span(data: PeriodFields): { start: Date; end: Date } | null {
  if (!data.startDate || !data.endDate) return null;

  if (data.allDay) return { start: toDate(data.startDate), end: addDays(toDate(data.endDate), 1) };

  if (!data.startTime || !data.endTime) return null;

  return { start: toDateTime(data.startDate, data.startTime), end: toDateTime(data.endDate, data.endTime) };
}

// The moments the fields name, their times read even while the period is all day, so turning the mark on
// or off moves neither.
export function startOf(data: PeriodFields): Date | null {
  return data.startDate ? (data.startTime ? toDateTime(data.startDate, data.startTime) : toDate(data.startDate)) : null;
}

export function endOf(data: PeriodFields): Date | null {
  return data.endDate ? (data.endTime ? toDateTime(data.endDate, data.endTime) : toDate(data.endDate)) : null;
}

/** A period's end once its start is moved: it lasts as long as it did, so moving the start moves it. */
export function movedEnd(before: { start: Date; end: Date }, start: Date): Date {
  return addMinutes(start, differenceInMinutes(before.end, before.start));
}
