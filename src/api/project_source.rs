//! The calendar as a project's source (`docs/api.md`, 「As a project's source」): the three reads bmo-project's
//! source contract asks, each for the reader `Owner-Key` names on a service-token or unit-key call, over the events that reader
//! reads — their own realm's and their company's.

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Json;
use axum::routing::{get, post};
use chrono::{Duration, Local};
use serde::Deserialize;
use serde_json::{Value, json};

use super::events::rows;
use super::{
  Answer, Credential, Named, Served, asked, credential, event_answer, event_memory, header_text, held,
  key_holds, key_refused, query, span,
};
use crate::error::ApiError;
use crate::relations;
use crate::wire::Event;

/// The one kind of thing the calendar lets a project link.
const KIND: &str = "event";
/// The realms a reader reads, in the order a find answers them.
const REALMS: [&str; 2] = ["mine", "organization"];
/// The most a find answers.
const FIND_MOST: usize = 50;

pub(super) fn routes() -> Router<Served> {
  Router::new()
    .route("/project-source/find", get(find))
    .route("/project-source/resolve", post(resolve))
    .route("/project-source/read", get(read))
}

/// The reader a source call names: the service token, or a key holding the screens for the reader, and the
/// reader's account in `Owner-Key`.
async fn reader(served: &Served, headers: &HeaderMap) -> Answer<String> {
  let credential = credential(&served.app, headers)?;
  if credential == Credential::Console {
    return Err(
      ApiError::forbidden(
        "A project source read takes the service token or a unit's key, never the console's.",
      )
      .who_may("the service token, or a key holding the screens for the reader")
      .next("Call with the service token or the unit's key, and the reader in Owner-Key."),
    );
  }
  let reader = header_text(headers, "owner-key")
    .filter(|key| key.chars().count() <= 200)
    .map(str::to_owned)
    .ok_or_else(|| ApiError::forbidden("The call names no reader in Owner-Key."))?;
  if let Credential::Key(key) = credential
    && !key_holds(&served.app, &key, relations::VIEWER, relations::SCREENS, Some(&reader)).await?
  {
    return Err(key_refused(&format!("viewer on {} for the reader", relations::SCREENS)));
  }
  Ok(reader)
}

/// The event `id` of `realm` as the reader reads it, none where the reader reads no such live event.
async fn event_of(
  served: &Served,
  headers: &HeaderMap,
  reader: &str,
  realm: &str,
  id: &str,
) -> Answer<Option<Event>> {
  let app = &served.app;
  let Ok(asked) = asked(app, headers, realm, Named::of(Some(reader.to_owned()), None, None)).await else {
    return Ok(None);
  };
  let brain = app.realm(&asked.realm, false).await?;
  let (Some(brain), Some(memory)) = (brain, event_memory(app, &asked.realm, id)) else {
    return Ok(None);
  };
  event_answer(app, brain, &asked.realm, &memory).map(Some)
}

fn parts(reference: &str) -> Option<(&str, &str)> {
  reference.split_once(':').filter(|(realm, id)| REALMS.contains(realm) && !id.is_empty())
}

/// The console path that opens the day an event starts on.
fn path_of(event: &Event) -> String {
  let day = event.start.get(..10).unwrap_or(&event.start);
  format!("/calendar/day/{day}")
}

fn when(event: &Event) -> String {
  if event.all_day {
    event.start.get(..10).unwrap_or(&event.start).to_owned()
  } else {
    format!("{} – {}", event.start.replace('T', " "), event.end.replace('T', " "))
  }
}

#[derive(Debug, Deserialize)]
struct FindQuery {
  kind: Option<String>,
  q: Option<String>,
  limit: Option<usize>,
}

/// `GET /project-source/find`: the reader's events of the month behind and the two ahead whose titles hold the words,
/// by start.
async fn find(
  State(served): State<Served>,
  headers: HeaderMap,
  given: Result<Query<FindQuery>, QueryRejection>,
) -> Answer<Json<Value>> {
  let reader = reader(&served, &headers).await?;
  let given = query(given)?;
  if given.kind.as_deref().is_some_and(|kind| kind != KIND) {
    return Ok(Json(json!({ "items": [] })));
  }
  let words = given.q.unwrap_or_default().to_lowercase();
  let now = Local::now().naive_local();
  let format = "%Y-%m-%dT%H:%M:%S";
  let (low, high) = span(
    &(now - Duration::days(30)).format(format).to_string(),
    &(now + Duration::days(60)).format(format).to_string(),
  )?;
  let app = &served.app;
  let mut found: Vec<(String, Event)> = Vec::new();
  for realm in REALMS {
    let Ok(asked) = asked(app, &headers, realm, Named::of(Some(reader.clone()), None, None)).await else {
      continue;
    };
    let Some(brain) = app.realm(&asked.realm, false).await? else { continue };
    for memory in held(app, &asked.realm).1 {
      let event = event_answer(app, brain, &asked.realm, &memory)?;
      if !event.title.to_lowercase().contains(&words) {
        continue;
      }
      if let Some(first) = rows(&event, &memory, low, high).into_iter().next() {
        found.push((realm.to_owned(), first));
      }
    }
  }
  found.sort_by(|(_, a), (_, b)| a.start.cmp(&b.start));
  let limit = given.limit.unwrap_or(20).clamp(1, FIND_MOST);
  let items: Vec<Value> = found
    .into_iter()
    .take(limit)
    .map(|(realm, event)| json!({ "ref": format!("{realm}:{}", event.id), "title": event.title, "summary": when(&event) }))
    .collect();
  Ok(Json(json!({ "items": items })))
}

#[derive(Debug, Deserialize)]
struct Resolving {
  refs: Vec<String>,
}

/// `POST /project-source/resolve`: each event as the reader reads it — `ok` with its title, its time and the day
/// that opens it — or `gone` where the reader reads no such live event.
async fn resolve(
  State(served): State<Served>,
  headers: HeaderMap,
  Json(body): Json<Resolving>,
) -> Answer<Json<Value>> {
  let reader = reader(&served, &headers).await?;
  let mut items = Vec::new();
  for reference in body.refs.iter().take(200) {
    let event = match parts(reference) {
      Some((realm, id)) => event_of(&served, &headers, &reader, realm, id).await?,
      None => None,
    };
    items.push(match event {
      Some(event) => json!({
        "ref": reference,
        "state": "ok",
        "title": event.title,
        "icon": "i-material-symbols-event-outline",
        "summary": when(&event),
        "changedAt": event.changed_at,
        "path": path_of(&event),
      }),
      None => json!({ "ref": reference, "state": "gone" }),
    });
  }
  Ok(Json(json!({ "items": items })))
}

#[derive(Debug, Deserialize)]
struct ReadQuery {
  #[serde(rename = "ref")]
  reference: String,
}

/// `GET /project-source/read`: the event as text, its title, its time and its description.
async fn read(
  State(served): State<Served>,
  headers: HeaderMap,
  given: Result<Query<ReadQuery>, QueryRejection>,
) -> Answer<Json<Value>> {
  let reader = reader(&served, &headers).await?;
  let given = query(given)?;
  let missing = || ApiError::not_found("The reader reads no such live event.");
  let (realm, id) = parts(&given.reference).ok_or_else(missing)?;
  let event = event_of(&served, &headers, &reader, realm, id).await?.ok_or_else(missing)?;
  let text = format!("# {}\n\n{}\n\n{}", event.title, when(&event), event.description)
    .trim_end()
    .to_owned();
  Ok(Json(json!({ "text": text, "truncated": false })))
}
