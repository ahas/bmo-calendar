//! An event's alarm handed over to a promise in the brain of the supervisor that set it (`docs/design.md`,
//! 「Alarms」). The alarm is switched off with what is owed kept on the event, the promise written, and the
//! moments between the two told as alarms: the brain rings only what comes after its write, so none is lost and
//! none rung twice. A handover cut off is gone on with by the next beat.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::alarms;
use crate::anchors;
use crate::app::App;
use crate::cache::RealmKey;
use crate::error::ApiError;
use crate::model::{Labels, Memory, event_of, label_word, now_ms};
use crate::peers::{self, BrainCalls, CallFault};
use crate::wire::{Alarm, AlarmHandover, Event, HandedOver, Tell, ToldAlarm};

/// The label of an event whose alarm is being handed over.
pub(crate) const LABEL: &str = "handover";
/// The label of the memory a handover wrote, naming the event and when it was handed.
const WRITTEN: &str = "calendarHandover";
/// The actor the handover writes under.
const ACTOR: &str = "calendar";
/// How far ahead an alarm to come is looked for.
const AHEAD_MS: i64 = 5 * 366 * 86_400_000;

/// What a handover under way still owes, as the event keeps it.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pending {
  at: i64,
  alarm: Alarm,
  /// The supervisor whose brain takes the promise, whoever sets the event later.
  agent: String,
  room: Value,
  memory_id: Option<i64>,
  schedule: Option<Map<String, Value>>,
}

/// An event's alarm handed over: the due alarms told first, then the alarm switched off and the promise written.
pub async fn start(
  app: &Arc<App>,
  realm: &RealmKey,
  event: &str,
  account: Option<&str>,
  asked: AlarmHandover,
) -> Result<HandedOver, ApiError> {
  if !(asked.room == "private" || asked.room.as_i64().is_some_and(|room| room != 0)) {
    return Err(ApiError::bad_request("room is a chat room's number or \"private\"."));
  }
  let _one = app.beat_lock.lock().await;
  let at = now_ms();
  let (_, untold) = alarms::run(app).await?;
  if untold.contains(event) {
    return Err(ApiError::upstream(
      "The event's due alarm could not be told, so nothing is handed over.",
    ));
  }
  let (memory, standing, tell) = read(app, realm, event)?;
  if memory.labels.contains_key(LABEL) {
    return finish(app, realm, memory).await.map(|(handed, _)| handed);
  }
  if standing.alarm == Alarm::None || alarms::moments(&memory, at + 1, at + AHEAD_MS)?.is_empty() {
    return Err(ApiError::no_handover("The event has no alarm to come."));
  }
  if tell == Tell::Everyone {
    return Err(ApiError::no_handover("The event's calendar tells everyone, which a promise does not."));
  }
  let Some(agent) = standing.set_by else {
    return Err(ApiError::no_handover("No supervisor set the event."));
  };
  // Writing into a supervisor's brain and waking a room are its own account's alone.
  let own = peers::acting_account(&app.http, &app.settings, &agent).await?;
  if own.is_none() || own.as_deref() != account {
    return Err(
      ApiError::not_a_writer("The event's supervisor acts for another account.")
        .who_may("the account the supervisor that set the event acts for")
        .next("Ask that account to hand the alarm over."),
    );
  }
  if app.brain_once()?.agent_brain(&agent).await?.is_none() {
    return Err(ApiError::no_handover(format!("{agent} has no brain of its own.")));
  }
  let pending = Pending {
    at,
    alarm: standing.alarm,
    agent,
    room: asked.room,
    memory_id: asked.memory_id,
    schedule: asked.schedule,
  };
  let written = serde_json::to_string(&pending).map_err(|why| ApiError::failed(why.to_string()))?;
  let mut labels = memory.labels.clone();
  labels.insert("alarm".into(), label_word(&Alarm::None));
  labels.insert(LABEL.into(), written);
  let off = relabel(app, realm, &memory, labels).await?;
  finish(app, realm, off).await.map(|(handed, _)| handed)
}

/// Every handover cut off gone on with, under the beat's lock; answers the alarms it told.
pub(crate) async fn resume(app: &Arc<App>) -> Result<Vec<ToldAlarm>, ApiError> {
  let pending: Vec<(RealmKey, Memory)> = app
    .cache()
    .realms
    .iter()
    .flat_map(|(realm, held)| {
      held
        .events
        .values()
        .filter(|memory| memory.labels.contains_key(LABEL))
        .map(|memory| (realm.clone(), memory.clone()))
    })
    .collect();
  let mut told = Vec::new();
  for (realm, memory) in pending {
    let id = memory.id;
    match finish(app, &realm, memory).await {
      Ok((_, one)) => told.extend(one),
      Err(why) => eprintln!("bmo-calendar: the handover of event memory {id} waits: {}", why.error),
    }
  }
  Ok(told)
}

fn read(app: &App, realm: &RealmKey, event: &str) -> Result<(Memory, Event, Tell), ApiError> {
  let cache = app.cache();
  let held = cache.realms.get(realm);
  let Some((held, memory)) = held.and_then(|held| Some((held, held.events.get(event)?))) else {
    return Err(ApiError::not_found(format!("The realm holds no live event {event}.")));
  };
  let standing = event_of(memory, realm.realm(), realm.company(), None)?;
  let (tell, _) = alarms::telling(held, realm, &standing)?;
  Ok((memory.clone(), standing, tell))
}

