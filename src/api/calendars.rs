//! The calendar routes: a realm's calendars listed, made, changed and retired (`docs/api.md`).

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Json, Response};
use serde_json::json;

use super::{
  Answer, Asked, Named, Served, actor, asked, body, calendar_memory, held, json_answer, one_line, query,
};
use crate::app::App;
use crate::cache::RealmKey;
use crate::error::ApiError;
use crate::model::{
  CALENDAR_TYPE, Memory, calendar_key, calendar_labels, calendar_of, fresh_id, hidden_accounts, now_ms,
};
use crate::relations;
use crate::wire::{AccountQuery, Calendar, CalendarChange, Color, NewCalendar, Page, Tell, Writers};

/// Whether the caller changes or retires an organization calendar: the relation store's `owner` or `admin` on it.
async fn may_set(app: &App, asked: &Asked, calendar: &str) -> Answer<()> {
  let Some(company) = asked.company() else {
    return Ok(());
  };
  let object = relations::calendar_object(company, calendar);
  if relations::holds_any(app, asked.account.as_deref(), &[relations::OWNER, relations::ADMIN], &object)
    .await?
  {
    return Ok(());
  }
  Err(
    ApiError::not_a_writer("This caller does not own or govern this calendar.")
      .who_may("the calendar's owner, and those the account service's relations let govern it")
      .next("Ask the calendar's owner to change it."),
  )
}

/// The relations an organization calendar stands in, written: its creator owns it and its company holds what
/// its `writers` gives.
async fn record_calendar(app: &App, asked: &Asked, calendar: &Calendar) -> Answer<()> {
  if let Some(company) = asked.company() {
    relations::write_all(
      app,
      &relations::calendar_tuples(company, &calendar.id, &calendar.creator, calendar.writers),
    )
    .await?;
  }
  Ok(())
}

async fn write_calendar(app: &Arc<App>, asked: &Asked, brain: i64, calendar: &Calendar) -> Answer<Memory> {
  let body = json!({
    "key": calendar_key(&calendar.id),
    "type": CALENDAR_TYPE,
    "text": calendar.name,
    "actorName": actor(asked)?,
    "labels": calendar_labels(calendar, &[]),
  });
  record_calendar(app, asked, calendar).await?;
  let written = app.brain()?.write(brain, &body).await?;
  app.take_in(&asked.realm, &written);
  Ok(written)
}

/// The calendar a realm is given where its brain holds no live one.
async fn first_calendar(app: &Arc<App>, asked: &Asked, brain: i64) -> Answer<()> {
  let (id, name, color) = match asked.realm {
    RealmKey::Mine(_) => ("mine", app.settings.calendars.mine_name.clone(), Color::Primary),
    _ => ("organization", app.settings.calendars.organization_name.clone(), Color::Info),
  };
  let organization = asked.realm.organization();
  let calendar = Calendar {
    id: id.to_owned(),
    realm: asked.realm.realm(),
    company: asked.realm.company(),
    name,
    color,
    writers: organization.then_some(Writers::Creator),
    tell: organization.then_some(Tell::Creator),
    hidden: false,
    creator: asked.author()?,
    created_at: now_ms(),
  };
  match write_calendar(app, asked, brain, &calendar).await {
    Ok(_) => Ok(()),
    Err(refused) if refused.error.contains("409") => {
      for memory in app.brain()?.memories(brain, CALENDAR_TYPE).await? {
        app.take_in(&asked.realm, &memory);
      }
      Ok(())
    }
    Err(refused) => Err(refused),
  }
}

pub(super) async fn list_calendars(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(realm): Path<String>,
  given: Result<Query<AccountQuery>, QueryRejection>,
) -> Answer<Json<Page<Calendar>>> {
  let app = &served.app;
  let given = query(given)?;
  let asked =
    asked(app, &headers, &realm, Named::of(given.account, given.holder_name, given.company)).await?;
  if asked.realm == RealmKey::NoCompany {
    return Ok(Json(Page {
      items: Vec::new(),
      more: false,
    }));
  }
  // A realm the caller does not write in is read as it stands: nothing is made in it.
  let Some(brain) = app.realm(&asked.realm, asked.writes).await? else {
    return Ok(Json(Page {
      items: Vec::new(),
      more: false,
    }));
  };
  if asked.writes && held(app, &asked.realm).0.is_empty() {
    first_calendar(app, &asked, brain).await?;
  }
  let mut calendars: Vec<Calendar> = held(app, &asked.realm)
    .0
    .iter()
    .map(|memory| calendar_of(memory, asked.realm.realm(), asked.realm.company(), asked.account.as_deref()))
    .collect::<Answer<_>>()?;
  calendars.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
  Ok(Json(Page {
    items: calendars,
    more: false,
  }))
}

