//! The alarms (`docs/design.md`, 「Alarms」; `docs/api.md`, 「Alarms」): the moments of each event's alarm, and
//! the beat that tells the due ones through the receiver once each, keeping the told marks; the beat also makes
//! the bookings' tellings (`docs/api.md`, 「Resources and bookings」).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::{Duration, NaiveDateTime};
use serde_json::json;

use crate::app::{App, scope_of};
use crate::cache::{Held, RealmKey};
use crate::error::ApiError;
use crate::model::{
  Memory, epoch_of, event_of, local_of, local_text, now_ms, parse_local, skipped, starts_between,
};
use crate::peers;
use crate::relations;
use crate::wire::{AlarmTold, Beat, Event, Realm, Tell, ToldAlarm, ToldBooking};

/// How late an alarm is before it is named late: past the minute a beat stands for.
const LATE_FROM_MS: i64 = 60_000;

/// One occurrence's alarm moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moment {
  pub occurrence: NaiveDateTime,
  /// Epoch ms.
  pub at: i64,
}

/// The alarm moments of an event whose occurrences start in `[low, high)` (epoch ms of the start).
fn moments_by_start(memory: &Memory, low: i64, high: i64) -> Result<Vec<Moment>, ApiError> {
  let event = event_of(memory, Realm::Mine, None, None)?;
  let (Some(minutes), Some(start)) = (event.alarm.minutes(), parse_local(&event.start)) else {
    return Ok(Vec::new());
  };
  let skip = skipped(memory);
  let low_local = local_of(low) - Duration::hours(3);
  let high_local = local_of(high) + Duration::hours(3);
  Ok(
    starts_between(start, event.repeat, &skip, low_local, high_local)
      .into_iter()
      .map(|occurrence| Moment {
        occurrence,
        at: epoch_of(occurrence) - minutes * 60_000,
      })
      .filter(|moment| {
        let start_ms = moment.at + minutes * 60_000;
        start_ms >= low && start_ms < high
      })
      .collect(),
  )
}

/// The alarm moments of an event in `[from, to)` (epoch ms of the moment).
pub fn moments(memory: &Memory, from: i64, to: i64) -> Result<Vec<Moment>, ApiError> {
  let event = event_of(memory, Realm::Mine, None, None)?;
  let Some(minutes) = event.alarm.minutes() else {
    return Ok(Vec::new());
  };
  let ahead = minutes * 60_000;
  Ok(
    moments_by_start(memory, from + ahead, to + ahead)?
      .into_iter()
      .filter(|m| m.at >= from && m.at < to)
      .collect(),
  )
}

/// One alarm come due: its realm, its brain, its event and its moment.
struct Due {
  realm: RealmKey,
  brain: i64,
  event: Event,
  moment: Moment,
  late_ms: i64,
  tell: Tell,
  calendar_name: String,
}

/// Whom an event's calendar tells, and the calendar's name; the creator in an account's own realm.
pub(crate) fn telling(held: &Held, realm: &RealmKey, event: &Event) -> Result<(Tell, String), ApiError> {
  let calendar = held.calendars.get(&event.calendar_id);
  let tell = match (realm, calendar) {
    (RealmKey::Mine(_), _) | (_, None) => Tell::Creator,
    (_, Some(calendar)) => crate::model::calendar_of(calendar, Realm::Organization, None, None)?
      .tell
      .unwrap_or(Tell::Creator),
  };
  Ok((tell, calendar.map(|calendar| calendar.text.clone()).unwrap_or_default()))
}

/// One beat: every alarm due since the last beat, or written after its moment and not started yet, told once;
/// a handover cut off is gone on with.
pub async fn beat(app: &Arc<App>) -> Result<Beat, ApiError> {
  let _one = app.beat_lock.lock().await;
  let (told, _) = run(app).await?;
  let resumed = crate::handover::resume(app).await?;
  let bookings = crate::bookings::tell_due(app).await?;
  app.anchors_wake.notify_one();
  Ok(Beat {
    told: told.into_iter().chain(resumed).collect(),
    bookings,
  })
}

