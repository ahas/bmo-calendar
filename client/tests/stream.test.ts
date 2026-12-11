import { expect, test } from "bun:test";

import { readStreamEvent } from "../app/domain/stream";

// An event of the service's stream as the screen reads it: its kind is the one the service sent it under, its data
// an object, and one that is neither is an Error naming the service, the kind and the last event id.

function message(type: string, data: string, lastEventId = "41") {
  return { type, data, lastEventId };
}

test("an event reads as its kind and its data object", () => {
  const body = JSON.stringify({ id: 41, kind: "event.changed", data: { realm: "mine", company: null, eventId: "e1", occurrence: null } });

  expect(readStreamEvent("calendar", message("event.changed", body))).toEqual({ kind: "event.changed", data: { realm: "mine", company: null, eventId: "e1", occurrence: null } });
});

test("the kind is the one the event was sent under, whatever the body says", () => {
  const body = JSON.stringify({ kind: "source.changed", data: { sourceId: "s1" } });

  expect(readStreamEvent("calendar", message("resource.changed", body)).kind).toBe("resource.changed");
});

test("an event that does not read is an Error naming the service, its kind and its last event id", () => {
  const bodies = ["not json", JSON.stringify({ id: 1 }), JSON.stringify({ data: null }), JSON.stringify({ data: [] }), JSON.stringify({ data: "e1" }), "null"];

  for (const body of bodies) {
    expect(() => readStreamEvent("calendar", message("event.changed", body, "41"))).toThrow(
      "the calendar stream sent an event that does not read: kind event.changed, lastEventId 41"
    );
  }

  expect(() => readStreamEvent("calendar", message("message", "{}", "7"))).toThrow("kind message, lastEventId 7");
});
