# The calendar tool

The calendar acts for the person this session serves. Event entries take `realm` (required): `mine`, that person's
own calendars, or `organization`, the calendars of their company. Resources and bookings are that company's. Write
times as local datetimes `YYYY-MM-DDTHH:mm:ss`; `occurrence` is one occurrence of a repeating event or booking, by
its local start. `repeat` is `none`, `daily`, `weekly`, `monthly` or `yearly`. Each answer has text lines and the
same data as JSON.

## Entries

| Entry | Arguments | Answer |
|---|---|---|
| `calendar_list` | `realm` (required) | `{items, more}`, each calendar `id`, `name`, `color`, `hidden` |
| `calendar_events` | `realm` (required); `start` and `end` together (at most 92 days apart), or `n` (default: 10) for the next events from now | `{items, more}`, each event; a repeating event gives one item per occurrence, its `occurrence` set |
| `calendar_show` | `realm`, `id` (required) | the event |
| `calendar_add` | `realm`, `title`, `start` (required); `end` (default: an hour after `start`, or the whole day with `allDay`), `calendarId` (default: the realm's first), `description`, `allDay`, `alarm`, `repeat` | the event |
| `calendar_change` | `realm`, `id` (required); `occurrence`; any of `calendarId`, `title`, `description`, `start`, `end`, `allDay`, `alarm`, `repeat` | the event |
| `calendar_cancel` | `realm`, `id` (required); `occurrence` | `{cancelled: true}` |
| `calendar_resources` | `kind` | `{items, more}`, each resource `id`, `name`, `kind`, `place`, `seats`, `approval`, `keepers` |
| `calendar_free_resources` | `start` (required); `end` (default: an hour after `start`), `seats` (default: 1), `repeat` (default: `none`), `kind` | `{items, more}`, resources, fewest seats first |
| `calendar_book` | `resourceId`, `title`, `start` (required); `end` (default: an hour after `start`, or the whole day with `allDay`), `allDay`, `repeat` | the booking: `id`, `resourceId`, `title`, `start`, `end`, `allDay`, `repeat`, `state` (`booked` or `requested`) |
| `calendar_cancel_booking` | `bookingId` (required); `occurrence` | `{cancelled: true}` |
| `calendar_outlook_day` | `date` (`YYYY-MM-DD`; default: today on the person's PC) | `date`, `zone`, `road` (`outlook` or `graph`), `node`, `items` |

An event is `id`, `calendarId`, `title`, `description`, `start`, `end`, `allDay`, `alarm`, `repeat`, `occurrence`.

Notes:
- `alarm`: `none`, or minutes before the start as a string: `"0"`, `"5"`, `"15"`, `"30"`, `"60"`, `"1440"`. At that
  moment the calendar tells this room's supervisor. Default: `none`.
- The calendar holds appointments with people. What you yourself promise to do or say at a time is a memory with a
  `schedule` in your brain, not an event: the brain's tool says how, and a schedule can stand before or after an
  event by the anchor `{"unit": "calendar", "key": "event:<event id>"}`.
- `calendar_change` with `occurrence` changes only that occurrence, which becomes an event of its own.
- `calendar_book` on a resource with `approval` true answers `state: "requested"`: its keepers are told, and the
  person is told their answer.
- `calendar_outlook_day` reads the person's own Outlook on their own PC (the running Outlook, else Microsoft
  Graph). Each item is `title`, `start`, `end`, `allDay`, `organizer`, `attendees` (a count), `room`, and
  `titleParts` (`levels` of a work code the title opens on, `group`, `task`). The body is never read.

## Examples

```
bmo use bmo/calendar_events --json '{"realm": "mine", "start": "<YYYY-MM-DD>T00:00:00", "end": "<YYYY-MM-DD>T00:00:00"}'
bmo use bmo/calendar_events --json '{"realm": "organization", "n": 3}'
bmo use bmo/calendar_add --json '{"realm": "mine", "title": "<title>", "start": "<YYYY-MM-DD>T15:00:00", "alarm": "60"}'
bmo use bmo/calendar_cancel --json '{"realm": "mine", "id": "<event id>", "occurrence": "<its occurrence>"}'
bmo use bmo/calendar_free_resources --json '{"start": "<YYYY-MM-DD>T10:00:00", "end": "<YYYY-MM-DD>T11:00:00", "seats": 8}'
bmo use bmo/calendar_book --json '{"resourceId": "<resource id>", "title": "<title>", "start": "<YYYY-MM-DD>T10:00:00", "end": "<YYYY-MM-DD>T11:00:00"}'
bmo use bmo/calendar_outlook_day --json '{"date": "<YYYY-MM-DD>"}'
```

## Refusals

An answer with `isError: true` is a refusal; its text says why, a service refusal ending with its code in
parentheses. A refusal of what the person may not do also says who may do it, after `Who may:`, and the step to
take instead, after `Next:`, as the service's `whoMay` and `next` carry them; take that step or tell the person
who may.

| Refusal | What to do |
|---|---|
| `realm is mine or organization` / `id names the event` / `... is the ... local start` | Pass the argument the text names. |
| `a span names both start and end` | Pass both, or neither with `n`. |
| `start is no local datetime ...` / `bad-request` | Write times as `YYYY-MM-DDTHH:mm:ss`; titles on one line. |
| `end-before-start` | Pass an `end` after `start`. |
| `span-too-long` | Ask for 92 days or fewer. |
| `not-an-occurrence` | Take `occurrence` from a `calendar_events` item of that event. |
| `unknown-calendar` / `the realm holds no calendar` | Take `calendarId` from `calendar_list`. |
| `unknown-resource` / `not-found` | List again and use an id it gives. |
| `overlap` | Another booking holds the span; the text names it. Pick another time or use `calendar_free_resources`. |
| `not-a-writer` / `not-a-keeper` / `forbidden` | The person may not write there; tell them who may, and take the step the text names. |
| `no-account` / `no-company` | The session has no person or company to act for; tell the person. |
| `no-node` / `no-road` | The person's PC or Outlook cannot be read; tell them why the text says. |
| `upstream-failed` / `not-ready` / could not be reached | A service is down or starting; tell the person and stop. |
