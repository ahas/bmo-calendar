//! The event routes, the alarm moments of a span and the beat (`docs/api.md`).

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Json, Response};
use chrono::NaiveDateTime;
use serde_json::json;

use super::{
  Answer, Asked, Named, SPAN_DAYS, Served, actor, asked, body, calendar_memory, checked_id, event_answer,
  event_memory, held, json_answer, named_occurrence, one_line, query, span, times, unit_calls,
};
use crate::alarms;
use crate::app::App;
use crate::error::ApiError;
use crate::handover;
use crate::model::{
  EVENT_TYPE, Memory, epoch_of, event_key, event_labels, event_of, event_text, fresh_id, local_text,
  now_ms, parse_local, skipped, spans_between,
};
use crate::relations;
use crate::wire::{
  AccountQuery, Alarm, AlarmHandover, AlarmMoment, AlarmsQuery, CancelQuery, Event, EventChange,
  HandedOver, NewEvent, Page, Repeat, SpanQuery,
};

/// The rows of one event that overlap a span: itself, or one per occurrence of a repeating event.
pub(super) fn rows(event: &Event, memory: &Memory, low: NaiveDateTime, high: NaiveDateTime) -> Vec<Event> {
  let (Some(start), Some(end)) = (parse_local(&event.start), parse_local(&event.end)) else {
    return Vec::new();
  };
  if event.repeat == Repeat::None {
    return if start < high && end > low { vec![event.clone()] } else { Vec::new() };
  }
  spans_between((start, end), event.repeat, &skipped(memory), low, high)
    .into_iter()
    .map(|(at, until)| Event {
      start: local_text(at),
      end: local_text(until),
      occurrence: Some(local_text(at)),
      ..event.clone()
    })
    .collect()
}

pub(super) async fn list_events(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(realm): Path<String>,
  given: Result<Query<SpanQuery>, QueryRejection>,
) -> Answer<Json<Page<Event>>> {
  let app = &served.app;
  let given = query(given)?;
  let asked =
    asked(app, &headers, &realm, Named::of(given.account, given.holder_name, given.company)).await?;
  let (low, high) = span(&given.start, &given.end)?;
  let Some(brain) = app.realm(&asked.realm, false).await? else {
    return Ok(Json(Page {
      items: Vec::new(),
      more: false,
    }));
  };
  let mut items = Vec::new();
  for memory in held(app, &asked.realm).1 {
    let event = event_answer(app, brain, &asked.realm, &memory)?;
    items.extend(rows(&event, &memory, low, high));
  }
  items.sort_by(|a, b| (&a.start, &a.id).cmp(&(&b.start, &b.id)));
  Ok(Json(Page { items, more: false }))
}

pub(super) async fn read_event(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<AccountQuery>, QueryRejection>,
) -> Answer<Json<Event>> {
  let app = &served.app;
  let given = query(given)?;
  let asked =
    asked(app, &headers, &realm, Named::of(given.account, given.holder_name, given.company)).await?;
  let brain = app.realm(&asked.realm, false).await?;
  let (Some(brain), Some(memory)) = (brain, event_memory(app, &asked.realm, &id)) else {
    return Err(ApiError::not_found(format!("The realm holds no live event {id}.")));
  };
  event_answer(app, brain, &asked.realm, &memory).map(Json)
}

/// Whether the caller writes an event under a calendar: always in its own realm; in an organization's as the
/// relation store answers, a new event by `editor` or `member` on the calendar, a standing one by `editor` on
/// the calendar or `owner` of the event.
async fn may_write(app: &App, asked: &Asked, calendar: &Memory, event: Option<&str>) -> Answer<()> {
  let Some(company) = asked.company() else {
    return Ok(());
  };
  let object = relations::calendar_object(company, calendar.own_id().unwrap_or_default());
  let asking: Vec<(&'static str, String)> = match event {
    None => vec![(relations::EDITOR, object.clone()), (relations::MEMBER, object)],
    Some(event) => {
      vec![(relations::EDITOR, object), (relations::OWNER, relations::event_object(company, event))]
    }
  };
  if relations::any_of(app, asked.account.as_deref(), &asking).await? {
    return Ok(());
  }
  Err(
    ApiError::not_a_writer("This calendar does not take this caller's writes.")
      .who_may("the writers the calendar's settings name, and an event's owner for its own")
      .next("Ask the calendar's owner to open it to your writes, or write in a calendar of your own."),
  )
}