/// The alarms due told, under the beat's lock; answers those told and the events left untold.
pub(crate) async fn run(app: &Arc<App>) -> Result<(Vec<ToldAlarm>, BTreeSet<String>), ApiError> {
  let now = now_ms();
  let since = app.store.last_beat().map_err(ApiError::failed)?.unwrap_or(now - LATE_FROM_MS);
  let mut due = Vec::new();
  {
    let cache = app.cache();
    for (realm, held) in &cache.realms {
      for memory in held.events.values() {
        let event = match event_of(memory, realm.realm(), realm.company(), None) {
          Ok(event) => event,
          Err(why) => {
            eprintln!("bmo-calendar: an event's alarm is not looked at: {}", why.error);
            continue;
          }
        };
        let Some(minutes) = event.alarm.minutes() else {
          continue;
        };
        let (tell, calendar_name) = match telling(held, realm, &event) {
          Ok(telling) => telling,
          Err(why) => {
            eprintln!("bmo-calendar: the alarm of event {} is not looked at: {}", event.id, why.error);
            continue;
          }
        };
        let low = since.min(now) - minutes * 60_000 - 1;
        let moments = match moments(memory, low.min(now - minutes * 60_000), now + 1) {
          Ok(moments) => moments,
          Err(why) => {
            eprintln!("bmo-calendar: the alarm of event {} is not looked at: {}", event.id, why.error);
            continue;
          }
        };
        for moment in moments {
          let start_ms = moment.at + minutes * 60_000;
          let after_last_beat = moment.at > since;
          let written_after = event.changed_at > moment.at && start_ms > now;
          if moment.at > now || !(after_last_beat || written_after) {
            continue;
          }
          let late = now - moment.at;
          due.push(Due {
            realm: realm.clone(),
            brain: held.brain,
            event: event.clone(),
            late_ms: if after_last_beat && late >= LATE_FROM_MS { late } else { 0 },
            moment,
            tell,
            calendar_name: calendar_name.clone(),
          });
        }
      }
    }
  }
  let mut told = Vec::new();
  let mut untold = BTreeSet::new();
  // An alarm not told keeps the next beat looking back to it, so a failed telling is asked again.
  let mut earliest: Option<i64> = None;
  for one in due {
    match told_once(app, &one, now).await {
      Ok(one) => told.extend(one),
      Err(why) => {
        eprintln!("bmo-calendar: the alarm of event {} could not be told: {}", one.event.id, why.error);
        untold.insert(one.event.id.clone());
        earliest = Some(earliest.map_or(one.moment.at, |at| at.min(one.moment.at)));
      }
    }
  }
  let looked_to = earliest.map_or(now, |at| (at - 1).min(now)).max(since.min(now));
  app.store.set_last_beat(looked_to).map_err(ApiError::failed)?;
  Ok((told, untold))
}

/// Tells the alarm moments of an event in `(after, to]` not told yet, as a handover owes them.
pub(crate) async fn tell_between(
  app: &App,
  realm: &RealmKey,
  memory: &Memory,
  (after, to): (i64, i64),
) -> Result<Vec<ToldAlarm>, ApiError> {
  let moments = moments(memory, after + 1, to + 1)?;
  if moments.is_empty() {
    return Ok(Vec::new());
  }
  let event = event_of(memory, realm.realm(), realm.company(), None)?;
  let (brain, (tell, calendar_name)) = {
    let cache = app.cache();
    let held = cache
      .realms
      .get(realm)
      .ok_or_else(|| ApiError::failed("the event's realm is not held"))?;
    (held.brain, telling(held, realm, &event)?)
  };
  let now = now_ms();
  let mut told = Vec::new();
  for moment in moments {
    let late = now - moment.at;
    let one = Due {
      realm: realm.clone(),
      brain,
      event: event.clone(),
      late_ms: if late >= LATE_FROM_MS { late } else { 0 },
      moment,
      tell,
      calendar_name: calendar_name.clone(),
    };
    told.extend(told_once(app, &one, now).await?);
  }
  Ok(told)
}

