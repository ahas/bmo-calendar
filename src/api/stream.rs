//! The event stream: who reads it, what each reader is given, live or paged (`docs/api.md`).

use std::sync::Arc;
use std::time::Duration;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event as Sent, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use futures_util::{StreamExt, stream};
use serde_json::json;

use super::{
  Answer, Caller, Credential, Served, caller, credential, header_text, key_holds, keyed_writes, own_realm,
  query,
};
use crate::app::App;
use crate::error::ApiError;
use crate::events::{Record, Scope};
use crate::relations;
use crate::wire::{EventsQuery, Page};

/// How often a comment line keeps a stream open.
const KEEP_OPEN: Duration = Duration::from_secs(15);

fn sent(event: &crate::wire::StreamEvent) -> Result<Sent, axum::Error> {
  Sent::default()
    .event(event.kind.clone())
    .id(event.id.to_string())
    .json_data(event)
    .inspect_err(|why| {
      eprintln!("bmo-calendar: event {} does not render, so its stream ends: {why}", event.id)
    })
}

/// What one reader of the event stream is given: the kinds it asks for, of every reader's events, its own
/// account's, and a company's where the relation store gives it `viewer` on the company's realm, asked once
/// for each company the stream meets. A check the store does not answer gives nothing.
struct Sight {
  app: Arc<App>,
  reader: Option<String>,
  /// Whether the reader is given every event: the platform's own read, which the relation store allows.
  everything: bool,
  kinds: Option<Vec<String>>,
  companies: std::collections::HashMap<String, bool>,
}

impl Sight {
  async fn sees(&mut self, record: &Record) -> bool {
    if self.kinds.as_ref().is_some_and(|kinds| !kinds.contains(&record.event.kind)) {
      return false;
    }
    if self.everything {
      return true;
    }
    match &record.scope {
      Scope::Everyone => true,
      Scope::Account(account) => self.reader.as_deref() == Some(account.as_str()),
      Scope::Company(company) => {
        if let Some(seen) = self.companies.get(company) {
          return *seen;
        }
        // The realm's own relation is written before it is asked, as every other read of a company does.
        if own_realm(&self.app, company).await.is_err() {
          return false;
        }
        let object = relations::company_object(company);
        match relations::holds_any(&self.app, self.reader.as_deref(), &[relations::VIEWER], &object).await {
          Ok(seen) => {
            self.companies.insert(company.clone(), seen);
            seen
          }
          Err(_) => false,
        }
      }
    }
  }
}

/// The caller of the event stream, and whether it is given every event. A console call naming an `Owner-Key` is
/// that person's own reading, allowed where the relation store says the person owns their own account realm and
/// refused 403 where it does not or the account service does not answer; no role it carries is read. A console call naming no `Owner-Key`
/// is the platform's own read for nobody signed in: it is given every event where the relation store says
/// `system:root` views the stream, and is refused where it does not or does not answer; no role it carries is
/// read.
async fn stream_caller(app: &App, headers: &HeaderMap) -> Answer<(Caller, bool)> {
  let credential = credential(app, headers)?;
  let platform_reads = || {
    let caller = Caller {
      service: false,
      key: None,
      holder: None,
      via: None,
    };
    (caller, true)
  };
  let keyed_reads_stream = match &credential {
    Credential::Key(key) if !headers.contains_key("owner-key") => {
      key_holds(app, key, relations::VIEWER, relations::STREAM_OBJECT, None).await?
    }
    _ => false,
  };
  if keyed_reads_stream {
    return Ok(platform_reads());
  }
  if credential == Credential::Console && !headers.contains_key("owner-key") {
    if !relations::platform_reads_stream(app).await.unwrap_or(false) {
      return Err(
        ApiError::forbidden("The platform holds no relation to read the event stream.")
          .who_may(
            "the console, once the platform is a viewer of the stream; or for a person, with their key",
          )
          .next("Call with the signed-in person's account key in Owner-Key."),
      );
    }
    return Ok(platform_reads());
  }
  let caller = caller(app, headers, None, None)?;
  if caller.via.is_some() {
    // A unit's key reads the stream for the person it names alone, as the console's reader does.
    keyed_writes(app, &caller, caller.key.as_deref()).await?;
  }
  if let Some(key) = caller.key.as_deref().filter(|_| !caller.service)
    && !relations::owns_own_account(app, key).await.unwrap_or(false)
  {
    return Err(
      ApiError::forbidden("The account named in Owner-Key holds no relation the event stream gives it.")
        .who_may("a person the account service names, with their own key")
        .next("Call with the signed-in person's account key in Owner-Key."),
    );
  }
  Ok((caller, false))
}

pub(super) async fn events(
  State(served): State<Served>,
  headers: HeaderMap,
  given: Result<Query<EventsQuery>, QueryRejection>,
) -> Answer<Response> {
  let app = Arc::clone(&served.app);
  let given = query(given)?;
  let (caller, everything) = stream_caller(&app, &headers).await?;
  let resumed = header_text(&headers, "last-event-id")
    .map(|id| {
      id.parse::<i64>()
        .map_err(|_| ApiError::bad_request("Last-Event-ID is the number of an event."))
    })
    .transpose()?;
  let after = resumed.or(given.after);
  let kinds: Option<Vec<String>> = given
    .kinds
    .as_deref()
    .map(|kinds| kinds.split(',').map(str::trim).map(str::to_owned).collect());
  let sight = Arc::new(tokio::sync::Mutex::new(Sight {
    app: Arc::clone(&app),
    reader: caller.key.clone(),
    everything,
    kinds,
    companies: std::collections::HashMap::new(),
  }));
  let paged = header_text(&headers, "accept").is_some_and(|accepted| accepted.contains("application/json"));
  if paged {
    let limit = given.limit.unwrap_or(50);
    if !(1..=500).contains(&limit) {
      return Err(ApiError::bad_request("limit is 1 to 500"));
    }
    let (records, gone) = app.events.after(after.unwrap_or(app.events.first()));
    if gone && after.is_some() {
      return Err(ApiError::gone(
        "The events after that number are no longer kept; read the collections again.",
      ));
    }
    let mut seen = Vec::new();
    let mut sight = sight.lock().await;
    for record in records {
      if sight.sees(&record).await {
        seen.push(record);
      }
    }
    let records = seen;
    let more = records.len() > limit as usize;
    let items = records.into_iter().take(limit as usize).map(|record| record.event).collect();
    return Ok(Json(json!(Page::<crate::wire::StreamEvent> { items, more })).into_response());
  }
  let live = app.events.subscribe();
  let backlog = match after {
    Some(after) => {
      let (records, gone) = app.events.after(after);
      if gone {
        return Err(ApiError::gone(
          "The events after that number are no longer kept; read the collections again.",
        ));
      }
      records
    }
    None => Vec::new(),
  };
  let cursor = backlog
    .last()
    .map(|record| record.event.id)
    .or(after)
    .unwrap_or_else(|| app.events.latest());
  let backlog = stream::iter(backlog);
  let live = stream::unfold((live, cursor), |(mut live, cursor)| async move {
    loop {
      match live.recv().await {
        Ok(record) if record.event.id > cursor => {
          let id = record.event.id;
          return Some((record, (live, id)));
        }
        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
        Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
      }
    }
  });
  let stream = backlog
    .chain(live)
    .filter(move |record| {
      let sight = Arc::clone(&sight);
      let record = record.clone();
      async move { sight.lock().await.sees(&record).await }
    })
    .map(|record| sent(&record.event))
    .take_until(app.events.stopped());
  Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(KEEP_OPEN)).into_response())
}