/// The event's owner recorded where an organization event is first written: its creator.
async fn record_event(app: &App, asked: &Asked, event: &Event) -> Answer<()> {
  if let (Some(company), Some(subject)) = (asked.company(), relations::user(&event.creator)) {
    relations::write(
      app,
      &relations::Tuple::new(subject, relations::OWNER, relations::event_object(company, &event.id)),
    )
    .await?;
  }
  Ok(())
}

/// The live calendar an event is written under, or `unknown-calendar`.
fn live_calendar(app: &App, asked: &Asked, id: &str) -> Answer<Memory> {
  calendar_memory(app, &asked.realm, id).ok_or_else(|| ApiError::unknown_calendar(id))
}

/// An event written: a first version, or a version over the memory standing at its key where one stands and
/// differs. Answers the memory as it stands after the write.
async fn put_event(
  app: &Arc<App>,
  asked: &Asked,
  brain: i64,
  event: &Event,
  skip: &[String],
  standing: Option<&Memory>,
) -> Answer<Memory> {
  let (start, _) = times(&event.start, &event.end)?;
  let mut labels = event_labels(event, skip);
  // A handover under way goes on whatever else changes; an alarm set again calls it off.
  if event.alarm == Alarm::None
    && let Some(pending) = standing.and_then(|memory| memory.labels.get(handover::LABEL))
  {
    labels.insert(handover::LABEL.into(), pending.clone());
  }
  let text = event_text(event);
  if let Some(memory) = standing
    && memory.labels == labels
    && memory.text == text
  {
    return Ok(memory.clone());
  }
  let body =
    json!({ "actorName": actor(asked)?, "text": text, "validFrom": epoch_of(start), "labels": labels });
  app
    .put_memory((&asked.realm, brain), (EVENT_TYPE, event_key(&event.id)), standing, body)
    .await
}

pub(super) async fn create_event(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(realm): Path<String>,
  given: Result<Query<AccountQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Response> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked(app, &headers, &realm, named).await?.for_writing()?;
  let new: NewEvent = body(&bytes)?;
  let id = new.id.clone().unwrap_or_else(fresh_id);
  checked_id(&id, "An id")?;
  let title = one_line(&new.title, "title")?;
  times(&new.start, &new.end)?;
  let brain = app.made_brain(&asked.realm).await?;
  let calendar = live_calendar(app, &asked, &new.calendar_id)?;
  let standing = event_memory(app, &asked.realm, &id);
  let standing_event = standing
    .as_ref()
    .map(|memory| event_of(memory, asked.realm.realm(), asked.realm.company(), None))
    .transpose()?;
  may_write(app, &asked, &calendar, standing_event.as_ref().map(|event| event.id.as_str())).await?;
  if let Some(event) = &standing_event
    && event.calendar_id != new.calendar_id
  {
    let from = live_calendar(app, &asked, &event.calendar_id)?;
    may_write(app, &asked, &from, Some(&event.id)).await?;
  }
  let now = now_ms();
  let event = Event {
    id: id.clone(),
    realm: asked.realm.realm(),
    company: asked.realm.company(),
    calendar_id: new.calendar_id.clone(),
    title,
    description: new.description.clone().unwrap_or_default(),
    start: new.start.clone(),
    end: new.end.clone(),
    all_day: new.all_day.unwrap_or(false),
    alarm: new.alarm.unwrap_or(Alarm::None),
    repeat: new.repeat.unwrap_or(Repeat::None),
    occurrence: None,
    creator: match &standing_event {
      Some(event) => event.creator.clone(),
      None => asked.author()?,
    },
    // The supervisor that set it keeps it through a change from a screen; a supervisor's change makes it that
    // supervisor's.
    set_by: asked
      .caller
      .holder
      .clone()
      .or_else(|| standing_event.as_ref().and_then(|event| event.set_by.clone())),
    created_at: standing_event.as_ref().map(|event| event.created_at).unwrap_or(now),
    changed_at: now,
    told: None,
  };
  if standing.is_none() {
    record_event(app, &asked, &event).await?;
  }
  let skip = standing.as_ref().map(skipped).unwrap_or_default();
  let written = put_event(app, &asked, brain, &event, &skip, standing.as_ref()).await?;
  let status = if standing.is_some() { StatusCode::OK } else { StatusCode::CREATED };
  Ok(json_answer(status, event_answer(app, brain, &asked.realm, &written)?))
}

