//! The companies (`docs/design.md`, 「Two realms, kept apart」, 「The move into companies」; `docs/api.md`,
//! 「Companies」): the companies a caller reads, and the one move at start of the organization's calendars and
//! events from the platform's own brain into the brains of their creators' companies.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::Json;
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;
use serde_json::json;

use crate::api::{Answer, Named, Served, asked_organization, caller, own_realm, query};
use crate::app::App;
use crate::cache::RealmKey;
use crate::error::ApiError;
use crate::model::{CALENDAR_TYPE, MIGRATION_TYPE, Memory};
use crate::peers;
use crate::realm::PLATFORM;
use crate::relations;
use crate::wire::{AccountQuery, Company, Page};

/// The key the record of the move is kept under in the platform's brain.
pub const MOVE_KEY: &str = "migration:company-realms";

/// The name the move writes under.
const ACTOR: &str = "calendar";

/// The routes of the companies and of a company's picture, under the same guard as the screens' others.
pub fn routes() -> Router<Served> {
  Router::new()
    .route("/{realm}/companies", get(list_companies))
    .route("/units/{unit}/picture", get(unit_picture))
}

async fn list_companies(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(realm): Path<String>,
  given: Result<Query<AccountQuery>, QueryRejection>,
) -> Answer<Json<Page<Company>>> {
  let app = &served.app;
  let given = query(given)?;
  let asked =
    asked_organization(app, &headers, &realm, Named::of(given.account, given.holder_name, None)).await?;
  let Some(subject) = asked.account.as_deref().and_then(relations::user) else {
    return Ok(Json(Page {
      items: Vec::new(),
      more: false,
    }));
  };
  let own = match asked.account.as_deref() {
    Some(account) => peers::company_of(&app.http, &app.settings, account).await?,
    None => None,
  };
  // The companies the calendar keeps a realm for, the caller's own and the platform's own among them; which
  // of them it reads, writes in and governs is the relation store's to say.
  let mut candidates: BTreeSet<String> = BTreeSet::new();
  for realm in app.cache().realms.keys() {
    if let RealmKey::Company(company) = realm {
      candidates.insert(company.clone());
    }
  }
  if let Some(own) = &own {
    candidates.insert(own.id.clone());
  }
  candidates.insert(PLATFORM.to_owned());
  for company in &candidates {
    own_realm(app, company).await?;
  }
  let candidates: Vec<String> = candidates.into_iter().collect();
  const ASKED: [&str; 3] = [relations::VIEWER, relations::EDITOR, relations::ADMIN];
  let checks: Vec<relations::Tuple> = candidates
    .iter()
    .flat_map(|company| {
      let object = relations::company_object(company);
      let subject = subject.clone();
      ASKED
        .iter()
        .map(move |relation| relations::Tuple::new(subject.clone(), relation, object.clone()))
    })
    .collect();
  let answers = relations::checks(app, &checks).await?;
  let mut items: Vec<Company> = Vec::new();
  let mut platform = None;
  for (company, held) in candidates.iter().zip(answers.chunks(ASKED.len())) {
    if !held.first().copied().unwrap_or(false) {
      continue;
    }
    let ours = company != PLATFORM;
    let writes = ours && held.get(1).copied().unwrap_or(false);
    let manages = ours && held.get(2).copied().unwrap_or(false);
    if !ours {
      platform = Some(Company {
        id: PLATFORM.to_owned(),
        name: app.settings.calendars.platform_name.clone(),
        // The platform's own realm is the calendar's, no company's unit; it keeps no picture.
        picture: None,
        own: false,
        writes,
        manages,
      });
      continue;
    }
    let is_own = own.as_ref().is_some_and(|own| own.id == *company);
    let named = match &own {
      Some(own) if is_own => own.clone(),
      _ => peers::company(&app.http, &app.settings, company).await?.ok_or_else(|| {
        ApiError::upstream(format!("The account service holds no company {company}, whose realm is read."))
      })?,
    };
    items.push(Company {
      id: company.clone(),
      name: named.name,
      picture: named.picture,
      own: is_own,
      writes,
      manages,
    });
  }
  items.sort_by(|a, b| (!a.own, &a.name, &a.id).cmp(&(!b.own, &b.name, &b.id)));
  items.extend(platform);
  Ok(Json(Page { items, more: false }))
}