/// One alarm told, marked and published, unless its mark stands.
async fn told_once(app: &App, one: &Due, now: i64) -> Result<Option<ToldAlarm>, ApiError> {
  let occurrence = local_text(one.moment.occurrence);
  if app.store.is_told(one.brain, &one.event.id, &occurrence).map_err(ApiError::failed)? {
    return Ok(None);
  }
  let rooms = tell_alarm(app, one, &occurrence).await.map_err(ApiError::upstream)?;
  app
    .store
    .mark_told(one.brain, &one.event.id, &occurrence, one.moment.at, now)
    .map_err(ApiError::failed)?;
  app.events.publish(
    "alarm.told",
    AlarmTold {
      realm: one.realm.realm(),
      company: one.realm.company(),
      event_id: one.event.id.clone(),
      occurrence: occurrence.clone(),
      at: one.moment.at,
    },
    scope_of(&one.realm),
  );
  Ok(Some(ToldAlarm {
    realm: one.realm.realm(),
    company: one.realm.company(),
    event_id: one.event.id.clone(),
    occurrence,
    at: one.moment.at,
    late_ms: one.late_ms,
    rooms,
  }))
}

/// The bookings' tellings not yet made, made now, one beat at a time.
pub async fn tell_bookings(app: &Arc<App>) -> Result<Vec<ToldBooking>, ApiError> {
  let _one = app.beat_lock.lock().await;
  crate::bookings::tell_due(app).await
}

/// Whom one alarm is told, by account key: the account of a `mine` realm; the event's creator, for an
/// organization calendar that tells its creator; for one that tells everyone, the accounts holding a `mine`
/// realm that the relation store gives `owner` on the company's realm. The platform's own realm is nobody's,
/// so its alarms are told to nobody.
async fn recipients(app: &App, one: &Due) -> Result<Vec<String>, String> {
  let company = match &one.realm {
    RealmKey::Mine(account) => return Ok(vec![account.clone()]),
    RealmKey::Company(company) => company,
    RealmKey::Platform | RealmKey::NoCompany => {
      eprintln!(
        "bmo-calendar: the alarm of event {} stands in no one's realm and is told to nobody",
        one.event.id
      );
      return Ok(Vec::new());
    }
  };
  match one.tell {
    Tell::Nobody => Ok(Vec::new()),
    Tell::Creator => Ok(
      Some(one.event.creator.clone())
        .filter(|creator| !creator.is_empty())
        .into_iter()
        .collect(),
    ),
    Tell::Everyone => {
      let holders: Vec<String> = app
        .cache()
        .realms
        .keys()
        .filter_map(|realm| realm.account().map(str::to_owned))
        .collect();
      crate::api::own_realm(app, company).await.map_err(|why| why.error)?;
      let object = relations::company_object(company);
      let named: Vec<(String, relations::Tuple)> = holders
        .into_iter()
        .filter_map(|account| {
          let subject = relations::user(&account)?;
          Some((account, relations::Tuple::new(subject, relations::OWNER, object.clone())))
        })
        .collect();
      let asked: Vec<relations::Tuple> = named.iter().map(|(_, tuple)| tuple.clone()).collect();
      let held = relations::checks(app, &asked).await.map_err(|why| why.error)?;
      Ok(
        named
          .into_iter()
          .zip(held)
          .filter(|(_, holds)| *holds)
          .map(|((account, _), _)| account)
          .collect(),
      )
    }
  }
}

/// Whom a room is told something for: an account, and its name where known.
pub struct Listener {
  account: String,
  name: Option<String>,
}

impl Listener {
  /// Whom it is for, as an order names it.
  pub fn named(&self) -> String {
    match &self.name {
      Some(name) => format!(" It is for {name} (account {}).", self.account),
      None => format!(" It is for the member with account {}.", self.account),
    }
  }
}

/// One alarm told in every room it reaches; answers the rooms.
async fn tell_alarm(app: &App, one: &Due, occurrence: &str) -> Result<Vec<i64>, String> {
  let accounts = recipients(app, one).await?;
  let kind = format!("calendar:{}:{occurrence}", one.event.id);
  tell(app, &accounts, one.event.set_by.as_deref(), &one.event.title, &kind, |listeners| {
    order(one, listeners)
  })
  .await
}