pub(super) async fn change_event(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<AccountQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Json<Event>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked(app, &headers, &realm, named).await?.for_writing()?;
  let change: EventChange = body(&bytes)?;
  let brain = app.realm(&asked.realm, false).await?;
  let (Some(brain), Some(memory)) = (brain, event_memory(app, &asked.realm, &id)) else {
    return Err(ApiError::not_found(format!("The realm holds no live event {id}.")));
  };
  let standing = event_of(&memory, asked.realm.realm(), asked.realm.company(), None)?;
  let from = live_calendar(app, &asked, &standing.calendar_id)?;
  may_write(app, &asked, &from, Some(&standing.id)).await?;
  if let Some(calendar) = change.calendar_id.as_deref().filter(|calendar| *calendar != standing.calendar_id)
  {
    let to = live_calendar(app, &asked, calendar)?;
    may_write(app, &asked, &to, None).await?;
  }
  let mut next = standing.clone();
  if let Some(calendar) = &change.calendar_id {
    next.calendar_id = calendar.clone();
  }
  if let Some(title) = &change.title {
    next.title = one_line(title, "title")?;
  }
  if let Some(description) = &change.description {
    next.description = description.clone();
  }
  next.all_day = change.all_day.unwrap_or(next.all_day);
  next.alarm = change.alarm.unwrap_or(next.alarm);
  let skip = skipped(&memory);
  let Some(occurrence) = change.occurrence.clone() else {
    next.start = change.start.clone().unwrap_or(next.start);
    next.end = change.end.clone().unwrap_or(next.end);
    next.repeat = change.repeat.unwrap_or(next.repeat);
    let written = put_event(app, &asked, brain, &next, &skip, Some(&memory)).await?;
    return event_answer(app, brain, &asked.realm, &written).map(Json);
  };
  // One occurrence changed on its own: the series skips it, and it stands as an event of its own.
  let (start, end) = times(&standing.start, &standing.end)?;
  let at = named_occurrence(start, standing.repeat, &skip, &occurrence)?;
  next.id = fresh_id();
  next.repeat = Repeat::None;
  next.start = change.start.clone().unwrap_or_else(|| local_text(at));
  next.end = change.end.clone().unwrap_or_else(|| local_text(at + (end - start)));
  next.created_at = now_ms();
  times(&next.start, &next.end)?;
  let mut series_skip = skip.clone();
  series_skip.push(occurrence);
  record_event(app, &asked, &next).await?;
  put_event(app, &asked, brain, &standing, &series_skip, Some(&memory)).await?;
  let written = put_event(app, &asked, brain, &next, &[], None).await?;
  event_answer(app, brain, &asked.realm, &written).map(Json)
}