pub(super) async fn create_calendar(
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
  let new: NewCalendar = body(&bytes)?;
  let organization = asked.realm.organization();
  if let Some(company) = asked.company()
    && !relations::holds_any(
      app,
      asked.account.as_deref(),
      &[relations::ADMIN],
      &relations::company_object(company),
    )
    .await?
  {
    return Err(
      ApiError::not_a_writer("Only those who govern the company make an organization calendar.")
        .who_may("those the account service's relations let govern the company")
        .next("Make the calendar in your own realm, or ask the company's head to make it."),
    );
  }
  let calendar = Calendar {
    id: fresh_id(),
    realm: asked.realm.realm(),
    company: asked.realm.company(),
    name: one_line(&new.name, "name")?,
    color: new.color,
    writers: organization.then(|| new.writers.unwrap_or(Writers::Creator)),
    tell: organization.then(|| new.tell.unwrap_or(Tell::Creator)),
    hidden: false,
    creator: asked.author()?,
    created_at: now_ms(),
  };
  let brain = app.made_brain(&asked.realm).await?;
  let written = write_calendar(app, &asked, brain, &calendar).await?;
  let answer = calendar_of(&written, asked.realm.realm(), asked.realm.company(), asked.account.as_deref())?;
  Ok(json_answer(StatusCode::CREATED, answer))
}

pub(super) async fn change_calendar(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<AccountQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Json<Calendar>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked(app, &headers, &realm, named).await?.for_writing()?;
  let change: CalendarChange = body(&bytes)?;
  let brain = app.realm(&asked.realm, false).await?;
  let (Some(brain), Some(memory)) = (brain, calendar_memory(app, &asked.realm, &id)) else {
    return Err(ApiError::not_found(format!("The realm holds no live calendar {id}.")));
  };
  let standing =
    calendar_of(&memory, asked.realm.realm(), asked.realm.company(), asked.account.as_deref())?;
  let mut next = standing.clone();
  if change.name.is_some() || change.color.is_some() || change.writers.is_some() || change.tell.is_some() {
    may_set(app, &asked, &standing.id).await?;
  }
  if let Some(name) = &change.name {
    next.name = one_line(name, "name")?;
  }
  if let Some(color) = change.color {
    next.color = color;
  }
  if asked.realm.organization() {
    next.writers = change.writers.or(next.writers);
    next.tell = change.tell.or(next.tell);
  }
  let mut hidden = hidden_accounts(&memory);
  if let Some(hide) = change.hidden {
    let account = asked
      .account
      .clone()
      .ok_or_else(|| ApiError::no_account("A hidden mark is an account's own."))?;
    hidden.retain(|key| *key != account);
    if hide {
      hidden.push(account);
    }
  }
  let labels = calendar_labels(&next, &hidden);
  if labels == memory.labels && next.name == memory.text {
    return Ok(Json(standing));
  }
  if let Some(company) = asked.company()
    && let Some(unit) = relations::unit(company)
    && next.writers != standing.writers
  {
    let object = relations::calendar_object(company, &standing.id);
    if let Some(relation) = standing.writers.and_then(relations::writers_relation) {
      relations::remove(app, &relations::Tuple::new(unit.clone(), relation, object.clone())).await?;
    }
    if let Some(relation) = next.writers.and_then(relations::writers_relation) {
      relations::write(app, &relations::Tuple::new(unit, relation, object)).await?;
    }
  }
  let body = json!({ "actorName": actor(&asked)?, "text": next.name, "labels": labels });
  let written = app.brain()?.version(brain, memory.id, &body).await?;
  app.take_in(&asked.realm, &written);
  calendar_of(&written, asked.realm.realm(), asked.realm.company(), asked.account.as_deref()).map(Json)
}

pub(super) async fn retire_calendar(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<AccountQuery>, QueryRejection>,
) -> Answer<StatusCode> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked(app, &headers, &realm, named).await?.for_writing()?;
  let brain = app.realm(&asked.realm, false).await?;
  let (Some(brain), Some(memory)) = (brain, calendar_memory(app, &asked.realm, &id)) else {
    return Err(ApiError::not_found(format!("The realm holds no live calendar {id}.")));
  };
  let standing = calendar_of(&memory, asked.realm.realm(), asked.realm.company(), None)?;
  may_set(app, &asked, &standing.id).await?;
  let calls = app.brain()?;
  let actor = actor(&asked)?;
  let moved = calls.done(brain, memory.id, &actor, "retired").await?;
  app.take_in(&asked.realm, &moved);
  for event in held(app, &asked.realm).1.into_iter().filter(|event| event.label("calendar") == id) {
    let moved = calls.done(brain, event.id, &actor, "retired with its calendar").await?;
    app.take_in(&asked.realm, &moved);
  }
  Ok(StatusCode::NO_CONTENT)
}
