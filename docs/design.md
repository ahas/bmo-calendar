# bmo-calendar

The calendar unit keeps the platform's dated events — appointments, deadlines, anything with a day and a
time — and tells the supervisor when one is due. It is a view and an alarm over the brain: **the brain is
the master and the calendar is the subordinate** (the owner's words: 「캘린더는 비모의 브레인 API를 사용한다.
주가 브레인. 종이 캘린더」). Every calendar and every event is a memory in the brain service; the calendar
unit keeps no truth of its own, only what can be rebuilt from the brain: a cache of what it last read and
the marks of which alarms it has already told.

## Two realms, kept apart

The owner's words: 「일정은 조직 공유가 가능했으면 함」 and 「내 일정과 조직 일정의 분리 필요」. The company is
the unit of isolation (`STRUCTURE.md`, 「Accounts, companies and units」): nothing of one company is read
from another.

- **Mine (`mine`):** each console account's own calendars. Only that account reads and writes them; its
  alarms reach that person.
- **Organization (`organization`):** one for each company: its calendars, the schedules received for it,
  its resources and their bookings. Who reads and writes it is the relation store's to say (「Who reaches
  what」); who may write a calendar and who is told are settings of each calendar (by default its owner and
  the event's creator write; the creator is told).
- **A reader's company** is the company of the unit the account service places the account in
  (`GET /users/{user}/unit`), asked at every call that reaches the organization realm, so a person moved
  to another company reads the new one at once. An account standing in no company reads no company's
  realm and writes none.
- **The platform's own organization realm** holds what belongs to no company: the sources, the schedules
  received with no company, and what the move into companies found no company for (「The move into
  companies」). It belongs to no company and no person: those the relation store gives `viewer` on it read
  it, and nobody writes in it.
- **A call naming no account owns nothing.** The service token with no account reads no realm's rows and
  writes in none; a read of a realm the caller does not own makes nothing in it — no brain, no first
  calendar, no mark.

## Who reaches what

Every decision of who reads, writes, governs or keeps something in a company is a check of the account
service's relation store (`POST /relations/check`, `/relations/checks`); the calendar keeps no rule of its
own, no role and no list of people. Three things are structure, not a check: an account's own realm is the
account its key names; the platform's own realm is an archive of what belongs to no one, written by nobody;
and a console call is taken for the account its owner key names, with no role read. Its objects are `calendar/company:<company>`, `calendar/calendar:<company>/<id>`,
`calendar/event:<company>/<id>`, `calendar/resource:<company>/<id>` and `calendar/booking:<company>/<id>`.

- **What the calendar writes.** A company's realm is owned by its unit (`unit:<company> owner`), written
  before its first check, so every person of the company reads and writes it and the heads above govern it.
  A calendar, event or booking is owned by the account that made it; a calendar's `writers` is a
  relation of the company's unit on it (`everyone` → `editor`, `creator` → `member`, `owner` → none); a
  resource's keepers hold `editor` on it.
- **What it asks.** Reading a realm is `viewer`, writing in it `editor`, governing it (making an
  organization calendar, keeping resources) `admin`. Setting or retiring a calendar is `owner` or `admin` on
  it; adding an event is `editor` or `member` on its calendar, changing one `editor` on the calendar or
  `owner` on the event; deciding a booking is `editor` on its resource, changing one `owner` on it or
  `editor` on its resource. Removing an account or a company is the service token's, a unit's whose key the
  calendar's design gives the removals, or `admin` on `platform:root`'s. The store gives `admin` to the platform's administrators and to the heads of the units
  above an owner; the calendar asks nothing about them.
- **Unanswered is refused.** A check the store does not answer refuses the call (`access-unchecked`).
- **Once at start** every calendar, event, resource and booking standing in the brain has its relations
  written, recorded once as the memory `migration:relations` in the platform brain with how many were
  written, how many named an account or unit that no longer stands and how many named no owner, a company
  whose id is not a unit's among them; each of the last two is logged and left ownerless.

The realms are kinds of brain in the brain service, never one, each with `agentKey = calendar`: an
account's realm is the brain keyed `accountKey = account:<Owner-Key>`; a company's organization realm the
brain keyed `accountKey = company:<company id>`, the company's unit id as the account service names it; the
platform's own the brain keyed `accountKey = organization`. The calendar unit makes a brain the first time a
realm is written, and lets it go whole when the account or the company is deleted for good
(`docs/api.md`, 「Removing an account or a company」). A screen shows both realms on one grid and tells them apart by colour and a mark; a tool
call names the realm it reads or writes.

## The move into companies

An organization calendar or event standing in the platform's own brain belongs in the brain of a company;
the service moves every such one once, at start, before it answers as ready.

```mermaid
flowchart TD
  S[Start: every brain read] --> R{The platform brain holds the move's record?}
  R -->|yes| D[Ready]
  R -->|no| E[Each live event: its creator's company asked]
  E --> W[Written in that company's brain, its told marks with it, then done in the platform brain]
  W --> C[Each calendar written in its creator's company and in every company one of its events moved to]
  C --> X[A calendar nothing of which stays behind: done in the platform brain]
  X --> M[The record written] --> D
```

- **Where each goes.** An event goes to the company of its creator; a calendar to the company of its
  creator and to every company one of its events went to, with the same id, name, colour, `writers`,
  `tell` and hidden marks, so every event stands under its calendar. A calendar leaves the platform brain
  once none of its events stays there.
- **What stays.** An event or a calendar whose creator stands in no company, or whose creator is empty,
  stays in the platform's own realm. The received schedules are not
  moved: each unit's next whole set places its schedules in their companies (「Received schedules」).
- **Nothing is lost or told twice.** A moved memory is a first version in the company's brain carrying
  every label and the `validFrom` it had, then the platform's is moved to `done` naming the company it
  went to. The told marks of a moved event are copied to its new brain before the old one closes, so a
  moved alarm is not told again.
- **Once, and recorded in the brain.** The record is a memory of type `migration` in the platform brain, key
  `migration:company-realms`, its labels how many events and calendars moved and how many stayed; the platform
  brain is made for it where none stands, so what the platform's own realm comes to hold later is never moved.
  A start that finds it moves nothing. An account service that does not answer leaves the service not ready,
  and the move is tried again two seconds later from where it stopped: whatever moved is no longer live in the
  platform brain.

## What a calendar and an event are in the brain

- **A calendar** is a memory of type `calendar`: `key` `calendar:<id>`, `text` its name, labels `color`
  (one of the console's six: `primary`, `secondary`, `info`, `success`, `warning`, `error`), `realm`,
  `writers` (organization only: `owner`, `creator` or `everyone`; `administrator` read as `owner`), `tell` (organization only:
  `creator`, `everyone` or `nobody`), `hidden` (the accounts that hid it from their grid, their Owner-Keys
  joined by commas, empty where none did), `creator` (the account that made it) and `createdAt` (epoch ms,
  the moment its first version was written).
- **An event** is a memory of type `event`: `key` `event:<id>`, `text` its title followed, after a blank
  line, by its description; `validFrom` its start (epoch ms); labels `calendar` (the calendar's id),
  `start` and `end` (local ISO `YYYY-MM-DDTHH:mm:ss`, the shape the console's template uses), `allDay`
  (`true`/`false`), `alarm` (`none`, or minutes before the start: `0`, `5`, `15`, `30`, `60`, `1440`),
  `repeat` (`none`, `daily`, `weekly`, `monthly`, `yearly`), `creator` (the account's Owner-Key), `realm`,
  `createdAt` (epoch ms, the moment its first version was written) and `skip` (the occurrences of a repeating
  event that no longer stand in it, each its local start, joined by commas, empty where none: one cancelled,
  or one changed on its own and so made an event of its own).
- **A source** is a memory of type `source` in the platform's own brain, since a source is a unit's and no
  company's: `key` `source:<id>`, `text` its name, labels `color` (one of the six), `realm`
  (`organization`), `hiddenOrganization` and `hiddenMine` (the accounts that hid its schedules in that
  realm, their Owner-Keys joined by commas, empty where none did) and `createdAt`.
- **A schedule** is a memory of type `schedule` in the brain of the company it names, else in the
  platform's own: `key` `schedule:<source id>:<item id>`, `text` its title, `validFrom` its start; labels
  `source`, `item`, `start`, `end` and `allDay` (as an event's), `link`, `assignee` (an account's
  Owner-Key, empty where none), `realm` (`organization`) and `createdAt`. A removed schedule is moved to
  `done`.
- **A resource** is a memory of type `resource` in its company's brain: `key` `resource:<id>`, `text` its
  name; labels `kind` (the word the company groups it under, such as a meeting room or a reception room),
  `place` (where it stands, in the company's own words), `seats` (a whole number), `approval`
  (`true`/`false`: whether a booking of it waits for a keeper), `keepers` (the accounts that keep it, their
  Owner-Keys joined by commas), `creator` and `createdAt`.
- **A booking** is a memory of type `booking` in its company's brain: `key` `booking:<id>`, `text` its
  title, `validFrom` its start; labels `resource` (the resource's id), `start`, `end`, `allDay`, `repeat`
  and `skip` (as an event's), `booker` (the account's Owner-Key), `state` (`requested`, `booked` or
  `refused`), `decidedBy` and `decidedAt` (the keeper who approved or refused it and when, empty while none
  did), `reason` (the keeper's words with a refusal, empty otherwise), `requestedAt` (when it last came to
  stand requested, empty where it never did) and `createdAt`. A refused booking stands until its booker is
  told, and is then moved to `done`; a cancelled one is moved to `done` with the reason.
- **A row is read as it stands.** A label a row must hold (a calendar's `color`, `creator` and, in the
  organization realm, `writers` and `tell`; a source's `color`; an event's `calendar`, `start`, `end`,
  `creator`, `alarm` and `repeat`; a resource's `seats` and `creator`; a booking's `resource`, `start`,
  `end`, `booker`, `repeat` and `state`; every `createdAt`) that is missing or
  holds a word or number it does not read fails the call that reads it, naming the row and the label; a
  `decidedAt` or `requestedAt` is empty or a moment. Nothing is read as a made-up word or as zero, and the
  alarm beat names an event it cannot read and goes on to the next.
- **Local times** are the wall clock of the time zone the calendar unit's host keeps; `validFrom` is the
  start read in that zone. A daily or weekly event repeats on the same wall-clock time; a monthly or yearly
  one on the same day of the month, skipping a month that has no such day.
- A change is a new version of the memory (`POST /memories/{id}/versions`); a cancellation moves the
  memory to `done` with the reason; nothing is deleted. The calendar reads the brain by `type`, the realm
  and `order=validFrom`, pages through, and keeps what it read in its cache, which the brain's event
  stream (`memory.written`, `memory.moved`) refreshes.

## Received schedules

The owner's words: the calendar shows everything the platform's other units hold as schedules and plans,
and knows nothing of those units; they use the calendar's API.

```mermaid
flowchart TD
  U[A unit with dated items] -->|writes, deletes, sends its whole set| A[Calendar API under its source]
  A --> P[Platform brain: the source]
  A -->|names a company| B[That company's brain: the schedule]
  A -->|names none| N[Platform brain: the schedule]
  B --> O[The company's organization realm: every schedule of it but the private ones]
  B --> M[Mine realm: the schedules assigned to the account, of its own company]
  N --> X[Its viewers alone]
```

- **A source is data.** A unit pushes its dated items under a source id of its own choosing, each item by
  its own id, with a title, a start and an end, a link to where the item is opened, an assignee where it
  has one and the company it belongs to. The calendar holds no list of units and no branch for any of
  them: every source is read, written and shown the same way, and a new unit needs nothing of the
  calendar's but the API.
- **Kept once.** A schedule is kept once, in the brain of the company it names; the brain is its master here
  as for every event. The unit stays the master of the item itself, and the calendar never writes back. A
  schedule written again naming another company leaves the old company's brain for the new one's.
- **Where it stands.** A schedule stands in its company's organization realm. One whose assignee is an
  account of that company also stands in that account's own realm, read from the same memory rather than
  copied into the account's brain, so the realms' brains stay apart.
- **Private, the assignee's alone.** A unit may send a schedule as private, naming its assignee and its
  company: it is kept in that company's brain as any schedule is, but stands in the assignee's own realm alone,
  left out of the company's organization realm, so none of the company's readers see it, and a change of it
  is announced to its assignee alone.
- **No company, no company's reader.** A schedule sent with no company stands in the platform's own realm
  alone: no company reads it and no account's own realm shows it, until its unit sends it again naming its
  company.
- **Read-only.** A schedule is changed only by its unit: the screen never moves, stretches, edits or
  cancels one, and a schedule is never told as an alarm.

## Resources and bookings

A company books what it shares by the hour or the day: meeting rooms, reception rooms and the like, by day,
week or month, all day or repeating, some of them only once a keeper approves.

- **A resource is the company's.** It has a name, a kind, a place, its seats, whether a booking of it needs
  approval, and its keepers, accounts of the company. Those who govern the company make, change and retire
  resources; retiring one cancels its standing bookings with it.
- **A booking is an event on a resource:** a title, a start, an end, all day or not, a repeat as an event
  repeats with its skipped occurrences, and its booker. Anyone of the company books, in that company alone;
  the booker and a keeper of the resource change or cancel it, a whole booking or one occurrence of a
  repeating one, which is then a booking of its own as an occurrence of an event is.
- **Never two at once.** Two standing bookings of one resource never overlap: a requested or booked one
  holds its span, a refused one holds none, and a span ends where the next may begin. A write that would
  meet a standing booking is refused, naming the booking it meets. Every write that can make an overlap,
  made by a route or by the tool, runs in this unit under one writer, which checks the cache and writes the
  brain before the next write is checked, so two bookings made at once never both stand. A repeating
  booking is checked occurrence by occurrence over 28 years from the later of the two starts, the span in
  which the weekdays and the days of every month come round again, so a pair that would ever meet meets
  within it.
- **Approval.** On a resource that needs approval a booking made or moved by anyone but a keeper stands
  `requested`; a keeper approves it, and it stands `booked`, or refuses it with a reason. A booking on any
  other resource, or made by a keeper, stands `booked` at once. A change of a booked booking's span, repeat
  or resource by anyone but a keeper makes it `requested` again; a change of its title alone does not.
- **Who is told.** The keepers of the resource are told of a booking that comes to stand requested; the
  booker is told of the approval or the refusal. Each is told as an alarm is told (「Alarms」), once, the
  told mark kept in the store, a telling the receiver does not take tried again at the next beat; a
  refused booking is moved to `done` once its booker has been told. A booking keeps the supervisor whose
  tool session booked it for the booker, and the decision is told in that supervisor's voice as an alarm is
  told in the voice of the one that set its event; a booking made from a screen names none. A booker's
  change through a supervisor makes the booking that supervisor's; a keeper's change or decision, or a
  change from a screen, keeps it. A request is told in the keepers' rooms by their default supervisors.
- **On the calendar's grid.** A booking stands in its booker's own realm as an event of the booker, read
  from the same memory rather than copied into the account's brain, marked with its resource; it is
  opened in the booking's form, never in an event's.

## Alarms

An event with an alarm is told once, at the moment its alarm comes (start less the minutes). The calendar
unit beats once a minute and reads the due alarms from its cache; the moment it tells one it keeps the mark
`told:<event id>:<occurrence>` (per realm) so a restart tells nothing twice, and a late beat tells what came
due while it was down, once each, naming how late. Beside the marks the store keeps the moment of the last
beat, which is how far back a beat looks; an event written after its alarm's moment and before its start is
told at the next beat. The telling is the receiver's instruction route: an order for the
supervisor in each recipient's own private room, the lowest numbered of the rooms the receiver lists for the
account whose record names it that account's private room. An account with no private room is told nowhere,
and that is logged; no other room or person is told in its place.

The instruction names the supervisor whose tool session set the event, its `setBy`, as its `agentName`, so the
supervisor that took the request tells it in its own voice; an event set from a screen names none, and the
room's default supervisor tells it. A supervisor's change of an event makes it that supervisor's; a change from
a screen keeps the one that set it.

The order opens on the marker `CALENDAR ALARM.` and carries the alarm's data alone — the event, its start,
its calendar and realm, how late it is and whom it is for — never an instruction; how a quiet instruction is
answered stands in the receiving session's own rules, so the supervisor says it in its own words
(「비모가 알려준다」). A repeating event's next occurrence is told when its moment comes; a cancelled event's
pending alarm is told no more. An organization calendar that tells everyone tells the accounts the relation store gives `owner` on its
company's realm, the people of the company; one in the platform's own realm tells nobody.

## The tool

The chat supervisors and the owner's tools reach the calendar through the tool host, namespace `bmo`,
capability `room.tools`: list the events of a span, show one, add, change, cancel, and list the calendars,
each naming its realm; list the company's resources, find a free one for a span and a number of seats,
book one and cancel a booking. A supervisor sets an alarm when its person asks to be reminded of an
appointment, and books a room when its person asks for one. A holder of the tool acts for its own account
alone, which is the account the receiver names for the supervisor holding the session, so a supervisor of a
person's account reads and writes that person's own realm and books as that person. A supervisor with no
account of its own reads and writes nothing: the call is refused, and no other account is put in its place,
the owner's among them. The organization realm and the bookings of a call are that account's company's. The
same tool reads one day of the person's own Outlook calendar (「A person's Outlook day」).

## A person's Outlook day

A person's work calendar is the Outlook calendar of their company's Microsoft 365, which no unit here reads as
a company. Each person's own is read on that person's own PC, in the session they signed in to there, for that
person's own BMO alone: no company-wide application, no central reader, and nothing asked of the company's IT.

```mermaid
flowchart TD
  T[The tool, for the session's holder] --> S[Calendar service: the holder's account]
  S --> N{The node chosen for Outlook, else the account's own}
  N -->|none| X[Refused: no node of its own]
  N --> R[One read on the node, through the node service's runs]
  R --> O{Classic Outlook running there?}
  O -->|yes| C[Its calendar read over COM, attached to the running Outlook]
  O -->|no, or out of reach| G[The person's page token, then Microsoft Graph]
  C --> A[The day's events, their titles read]
  G --> A
```

- **Whose day.** The account the session's holder acts for, as for the tool's `mine` realm (「The tool」): a
  call reads no other person's day, and names no account of its own.
- **Whose node.** Outlook is a node service, declared to the account service as the calendar starts under the key
  `outlook`, with the probe that asks a node whether classic Outlook is registered there (bmo-web's
  `docs/accounts.md`, 「Node services」). A person chooses the node Outlook is read on among their own nodes in
  their messenger settings, the same per-service choice a messenger account's node is. Every account reads on the
  node it chose, the deployment's own account as any other; where it chose none, on the node agency records as
  its `own` machine. The node its runs are placed on by default plays no part. An account with neither is
  refused, and no other node is tried.
- **A node several accounts co-own** is read for an account only where that account chose it for Outlook. The
  Outlook signed in on a common machine is another person's until the account itself names the node; the node
  service judges again, on every run, that the account is among the node's owners.
- **Whom the node and the page token are asked for.** The account itself, the deployment's own account included.
- **Only through the node service's runs.** The read is one PowerShell command run on the node as the calendar
  (the node service's `docs/api.md`, 「Runs」), under its key, which the node service judges by its relations, or
  as a caller with a token of its own, which the node's `callers` must name; either way the node service itself
  refuses a node whose owners do not hold the account. The command takes its day through its environment, never through its text.
- **The first road: the running Outlook.** Where the classic Outlook process runs on the node, the command attaches
  to it over COM, in the person's interactive session the node's shell runs in, and reads the default calendar's
  items of the day, their repeats unfolded. Where no Outlook process runs, COM is not touched, since asking COM
  for an Outlook that is not running starts one and so changes the PC. An Outlook that runs but cannot be attached
  to counts as not running.
- **The second road: Graph with the person's page token.** Where the first road does not stand, the service
  asks the optional page-token service, where the settings name one, for the account's token with a scope that
  reads calendars (`POST /page-tokens`, `docs/api.md`, 「Calls the calendar makes」), and reads the day's calendar
  view from Microsoft Graph with it, in the PC's own time zone. The token is the person's own session's, held for
  that one read, written nowhere and sent to nothing but Graph. Where no page-token service is named, or it lends
  no token, the day is left unread, saying why.
- **The day** is a date of the PC's own wall clock, today there where the call names none; the command answers
  the PC's time zone and the day's bounds in it, so both roads read the same span. An event that meets the day
  stands in it; a cancelled meeting does not.
- **What is read is a reference, never content:** of each event its title, its start and end on the PC's wall
  clock, whether it takes the whole day, its organizer's name, how many attendees it has (the required and
  optional ones, the organizer and the rooms aside) and its room, the location it names. Its body, its
  attachments and the attendees' names are not read. The answer goes to the session that asked and is kept
  nowhere here.
- **A title is read as the work-code form,** where it is written in it: a work code of seven digits and a letter,
  its first digit, the next three pairs and the letter its levels one to five, then up to two more levels each
  after an underscore, then a group in square brackets, then the task's words. A title not in that form is a task
  whole, with no levels and no group. The levels and the group are a hint of the work and the part an event
  belongs to; the task is the sentence a person wrote.

## The console

The console screen follows the Nuxt UI calendar template (day, week, month and year views, drag to move
and resize, a popover to edit, a quick natural-language entry, colour-coded calendars with visibility), stood as a console bundle under the sidebar entry 캘린더 (bmo-ui's console plugin contract;
`docs/api.md`, 「Console」). The sidebar lists 내 일정 and 조직 일정 calendars apart; one grid shows both.
What a month cell shows beside an event's title goes by the cell's own width, not the screen's, so a narrow cell
keeps its room for the titles wherever the grid stands: there an event's time, its calendar's dot, its realm's
mark and its received or booking mark give way and its padding narrows, the first of a month is named by its
number alone, and the count of the events that do not fit is written short (`+3`). The sidebar beside the grid is
narrow enough that at a desktop's width with the console's navigation and its right panel open a day column still
holds a title of four syllables. A title too long for its cell gives way at its end, named whole to a reader who
does not see it. The sidebar holds the calendars, the companies and the
layers alone, its last row reached by scrolling; a day is picked from the title in the toolbar, at every width, so
no calendar of days stands in the sidebar.

The 조직 일정 are the reader's company's. A reader the relation store lets read more than one company chooses among
them, 조직 목록, the reader's own named as its own. On the calendar screen they stand in the sidebar itself,
under the 조직 일정 heading and searched as it is typed: each company a row choosing it, the calendars and sources of
the one chosen standing under its row. Each company's row in either list leads with the company's picture where
it keeps one, and with the organization's mark at the same size where it keeps none (`docs/api.md`,
「Companies」). The grid so shares the width with the one sidebar, and at a desktop's width
with the console's navigation and its right panel open its day columns keep room for their words. On a phone they
stand in the calendars' sheet, which a choice closes. The booking screen, which has no side region of its own,
stands beside a list of the same companies (bmo-ui's `ChoiceSidebar`, its components document, 「Choosing from a
side list」): under the screen's toolbar, which keeps the whole width, the list stands beside the rest of the
screen behind a splitter, searched as it is typed, and the row heading each of its views, the weekdays, the days
or the hours, stands as tall as the list's head (its `--bmo-list-head`), so the line under it runs on from the
line under the list's head; the calendar screen's views, with no list's head beside them, keep their own height.
On a phone the rest of the booking screen fills it and the list opens as a bottom drawer from a button at its head
carrying the company chosen. The company chosen is the address's `company` (`?company=<id>`), kept as either
screen moves through its views, days and parts and from one screen to the other, so a choice is a step of the
history and a kept link opens the same company; an address naming none, or one the reader does not read, reads its
own company. The grid, the layers and the bookings read the company chosen. A reader of one company is shown no
company. Until the companies are read they stand as their skeleton: rows under the 조직 일정 heading on
the calendar screen, and on the booking screen the list beside the rest of the screen on a wide one and the
skeleton of the button on a phone, so the rest of the screen stands at its final width from the first frame; they
are laid aside once the read finds one company or answers nothing. With a company chosen the reader does not
write in, its 조직 일정 are read-only, its row marked so by a lock at its trailing edge, named 읽기 전용 in its tooltip, as a list marks a
state by a compact icon: its calendars are neither added, set nor hidden, nor its sources hidden, its events are
neither drawn, moved nor changed, an event's form shows it with no save and no delete, and a new event goes into
the reader's own calendars alone. Nobody writes in the platform's own.

Booking stands on its own screen in the same bundle, 예약, reached from the calendar screen's sidebar and
back again. Its way back leaves the screen at once, to the calendar address it was entered from with the company
chosen on it, however many parts, views and days were chosen on the screen since; the browser's own back still
steps through them:

- **The resources by day, week and month.** One kind of resource at a time, chosen at the top, its resources
  grouped by place. The day is a row for each resource across the hours, wide enough per hour that an hour's
  booking names its title, scrolled sideways where the hours outrun the screen. The week is a row for each
  resource across its seven days, each day's cell listing that day's bookings by start, each with its time and
  title. The month is a grid of days, each naming how many bookings each resource holds; on a phone, where a
  day's cell has no room for names, how many it holds in all.
- **Booking by press or drag.** In the day view a press on a free span of a resource's row, or a drag across
  one, opens the booking form on that span; in the week view a press on a day's cell opens it on that day's
  first free hour: its title, its start and end, all day, its repeat, and the resource with its seats and
  whether it waits for approval. A span that meets a standing booking is not offered; a refusal of the write
  names the booking it met, by the title the service's refusal gives. On a phone a held finger stands for the
  press, as on the grid. A booking is made in the reader's own company alone: with another company chosen, the
  reader reads its bookings and is offered no span to book.
- **My bookings.** The reader's own bookings standing from today over the coming year, one row each, by its
  next occurrence: a repeating booking stands once, naming how it repeats and its next date, so its
  occurrences never bury the rest. Each row carries its resource, its state and the way to change or cancel it
  whole; one occurrence is changed or cancelled where it stands on the day or week view or the calendar's
  grid. The year is the reach of the list: the service answers at most 92 days a read, so the screen reads the
  year as four spans, and a booking further ahead is listed once it comes within the year.
- **Requests.** For a keeper, the bookings waiting on the resources they keep, oldest first, each with its
  booker, its span and its resource, approved with one press or refused with a reason.
- **Resources.** Those who govern the company make, change and retire its resources from the same screen, the screen's one create button adding a resource while this part is shown,
  choosing the keepers among the company's people through the console's people directory. With another
  company chosen that the reader does not govern, it reads its resources and is offered no change to them.

Received schedules stand on the same grid as layers, one for each source in each realm:

- **Layers.** Under each realm's calendars the sidebar lists every source as a layer, by its name and
  colour, marked as received; each is shown or hidden for the reader's account alone, in that realm
  alone, a mark spinning beside it while the change is sent. The 조직 일정 layer of a source carries all
  its schedules but the private ones, the 내 일정 layer those assigned to the reader.
- **One row each.** Where an item stands in both shown layers, the grid draws it once, as the reader's own.
- **Drawn as an event, read-only.** A schedule is drawn as an event is, in its source's colour with its
  realm's mark and a mark that it is received; it is never dragged, stretched or opened in a form, and a
  held finger opens none of the calendar's menus on it.
- **Its detail.** A press, or Enter on it, opens its detail where an event's form would stand, beside it or
  on a phone as a centred dialog, to read alone: its title, its dates (the days it spans where it is all
  day, else its start and end), whose it is, by the name the console's people directory gives its assignee
  and left out where the directory names nobody, and the source it came from, by the source's name. Only a
  schedule of the reader's own, which the service marks as the one whose assignee is the reader's account,
  offers the way to the item it stands for there, a console path in the console and an address in a new
  tab; another's offers none, so no press leads the reader to an item its unit may not open to them.

The screen's own row is its toolbar, directly under the top bar. Nothing but the screen's name and mark
stands beside the title in the top bar, whether the console draws that bar or, on the unit's own app, the
screen draws it. The toolbar holds the steps back and forward, the shown span's title that opens a day
picker, the way to today, the view, while the console is offline the mark that says so, the refresh, and
at its right end a new event. On a phone the way to today stands in a bar at the screen's foot instead,
and the offline mark stands as its icon alone, its words in its tooltip, so the row keeps one line. Every
other button in either bar is the component library's small button at its own size, centred in the row,
its hover and press colours filling only its own shape.

A new event is made from bmo-ui's one create button (`CreateButton`, its components document, 「Creating」),
named 새 일정 and wrapped by the calendar's popover: its first row draws a new event on the day the screen
stands on, and below it the quick entry reads a phrase that names a day and a time. The button's own key,
`n`, presses it, so the key opens the same popover; the calendar binds no key of its own for creating. On
a wide screen the button is the grey icon at the toolbar's right end; on a phone it floats at the screen's
bottom right over the foot bar's right end, and each view's scrolling grid keeps the layer's create room
(`--bmo-create-room`) after its last hour, week or month, so what ends the grid stands clear of it. The add
beside the calendars' group heading is that list's own control and not the screen's create button.
A new event's ghost follows its form as the form is filled. A date or a time is typed segment by segment,
so the ghost follows it once the focus leaves its segments. A ghost moved to another day is drawn there
again with its form, and the focus stays on the same field of the form drawn there; only the first form
of a new event puts the focus on its title. A new event holds a change while it differs from what it was
drawn as, read through bmo-ui's opened-with snapshot of the draft itself, or while its form holds one the
draft cannot take, such as an end before its start. So the form still asks before a change is thrown
away, wherever it was drawn again, by Esc, by a press outside or by back, one question at a time. Every
form that floats over the screen, an event's, a calendar's settings, a booking's and a resource's, closes
through its open state alone, with its close guard the one refusal, so a focus a menu hands back while it
stands asks nothing.

Every value chosen from a list, the view and the kind in the toolbars among them, is chosen in bmo-ui's
one select (`ChoiceSelect`, its components document, 「Choosing a value」), which alone decides when a list
offers a search; the keepers of a resource are found through the people directory as their names are
typed.

The screen is used by finger and by ear as well as by mouse:

- **Touch.** A finger scrolls the grid and never drags an event. A held finger (the console's one long
  press) on an empty part of the grid draws a new event there, and on an event opens its menu. An event
  is moved by its start in its form, which carries the end along so the event keeps its length; the end
  alone changes its length. On a phone an event's form and a calendar's settings open as a centred
  dialog rather than beside what opened them. Every name the screen shows in a tooltip is bmo-ui's
  shared one (its components document, 「Tooltips」): an icon button is its icon button (`IconButton`)
  and the way to today its shared tooltip standing on a press, so a finger holds either to read its
  name and lifting presses nothing; the offline mark, a schedule source's received mark and the read-only
  lock do nothing else, so a tap opens theirs.
- **Screen readers and keys.** The month view is a grid of days: the weekdays head its columns, each day
  is named by its full date, whether it is today and how many events it holds, and the arrow keys, Home,
  End, Page Up and Page Down walk it, and Enter opens the day. The day and week views name each day the
  same way. Every event is named by its title, its time, its calendar and its repeat, and the span a step
  lands on is said once it has landed.
- **Reading.** The grid's heights follow the reader's text size, so a larger font grows the rows rather
  than cutting their words; the event's calendar colour is a fill and a stripe under words in the page's
  own text colour, so the words read on every colour in both themes. A reader who asked for less movement
  is never scrolled smoothly.

## Defaults the unit states

What a screen or a route takes where nothing names a value is stated here, and nothing else is taken in the
place of a value that is missing or does not read.

- **Written and sent.** A write naming no `allDay` makes it `false`, and the tool's `calendar_add` and
  `calendar_book` read `allDay` as `false` where it is not given; the page of the event stream holds 50
  events where no `limit` is given (1 to 500), and the project source's find 20 (at most 50); its `q` is
  empty where it is not given, and then holds every title.
- **The company.** A call of the organization realm that names no company reads the company the reader chose,
  and the reader's own where none was chosen; a reader of one company chooses none, and sends none. The
  first company offered is the reader's own, else the first listed.
- **A new event.** A double press on the month grid and the new-event button draw an event at 9 o'clock; its
  calendar is the one last used in this browser (kept in its local storage under `bmo-calendar.last-used`,
  and a storage that cannot be read reads as none used) while it is still shown, else the first shown, and
  where the reader writes in none the draft is not opened and the screen says so; its alert is `none` and its
  repeat `none`. A quick entry that names a time and no length lasts an hour (`tools/calendar/manual.md`).
- **A new booking.** The first kind and the first resource of the list, 9 o'clock on a day other than today
  and the next hour on today, and repeat `none`.
- **A day.** The day of a screen whose address names none or none that reads is today, by the browser's
  clock and its own time zone.
- **A colour and a name.** A calendar's colour is never taken in its place: a new calendar is given none until
  one is chosen, and an event whose calendar or source is not read is drawn without one. An account the
  console's people directory names nobody for is shown as `Unknown person (<key>)`; a read the directory,
  the companies' list or the resources' names fail is told on the console's message pill.