pub(super) async fn cancel_event(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<CancelQuery>, QueryRejection>,
) -> Answer<StatusCode> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked(app, &headers, &realm, named).await?.for_writing()?;
  let brain = app.realm(&asked.realm, false).await?;
  let (Some(brain), Some(memory)) = (brain, event_memory(app, &asked.realm, &id)) else {
    return Err(ApiError::not_found(format!("The realm holds no live event {id}.")));
  };
  let standing = event_of(&memory, asked.realm.realm(), asked.realm.company(), None)?;
  if let Some(calendar) = calendar_memory(app, &asked.realm, &standing.calendar_id) {
    may_write(app, &asked, &calendar, Some(&standing.id)).await?;
  } else if let Some(company) = asked.company()
    && !relations::any_of(
      app,
      asked.account.as_deref(),
      &[
        (relations::OWNER, relations::event_object(company, &standing.id)),
        (relations::ADMIN, relations::company_object(company)),
      ],
    )
    .await?
  {
    return Err(
      ApiError::not_a_writer("The event's calendar is retired.")
        .who_may("the event's owner, and those the account service's relations let govern the company")
        .next("Ask the event's owner to cancel it."),
    );
  }
  match given.occurrence {
    None => {
      let moved = app.brain()?.done(brain, memory.id, &actor(&asked)?, "cancelled").await?;
      app.take_in(&asked.realm, &moved);
    }
    Some(occurrence) => {
      let (start, _) = times(&standing.start, &standing.end)?;
      let skip = skipped(&memory);
      named_occurrence(start, standing.repeat, &skip, &occurrence)?;
      let mut skip = skip;
      skip.push(occurrence);
      put_event(app, &asked, brain, &standing, &skip, Some(&memory)).await?;
    }
  }
  Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn hand_alarm_over(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<AccountQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Json<HandedOver>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked(app, &headers, &realm, named).await?.for_writing()?;
  let asking: AlarmHandover = body(&bytes)?;
  app.realm(&asked.realm, false).await?;
  let Some(memory) = event_memory(app, &asked.realm, &id) else {
    return Err(ApiError::not_found(format!("The realm holds no live event {id}.")));
  };
  let standing = event_of(&memory, asked.realm.realm(), asked.realm.company(), None)?;
  let calendar = live_calendar(app, &asked, &standing.calendar_id)?;
  may_write(app, &asked, &calendar, Some(&standing.id)).await?;
  handover::start(app, &asked.realm, &id, asked.account.as_deref(), asking)
    .await
    .map(Json)
}

pub(super) async fn list_alarms(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(realm): Path<String>,
  given: Result<Query<AlarmsQuery>, QueryRejection>,
) -> Answer<Json<Page<AlarmMoment>>> {
  let app = &served.app;
  let given = query(given)?;
  let asked =
    asked(app, &headers, &realm, Named::of(given.account, given.holder_name, given.company)).await?;
  if given.to <= given.from || given.to - given.from > SPAN_DAYS * 86_400_000 {
    return Err(ApiError::span_too_long());
  }
  let Some(brain) = app.realm(&asked.realm, false).await? else {
    return Ok(Json(Page {
      items: Vec::new(),
      more: false,
    }));
  };
  let mut items = Vec::new();
  for memory in held(app, &asked.realm).1 {
    let event_id = memory.id_of()?.to_owned();
    for moment in alarms::moments(&memory, given.from, given.to)? {
      let occurrence = local_text(moment.occurrence);
      items.push(AlarmMoment {
        realm: asked.realm.realm(),
        told: app.store.is_told(brain, &event_id, &occurrence).map_err(ApiError::failed)?,
        event_id: event_id.clone(),
        occurrence,
        at: moment.at,
      });
    }
  }
  items.sort_by(|a, b| (a.at, &a.event_id).cmp(&(b.at, &b.event_id)));
  Ok(Json(Page { items, more: false }))
}

pub(super) async fn beats(
  State(served): State<Served>,
  headers: HeaderMap,
) -> Answer<Json<crate::wire::Beat>> {
  unit_calls(
    &served.app,
    &headers,
    relations::EDITOR,
    relations::BEAT,
    ApiError::forbidden("A beat is run by a unit or the service token, never by the console.")
      .who_may("the service token, or a key holding `editor` on the beat")
      .next("Leave the beat to the deployment's minute schedule."),
  )
  .await?;
  if let Some(reason) = served.app.unready() {
    return Err(ApiError::not_ready(reason));
  }
  alarms::beat(&served.app).await.map(Json)
}