/// The moment a picture's address names, where the address carries one.
#[derive(Deserialize)]
struct PictureQuery {
  v: Option<String>,
}

/// A company's picture as the account service keeps it, served to the screens that list or choose companies
/// through the console's relay (`docs/api.md`, 「Companies」): the bytes as they came, kept under the moment the
/// address names. 404 where the company does not stand, keeps no picture, or is no company the reader reads:
/// the relation store's `viewer` on the company's realm, as the companies list asks it.
async fn unit_picture(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(unit): Path<String>,
  given: Result<Query<PictureQuery>, QueryRejection>,
) -> Answer<Response> {
  let app = &served.app;
  let given = query(given)?;
  let caller = caller(app, &headers, None, None)?;
  crate::api::keyed_writes(app, &caller, caller.key.as_deref()).await?;
  let company = peers::unit_company(&app.http, &app.settings, &unit)
    .await?
    .ok_or_else(|| ApiError::not_found("company"))?;
  own_realm(app, &company).await?;
  let reads = relations::holds_any(
    app,
    caller.key.as_deref(),
    &[relations::VIEWER],
    &relations::company_object(&company),
  )
  .await?;
  if !reads {
    return Err(ApiError::not_found("company"));
  }
  let Some((bytes, kind)) = peers::picture(&app.http, &app.settings, &unit).await? else {
    return Err(ApiError::not_found("picture"));
  };
  // The address changes as the picture does, so what the moment names is kept for good; what carries no moment
  // is asked of the service every time.
  let cache = if given.v.is_some() {
    "private, max-age=604800, immutable"
  } else {
    "private, no-cache"
  };
  Ok(
    Response::builder()
      .header(header::CONTENT_TYPE, kind)
      .header(header::CACHE_CONTROL, cache)
      .body(Body::from(bytes))
      .expect("a picture response always builds"),
  )
}

// ---------------------------------------------------------------------------------------------------------
// The move into companies

/// What the move did, as its record keeps it.
#[derive(Default)]
struct Moved {
  events: usize,
  calendars: usize,
  events_stayed: usize,
  calendars_stayed: usize,
}

/// The live memories of a type a realm holds now.
fn held(app: &App, realm: &RealmKey, calendars: bool) -> Vec<Memory> {
  let cache = app.cache();
  cache
    .realms
    .get(realm)
    .map(|held| {
      let map = if calendars { &held.calendars } else { &held.events };
      map.values().cloned().collect()
    })
    .unwrap_or_default()
}

/// Whether a company's realm holds a live memory at a key.
fn holds(app: &App, realm: &RealmKey, memory: &Memory) -> bool {
  let Some(id) = memory.own_id() else {
    return false;
  };
  let calendars = memory.kind == CALENDAR_TYPE;
  held(app, realm, calendars).iter().any(|standing| standing.own_id() == Some(id))
}

/// A memory written in a company's brain as it stands in the platform's: its type, key, words, labels and
/// `validFrom`; nothing where the company already holds it live.
async fn copy(app: &Arc<App>, realm: &RealmKey, memory: &Memory) -> Result<(), ApiError> {
  if holds(app, realm, memory) {
    return Ok(());
  }
  let brain = app
    .realm_brain(realm, true)
    .await?
    .ok_or_else(|| ApiError::failed("no brain was made"))?;
  let body = json!({
    "key": memory.key,
    "type": memory.kind,
    "text": memory.text,
    "validFrom": memory.valid_from,
    "actorName": ACTOR,
    "labels": memory.labels,
  });
  let written = app.brain()?.write(brain, &body).await?;
  app.take_in(realm, &written);
  Ok(())
}

