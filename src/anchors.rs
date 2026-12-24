//! The events' times kept in the brain as anchors (`docs/design.md`, 「Anchors」), which a promise may stand
//! before or after: each event written or cancelled is sent again, and one not taken waits for the next beat.

use std::sync::Arc;

use chrono::{Datelike, NaiveDateTime};
use serde_json::{Value, json};

use crate::app::App;
use crate::error::ApiError;
use crate::model::{Memory, event_of, is_occurrence, parse_local, skipped};
use crate::peers::CallFault;
use crate::wire::{Realm, Repeat};

/// The key an event's anchor stands under.
pub fn anchor_key(event: &str) -> String {
  format!("event:{event}")
}

/// The anchor of an event: its moments as a schedule in the host's zone, and how long each lasts.
pub fn body(memory: &Memory) -> Result<Value, ApiError> {
  let event = event_of(memory, Realm::Mine, None, None)?;
  let (Some(start), Some(end)) = (parse_local(&event.start), parse_local(&event.end)) else {
    return Err(memory.fault("its start or end is no local datetime"));
  };
  let zone = iana_time_zone::get_timezone()
    .map_err(|why| ApiError::failed(format!("the host's time zone has no name: {why}")))?;
  let unit = match event.repeat {
    Repeat::None => None,
    Repeat::Daily => Some("day"),
    Repeat::Weekly => Some("week"),
    Repeat::Monthly => Some("month"),
    Repeat::Yearly => Some("year"),
  };
  let rule = match unit {
    None => json!({ "at": [event.start] }),
    Some(unit) => json!({ "every": { "unit": unit }, "start": event.start }),
  };
  let mut schedule = json!({ "zone": zone, "rules": [rule] });
  let except = except(start, event.repeat, &skipped(memory));
  if !except.is_empty() {
    schedule["except"] = json!(except);
  }
  Ok(json!({ "schedule": schedule, "lasts": { "minutes": (end - start).num_minutes() } }))
}

/// The days the brain's reading of the repeat would ring that the event has no occurrence on.
fn except(start: NaiveDateTime, repeat: Repeat, skip: &[String]) -> Vec<Value> {
  let mut sets = Vec::new();
  // A skip left over from before the event's time changed names no occurrence, and drops no day.
  let dates: Vec<_> = skip
    .iter()
    .filter_map(|one| parse_local(one))
    .filter(|at| is_occurrence(start, repeat, &[], *at))
    .map(|at| at.date().to_string())
    .collect();
  if !dates.is_empty() {
    sets.push(json!({ "dates": dates }));
  }
  // A month without the start's day has no occurrence, where the brain takes the month's last day.
  if matches!(repeat, Repeat::Monthly | Repeat::Yearly) && start.day() > 28 {
    sets.push(json!({ "monthDays": (28..start.day()).collect::<Vec<_>>() }));
  }
  sets
}

/// These events' anchors are to be sent as the events now stand.
pub fn mark(app: &App, events: impl IntoIterator<Item = String>) {
  due(app).extend(events);
  app.anchors_wake.notify_one();
}

/// Marks the events whose anchors were sent and that stand no more, once the brain has been read.
pub fn sweep(app: &App) {
  match app.store.anchored() {
    Ok(sent) => mark(app, sent),
    Err(why) => eprintln!("bmo-calendar: the anchors sent could not be read: {why}"),
  }
}

/// Sends what is marked each time the bell rings, apart from the beat, so no alarm waits on the brain.
pub async fn follow(app: &Arc<App>) {
  loop {
    app.anchors_wake.notified().await;
    flush(app).await;
  }
}

fn due(app: &App) -> std::sync::MutexGuard<'_, std::collections::BTreeSet<String>> {
  app
    .anchors_due
    .lock()
    .expect("the anchors due are unreadable: a call panicked holding them")
}

async fn flush(app: &App) {
  // An event read while the brain is not all read yet may look cancelled.
  if app.unready().is_some() {
    return;
  }
  let marked = std::mem::take(&mut *due(app));
  for event in marked {
    if let Err(why) = send(app, &event).await {
      eprintln!("bmo-calendar: the anchor of event {event} is not sent yet: {why}");
      due(app).insert(event);
    }
  }
}

/// The live memory of an event, whichever realm holds it.
fn live(app: &App, event: &str) -> Option<Memory> {
  app.cache().realms.values().find_map(|held| held.events.get(event).cloned())
}

/// One event's anchor written, or removed where the event stands no more. A body the brain or this unit
/// cannot read is said and let go of, as asking again would change nothing.
pub async fn send(app: &App, event: &str) -> Result<(), CallFault> {
  let brain = app.brain_once()?;
  let key = anchor_key(event);
  let held = match live(app, event) {
    None => {
      brain.delete_anchor(&key).await?;
      false
    }
    Some(memory) => match body(&memory) {
      Ok(body) => match brain.put_anchor(&key, &body).await {
        Ok(()) => true,
        Err(fault) if fault.status() == Some(400) => {
          eprintln!("bmo-calendar: the brain takes no anchor of event {event}: {fault}");
          return Ok(());
        }
        Err(fault) => return Err(fault),
      },
      Err(why) => {
        eprintln!("bmo-calendar: event {event} makes no anchor: {}", why.error);
        return Ok(());
      }
    },
  };
  app.store.keep_anchor(event, held).map_err(CallFault::Broken)
}