/// The event's memory written over with these labels, and taken in.
async fn relabel(app: &App, realm: &RealmKey, memory: &Memory, labels: Labels) -> Result<Memory, ApiError> {
  let brain = app.held(realm).ok_or_else(|| ApiError::failed("the event's realm is not held"))?;
  // A version that names no `validFrom` begins now, and an event's is its start.
  let body = json!({ "actorName": ACTOR, "validFrom": memory.valid_from, "labels": labels });
  let written = app.brain_once()?.version(brain, memory.id, &body).await?;
  app.take_in(realm, &written);
  Ok(written)
}

/// The promise written where it is not yet, the moments before its write told, and the event's label taken off.
/// A write the brain refuses puts the alarm back.
async fn finish(
  app: &Arc<App>,
  realm: &RealmKey,
  memory: Memory,
) -> Result<(HandedOver, Vec<ToldAlarm>), ApiError> {
  let pending: Pending = serde_json::from_str(memory.label(LABEL))
    .map_err(|why| memory.fault(format!("the label {LABEL} does not read: {why}")))?;
  let mut labels = memory.labels.clone();
  labels.remove(LABEL);
  // The event as it rang before the handover.
  let mut armed = memory.clone();
  armed.labels.insert("alarm".into(), label_word(&pending.alarm));
  let event = event_of(&armed, realm.realm(), realm.company(), None)?;
  let promise = match promise(app, &event, &pending).await {
    Ok(promise) => promise,
    Err(Failed::Refused(why)) => {
      alarms::tell_between(app, realm, &armed, (pending.at, now_ms())).await?;
      labels.insert("alarm".into(), label_word(&pending.alarm));
      relabel(app, realm, &memory, labels).await?;
      return Err(why);
    }
    Err(Failed::Waits(why)) => return Err(why),
  };
  let told = alarms::tell_between(app, realm, &armed, (pending.at, promise.written_at)).await?;
  relabel(app, realm, &memory, labels).await?;
  Ok((
    HandedOver {
      memory_id: promise.memory_id,
    },
    told,
  ))
}

struct Promise {
  memory_id: i64,
  written_at: i64,
}

enum Failed {
  /// Asking again would be refused again.
  Refused(ApiError),
  Waits(ApiError),
}

impl From<CallFault> for Failed {
  fn from(fault: CallFault) -> Self {
    match fault.status() {
      Some(400..500) => Self::Refused(fault.into()),
      _ => Self::Waits(fault.into()),
    }
  }
}

impl From<ApiError> for Failed {
  fn from(why: ApiError) -> Self {
    Self::Waits(why)
  }
}

/// The memory carrying the handed schedule: the one already written for this handover, else written now.
async fn promise(app: &Arc<App>, event: &Event, pending: &Pending) -> Result<Promise, Failed> {
  let calls = app.brain_once().map_err(ApiError::from)?;
  let Some(brain) = calls.agent_brain(&pending.agent).await? else {
    return Err(Failed::Refused(ApiError::no_handover(format!(
      "{} has no brain of its own.",
      pending.agent
    ))));
  };
  let mark = format!("{}:{}", event.id, pending.at);
  let written = calls.matching(brain, ("label", format!("{WRITTEN}={mark}"))).await?;
  if let Some(first) = written.iter().min_by_key(|memory| memory.created_at) {
    let latest = written.iter().max_by_key(|memory| memory.id).unwrap_or(first);
    return Ok(Promise {
      memory_id: latest.id,
      written_at: first.created_at,
    });
  }

  let mut schedule = match &pending.schedule {
    Some(schedule) => schedule.clone(),
    None => near_event(app, event, pending.alarm).await?,
  };
  schedule.insert("room".into(), pending.room.clone());
  let key = format!("calendar-{}", crate::model::event_key(&event.id));
  let standing = match pending.memory_id {
    Some(id) => Some(current(&calls, brain, id).await?),
    None => calls.matching(brain, ("key", key.clone())).await?.into_iter().find(Memory::live),
  };
  let mut labels = standing.as_ref().map(|memory| memory.labels.clone()).unwrap_or_default();
  labels.insert(WRITTEN.into(), mark);
  let mut body = json!({ "actorName": ACTOR, "schedule": schedule, "labels": labels });
  let memory = match standing {
    Some(standing) => {
      body["validFrom"] = standing.valid_from.into();
      calls.version(brain, standing.id, &body).await?
    }
    None => {
      body["type"] = "promise".into();
      body["key"] = key.into();
      body["text"] = format!(
        "Remind of \"{}\" (calendar event {}), handed over from the event's alarm.",
        event.title, event.id
      )
      .into();
      calls.write(brain, &body).await?
    }
  };
  Ok(Promise {
    memory_id: memory.id,
    written_at: memory.created_at,
  })
}

/// The row that now stands for a memory.
async fn current(calls: &BrainCalls<'_>, brain: i64, id: i64) -> Result<Memory, CallFault> {
  let mut memory = calls.memory(brain, id).await?;
  while let Some(next) = memory.superseded_by {
    memory = calls.memory(brain, next).await?;
  }
  Ok(memory)
}

/// The alarm as a schedule: its minutes before each of the event's times, which the brain is sent first.
async fn near_event(app: &App, event: &Event, alarm: Alarm) -> Result<Map<String, Value>, Failed> {
  anchors::send(app, &event.id).await?;
  let minutes = alarm.minutes().unwrap_or_default();
  let near = json!({
    "of": { "anchor": { "unit": peers::NAMESPACE, "key": anchors::anchor_key(&event.id) } },
    "offset": { "minutes": -minutes },
  });
  let mut schedule = Map::new();
  schedule.insert("rules".into(), json!([{ "near": near }]));
  Ok(schedule)
}