/// The company an account stands in, asked once for each account.
async fn company(
  app: &App,
  known: &mut HashMap<String, Option<String>>,
  account: &str,
) -> Result<Option<String>, ApiError> {
  if account.is_empty() {
    return Ok(None);
  }
  if let Some(company) = known.get(account) {
    return Ok(company.clone());
  }
  let company = peers::company_of(&app.http, &app.settings, account).await?.map(|company| company.id);
  known.insert(account.to_owned(), company.clone());
  Ok(company)
}

/// The move into companies, once: each live organization event of the platform's brain goes to its creator's
/// company with its told marks, each calendar to its creator's company and to every company one of its events
/// went to, and the record is written, the platform's brain made for it where none stands, so whatever the
/// platform's own realm comes to hold later is never moved. A start that finds the record moves nothing.
pub async fn migrate(app: &Arc<App>) -> Result<(), ApiError> {
  let platform = app
    .realm_brain(&RealmKey::Platform, true)
    .await?
    .ok_or_else(|| ApiError::failed("no brain was made"))?;
  let calls = app.brain()?;
  if calls
    .memories(platform, MIGRATION_TYPE)
    .await?
    .iter()
    .any(|memory| memory.key.as_deref() == Some(MOVE_KEY))
  {
    return Ok(());
  }
  let mut known: HashMap<String, Option<String>> = HashMap::new();
  let mut moved = Moved::default();
  let calendars = held(app, &RealmKey::Platform, true);
  let mut wanted: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  for calendar in &calendars {
    if let Some(company) = company(app, &mut known, calendar.label("creator")).await? {
      wanted
        .entry(calendar.own_id().unwrap_or_default().to_owned())
        .or_default()
        .insert(company);
    }
  }
  for event in held(app, &RealmKey::Platform, false) {
    let Some(company) = company(app, &mut known, event.label("creator")).await? else {
      moved.events_stayed += 1;
      continue;
    };
    let realm = RealmKey::Company(company.clone());
    let calendar_id = event.label("calendar");
    if let Some(calendar) = calendars.iter().find(|calendar| calendar.own_id() == Some(calendar_id)) {
      copy(app, &realm, calendar).await?;
      wanted.entry(calendar_id.to_owned()).or_default().insert(company.clone());
    }
    copy(app, &realm, &event).await?;
    let to = app
      .realm_brain(&realm, false)
      .await?
      .ok_or_else(|| ApiError::failed("no brain was made"))?;
    let event_id = event.own_id().unwrap_or_default();
    app.store.copy_told(platform, to, event_id).map_err(ApiError::failed)?;
    let reason = format!("moved to company {company}");
    let closed = calls.done(platform, event.id, ACTOR, &reason).await?;
    app.take_in(&RealmKey::Platform, &closed);
    moved.events += 1;
  }
  let staying: BTreeSet<String> = held(app, &RealmKey::Platform, false)
    .iter()
    .map(|event| event.label("calendar").to_owned())
    .collect();
  for calendar in &calendars {
    let id = calendar.own_id().unwrap_or_default();
    let companies = wanted.get(id).cloned().unwrap_or_default();
    for company in &companies {
      copy(app, &RealmKey::Company(company.clone()), calendar).await?;
    }
    if companies.is_empty() || staying.contains(id) {
      moved.calendars_stayed += 1;
      continue;
    }
    let reason = format!("moved to companies {}", companies.into_iter().collect::<Vec<_>>().join(","));
    let closed = calls.done(platform, calendar.id, ACTOR, &reason).await?;
    app.take_in(&RealmKey::Platform, &closed);
    moved.calendars += 1;
  }
  let record = json!({
    "key": MOVE_KEY,
    "type": MIGRATION_TYPE,
    "text": "The organization's calendars and events stand in their companies' realms.",
    "actorName": ACTOR,
    "labels": {
      "movedEvents": moved.events.to_string(),
      "movedCalendars": moved.calendars.to_string(),
      "stayedEvents": moved.events_stayed.to_string(),
      "stayedCalendars": moved.calendars_stayed.to_string(),
    },
  });
  calls.write(platform, &record).await?;
  Ok(())
}