/// A telling for these accounts, each in its own private room, the room's order made for the listeners in it:
/// an instruction on the receiver of sort `calendar`, in the voice of the supervisor `voice` names where one
/// does, else of the room's default. An account with no private room is told nowhere, and that is logged.
/// Answers the rooms.
pub async fn tell(
  app: &App,
  accounts: &[String],
  voice: Option<&str>,
  summary: &str,
  kind: &str,
  order: impl Fn(&[Listener]) -> String,
) -> Result<Vec<i64>, String> {
  let mut rooms: BTreeMap<i64, Vec<Listener>> = BTreeMap::new();
  for account in accounts.iter().filter(|account| !account.is_empty()) {
    let Some(room) = own_bmo_room(app, account).await else {
      eprintln!(
        "bmo-calendar: account {account} has no private room, so \"{summary}\" is told to it nowhere"
      );
      continue;
    };
    let name = match peers::user(&app.http, &app.settings, account).await {
      Ok(user) => user.and_then(|user| user.name),
      Err(why) => {
        eprintln!("bmo-calendar: the name of account {account} could not be read: {why}");
        None
      }
    };
    let listeners = rooms.entry(room).or_default();
    if !listeners.iter().any(|standing| standing.account == *account) {
      listeners.push(Listener {
        account: account.clone(),
        name,
      });
    }
  }
  let mut told = Vec::new();
  for (room, listeners) in rooms {
    let body = json!({
      "agentName": voice,
      "room": room,
      "said": { "fact": null, "order": order(&listeners) },
      "sort": "calendar",
      "summary": summary,
      "kind": kind,
      "cause": "reply",
      "events": [],
      "agentOnly": false,
      "ridesUntil": null,
      "via": null,
      "run": null,
    });
    peers::instruct(&app.http, &app.settings, &body).await.map_err(|why| why.to_string())?;
    told.push(room);
  }
  Ok(told)
}

/// The private room the receiver keeps for the account's own BMO: the lowest numbered of the account's rooms
/// whose record names it the account's private room.
async fn own_bmo_room(app: &App, account: &str) -> Option<i64> {
  let mut rooms = match peers::account_rooms(&app.http, &app.settings, account).await {
    Ok(rooms) => rooms,
    Err(why) => {
      eprintln!("bmo-calendar: the rooms of account {account} could not be read: {why}");
      return None;
    }
  };
  rooms.sort_unstable();
  for room in rooms {
    match peers::room(&app.http, &app.settings, room).await {
      Ok(Some(held)) if held.is_private_to(account) => return Some(room),
      Ok(_) => {}
      Err(why) => eprintln!("bmo-calendar: room {room} of account {account} could not be read: {why}"),
    }
  }
  None
}

/// The order a room's supervisor is handed, in English: a marker naming the alarm, the event, its start, its
/// calendar and realm, how late it is, and whom it is for. What to do with a quiet instruction stands in the
/// receiving session's own rules, never in the turn.
fn order(one: &Due, listeners: &[Listener]) -> String {
  let event = &one.event;
  let start = local_text(one.moment.occurrence).replace('T', " ");
  let when = if event.all_day { format!("on {}", &start[..10]) } else { format!("at {start}") };
  let realm = match one.realm {
    RealmKey::Mine(_) => "a personal calendar",
    _ => "the organization's calendar",
  };
  let calendar = if one.calendar_name.is_empty() {
    String::new()
  } else {
    format!(" \"{}\"", one.calendar_name)
  };
  let mut text = format!(
    "CALENDAR ALARM. \"{}\" starts {when} (local time), in{calendar}, {realm}. It was asked to be reminded of.",
    event.title
  );
  if one.late_ms > 0 {
    text.push_str(&format!(
      " This reminder is {} minutes late: the calendar was not running when it came due.",
      one.late_ms / 60_000
    ));
  }
  for listener in listeners {
    text.push_str(&listener.named());
  }
  text
}
