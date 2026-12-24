//! The routes (`docs/api.md`): the router, who calls (the service token, a unit's key, or the console's
//! credential with the reader's key), the realms and the health. The calendars, the events with their alarms
//! and the beat, the event stream and the reads as a project's source stand in the modules under this one.

mod calendars;
mod events;
mod project_source;
mod stream;

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use bmo_console_face::ConsoleFace;
use chrono::{Duration, NaiveDateTime};
use serde::de::DeserializeOwned;

use crate::app::App;
use crate::cache::RealmKey;
use crate::error::ApiError;
use crate::model::{Memory, event_of, is_occurrence, parse_local, valid_id};
use crate::peers;
use crate::realm::PLATFORM;
use crate::relations;
use crate::schedules;
use crate::wire::{Event, Health, Realm, Repeat};

/// The longest span a read takes, in days.
pub const SPAN_DAYS: i64 = 92;

pub(crate) type Answer<T> = Result<T, ApiError>;

/// The service as the routes see it: its state and its console face, where one is built.
#[derive(Clone)]
pub struct Served {
  pub app: Arc<App>,
  pub face: Option<ConsoleFace>,
}

/// Every route, the unknown ones answered `no-route`: the service's own (the event stream among them, which
/// judges its console caller itself), the screens' ones under the console face's guard, and the face's own.
pub fn router(served: Served) -> Router {
  let screens = Router::new()
    .route("/{realm}/calendars", get(calendars::list_calendars).post(calendars::create_calendar))
    .route(
      "/{realm}/calendars/{calendarId}",
      axum::routing::patch(calendars::change_calendar).delete(calendars::retire_calendar),
    )
    .merge(project_source::routes())
    .route("/{realm}/events", get(events::list_events).post(events::create_event))
    .route(
      "/{realm}/events/{eventId}",
      get(events::read_event).patch(events::change_event).delete(events::cancel_event),
    )
    .route("/{realm}/events/{eventId}/alarm-handover", post(events::hand_alarm_over))
    .route("/{realm}/alarms", get(events::list_alarms))
    .merge(schedules::routes())
    .merge(crate::bookings::routes())
    .merge(crate::companies::routes());
  let mut routes = Router::new()
    .route("/health", get(health))
    .route("/beats", post(events::beats))
    .route("/events", get(stream::events))
    .merge(crate::outlook::routes())
    .merge(crate::removal::routes());
  match &served.face {
    Some(face) => routes = routes.merge(face.guard_screens(screens)).merge(face.router()),
    None => routes = routes.merge(screens),
  }
  routes
    .fallback(|| async { ApiError::no_route() })
    .method_not_allowed_fallback(|| async { ApiError::no_route() })
    .with_state(served)
}

/// Who calls.
#[derive(Clone, Debug)]
pub(crate) struct Caller {
  /// A caller of its own account naming, on the service token or on a unit's key with no `Owner-Key`, rather
  /// than a reader's.
  pub(crate) service: bool,
  /// The account the call names: the reader's key, or the `account` of a service call.
  pub(crate) key: Option<String>,
  /// The tool session's holder a service call names.
  pub(crate) holder: Option<String>,
  /// The key the call is made under, where it is a unit's own and no token: the account service answers for it
  /// the person the call acts for, once that person is known.
  pub(crate) via: Option<String>,
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
  headers
    .get(header::AUTHORIZATION)?
    .to_str()
    .ok()?
    .strip_prefix("Bearer ")
    .map(str::trim)
}

pub(crate) fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
  headers.get(name)?.to_str().ok().map(str::trim).filter(|value| !value.is_empty())
}

/// Whose credential a call carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Credential {
  Service,
  Console,
  /// Neither token: the key of a unit, which the account service answers for.
  Key(String),
}

/// The credential the call carries: the service's, the console's or a unit's key, else 401.
pub(crate) fn credential(app: &App, headers: &HeaderMap) -> Answer<Credential> {
  let given = bearer(headers).filter(|given| !given.is_empty()).ok_or_else(ApiError::unauthorized)?;
  let server = &app.settings.server.token;
  let console = &app.settings.console.token;
  Ok(if !server.is_empty() && given == server {
    Credential::Service
  } else if !console.is_empty() && given == console {
    Credential::Console
  } else {
    Credential::Key(given.to_owned())
  })
}

/// Whether the unit a key belongs to holds a relation on an object, as the account service answers; where a person
/// is named, the unit holds it of its own, acts for them, and they hold it. A service that does not answer is the
/// request's fault, and never a yes.
pub(crate) async fn key_holds(
  app: &App,
  key: &str,
  relation: &str,
  object: &str,
  person: Option<&str>,
) -> Answer<bool> {
  let person = person.map(|person| format!("user:{person}"));
  let asked = |person| peers::caller_holds(&app.http, &app.settings, key, relation, object, person);
  let held = match person.as_deref() {
    None => asked(None).await,
    // The person's own check never reads the unit's line, so the unit's is asked beside it.
    Some(person) => {
      let (own, acting) = tokio::join!(asked(None), asked(Some(person)));
      own.and_then(|own| Ok(acting? && own))
    }
  };
  held.map_err(|fault| {
    ApiError::access_unchecked(format!("The account service did not answer a caller check: {fault}"))
  })
}

/// The refusal of a key that holds nothing of what the call needs.
pub(crate) fn key_refused(what: &str) -> ApiError {
  ApiError::forbidden(format!("The call's key does not hold {what}."))
    .who_may("a unit whose design gives its key the relation, in the unit's relations")
    .next("Call with a key the account service holds the relation for.")
}

/// A route a unit alone calls, with the service token or with a key holding `relation` on `object`: the console's
/// credential is refused with `refused`.
pub(crate) async fn unit_calls(
  app: &App,
  headers: &HeaderMap,
  relation: &str,
  object: &str,
  refused: ApiError,
) -> Answer<()> {
  match credential(app, headers)? {
    Credential::Service => Ok(()),
    Credential::Console => Err(refused),
    Credential::Key(key) => {
      if key_holds(app, &key, relation, object, None).await? {
        Ok(())
      } else {
        Err(key_refused(&format!("{relation} on {object}")))
      }
    }
  }
}

/// The reader a console call names: its owner key, the account it is taken for. No header but the key is read,
/// and nothing a call carries grants anything: what the account reaches is the relation store's to say.
pub(crate) fn reader(headers: &HeaderMap) -> Answer<String> {
  let key = header_text(headers, "owner-key").ok_or_else(|| {
    ApiError::forbidden("The call carries no Owner-Key.")
      .who_may("the console, for the person signed in")
      .next("Call with the signed-in person's account key in Owner-Key.")
  })?;
  if key.chars().count() > 200 {
    return Err(
      ApiError::forbidden("The Owner-Key is longer than 200 characters.")
        .who_may("the console, for the person signed in")
        .next("Call with the signed-in person's account key in Owner-Key."),
    );
  }
  Ok(key.to_owned())
}

/// The caller of a route the screens use: the service, naming the account it acts for, or the console with a
/// reader's key. A call under a unit's key is the console's where it carries the reader's key, else the service's.
pub(crate) fn caller(
  app: &App,
  headers: &HeaderMap,
  account: Option<String>,
  holder: Option<String>,
) -> Answer<Caller> {
  let via = match credential(app, headers)? {
    Credential::Console => None,
    Credential::Service => {
      return Ok(Caller {
        service: true,
        key: account.filter(|account| !account.is_empty()),
        holder: holder.filter(|holder| !holder.is_empty()),
        via: None,
      });
    }
    Credential::Key(key) => Some(key),
  };
  if via.is_some() && header_text(headers, "owner-key").is_none() {
    return Ok(Caller {
      service: true,
      key: account.filter(|account| !account.is_empty()),
      holder: holder.filter(|holder| !holder.is_empty()),
      via,
    });
  }
  Ok(Caller {
    service: false,
    key: Some(reader(headers)?),
    holder: None,
    via,
  })
}

/// Whether a call under a unit's key writes for the person it acts for, where it is let act for them at all: the
/// unit acts for the people of the screens and the person holds them, the screens read as a viewer and written as
/// an editor. A call under a token is judged as it always was, and writes.
pub(crate) async fn keyed_writes(app: &App, caller: &Caller, account: Option<&str>) -> Answer<bool> {
  let Some(key) = &caller.via else {
    return Ok(true);
  };
  let (reads, writes) = tokio::join!(
    key_holds(app, key, relations::VIEWER, relations::SCREENS, account),
    key_holds(app, key, relations::EDITOR, relations::SCREENS, account),
  );
  if !reads? {
    return Err(key_refused(&format!("viewer on {} for the account", relations::SCREENS)));
  }
  writes
}

/// The account a call acts for: its key, else the account the receiver says the tool session's holder acts as;
/// none where the call names neither, and such a call owns nothing. A holder with no account of its own is
/// refused: the calendar acts as the holder's own account alone and never as another's.
pub(crate) async fn account_of(app: &App, caller: &Caller) -> Answer<Option<String>> {
  if let Some(key) = &caller.key {
    return Ok(Some(key.clone()));
  }
  let Some(holder) = &caller.holder else {
    return Ok(None);
  };
  match peers::acting_account(&app.http, &app.settings, holder).await? {
    Some(account) => Ok(Some(account)),
    None => Err(
      ApiError::no_account(format!("The supervisor {holder} has no account of its own to act for."))
        .who_may("the service token or a unit's key, for a holder of an account")
        .next("Have the supervisor's owner account registered in the console, or name the account."),
    ),
  }
}

/// A realm asked for: its key, the account the call acts for, who calls, and whether the caller writes in it.
pub(crate) struct Asked {
  pub(crate) realm: RealmKey,
  pub(crate) account: Option<String>,
  pub(crate) caller: Caller,
  /// Whether the caller writes in the realm (`docs/api.md`, 「Realms」): its own account's always; a company's
  /// where the relation store gives it `editor` on the company's realm; the platform's own never, since
  /// nobody owns it.
  pub(crate) writes: bool,
}

impl Asked {
  /// The realm asked for a write: refused `forbidden` where the caller reads it and writes nothing in it.
  pub(crate) fn for_writing(self) -> Answer<Self> {
    if self.writes {
      Ok(self)
    } else {
      Err(
        ApiError::forbidden("This caller writes nothing in this realm.")
          .who_may("those the account service's relations let write in the company's realm")
          .next("Write in your own company's realm, or ask one of its people to make the change."),
      )
    }
  }

  /// The account a write is recorded as made by; a call that names none authors nothing.
  pub(crate) fn author(&self) -> Answer<String> {
    self.account.clone().ok_or_else(|| {
      ApiError::no_account("A write is recorded as an account's, and this call names none.")
        .who_may("a call that names an account, or a supervisor that has one")
        .next("Name the account, or call through a supervisor that has an account of its own.")
    })
  }

  /// The company of an organization realm the asked realm is, for a relation object; none elsewhere.
  pub(crate) fn company(&self) -> Option<&str> {
    match &self.realm {
      RealmKey::Company(company) => Some(company),
      _ => None,
    }
  }
}

/// Who a call names: the account, the tool session's holder and the company, each where it names one.
#[derive(Clone, Debug, Default)]
pub(crate) struct Named {
  pub(crate) account: Option<String>,
  pub(crate) holder: Option<String>,
  pub(crate) company: Option<String>,
}

impl Named {
  pub(crate) fn of(account: Option<String>, holder: Option<String>, company: Option<String>) -> Self {
    Self {
      account,
      holder,
      company,
    }
  }
}

/// The company an account stands in, where it stands in one.
pub(crate) async fn own_company(app: &App, account: Option<&str>) -> Answer<Option<String>> {
  match account {
    Some(account) => {
      Ok(peers::company_of(&app.http, &app.settings, account).await?.map(|company| company.id))
    }
    None => Ok(None),
  }
}

/// A company's organization realm recorded as its unit's own; the platform's own is nobody's.
pub(crate) async fn own_realm(app: &App, company: &str) -> Answer<()> {
  // A company is a unit of the account service, named by its id; any other name has no unit to own it, and the
  // start's relations record counts it among what names no owner.
  if company != PLATFORM
    && let Some(unit) = relations::unit(company)
  {
    let object = relations::company_object(company);
    relations::write(app, &relations::Tuple::new(unit, relations::OWNER, object)).await?;
  }
  Ok(())
}

/// Whether an account reads and writes a company's organization realm, `platform` among them, as the relation
/// store answers `viewer` and `editor` on it. A company's realm is its unit's: that relation is written before
/// it is asked, so its people reach it from their first call. The platform's own realm has no owner, so nobody
/// writes in it.
pub(crate) async fn company_reach(app: &App, account: Option<&str>, company: &str) -> Answer<(bool, bool)> {
  let object = relations::company_object(company);
  own_realm(app, company).await?;
  let Some(subject) = account.and_then(relations::user) else {
    return Ok((false, false));
  };
  let asked = [
    relations::Tuple::new(subject.clone(), relations::VIEWER, object.clone()),
    relations::Tuple::new(subject, relations::EDITOR, object),
  ];
  let answers = relations::checks(app, &asked).await?;
  let reads = answers.first().copied().unwrap_or(false);
  let writes = reads && company != PLATFORM && answers.get(1).copied().unwrap_or(false);
  Ok((reads, writes))
}

/// The organization realm a call reads (`docs/api.md`, 「Companies」), and whether the caller writes in it: the
/// company it names where the caller reads it, else the caller's own; a company the caller does not read is
/// answered as if nothing stood there.
async fn organization_realm(
  app: &App,
  account: Option<&str>,
  named: Option<&str>,
) -> Answer<(RealmKey, bool)> {
  let named = named.map(str::trim).filter(|company| !company.is_empty());
  let own = own_company(app, account).await?;
  let company = match (named, &own) {
    (Some(named), _) => checked_id(named, "A company")?.to_owned(),
    (None, Some(own)) => own.clone(),
    (None, None) => return Ok((RealmKey::NoCompany, true)),
  };
  let (reads, writes) = company_reach(app, account, &company).await?;
  if !reads {
    return Err(ApiError::not_found(format!("No company {company} is read by this caller.")));
  }
  Ok((RealmKey::of_company(&company), writes))
}

pub(crate) async fn asked(app: &App, headers: &HeaderMap, realm: &str, named: Named) -> Answer<Asked> {
  let Named {
    account: named_account,
    holder,
    company,
  } = named;
  let caller = caller(app, headers, named_account, holder)?;
  let realm =
    Realm::of(realm).ok_or_else(|| ApiError::not_found(format!("No realm is called {realm}.")))?;
  let account = account_of(app, &caller).await?;
  let keyed = keyed_writes(app, &caller, account.as_deref()).await?;
  let (realm, writes) = realm_of(app, realm, account.as_deref(), company.as_deref()).await?;
  Ok(Asked {
    realm,
    account,
    caller,
    writes: writes && keyed,
  })
}

/// The realm an account reaches, and whether that account writes in it; no key is judged here.
pub(crate) async fn realm_of(
  app: &App,
  realm: Realm,
  account: Option<&str>,
  company: Option<&str>,
) -> Answer<(RealmKey, bool)> {
  match realm {
    Realm::Mine => {
      let own = account.ok_or_else(|| ApiError::no_account("The call names no account."))?;
      // The account owns its own realm; the relation records it, and no call reaches another's.
      if let Some(subject) = relations::user(own) {
        let tuple = relations::Tuple::new(subject, relations::OWNER, relations::account_object(own));
        if let Err(why) = relations::write(app, &tuple).await {
          eprintln!(
            "bmo-calendar: the realm of account {own} is not recorded as its own yet: {}",
            why.error
          );
        }
      }
      Ok((RealmKey::Mine(own.to_owned()), true))
    }
    Realm::Organization => organization_realm(app, account, company).await,
  }
}

/// An organization realm asked for, by a route that stands in it alone: a `mine` path is no such route.
pub(crate) async fn asked_organization(
  app: &App,
  headers: &HeaderMap,
  realm: &str,
  named: Named,
) -> Answer<Asked> {
  let asked = asked(app, headers, realm, named).await?;
  if !asked.realm.organization() {
    return Err(ApiError::not_found("This stands in the organization realm alone."));
  }
  Ok(asked)
}

pub(crate) fn actor(asked: &Asked) -> Answer<String> {
  asked.author().map(|account| format!("account:{account}"))
}

pub(crate) fn query<T: DeserializeOwned>(given: Result<Query<T>, QueryRejection>) -> Answer<T> {
  given.map(|Query(query)| query).map_err(|why| ApiError::bad_request(why.body_text()))
}

pub(crate) fn body<T: DeserializeOwned>(bytes: &Bytes) -> Answer<T> {
  serde_json::from_slice(bytes)
    .map_err(|why| ApiError::bad_request(format!("The body does not read: {why}")))
}

pub(crate) fn json_answer(status: StatusCode, value: impl serde::Serialize) -> Response {
  (status, Json(value)).into_response()
}

// ---------------------------------------------------------------------------------------------------------
// Health

async fn health(State(served): State<Served>, headers: HeaderMap) -> Answer<Json<Health>> {
  match credential(&served.app, &headers)? {
    Credential::Key(key) => {
      if !key_holds(&served.app, &key, relations::VIEWER, relations::HEALTH, None).await? {
        return Err(key_refused(&format!("viewer on {}", relations::HEALTH)));
      }
    }
    Credential::Service | Credential::Console => {}
  }
  let reason = served.app.unready();
  Ok(Json(Health {
    ready: reason.is_none(),
    reason,
    version: crate::VERSION.to_owned(),
  }))
}

// ---------------------------------------------------------------------------------------------------------
// The cache, as the routes read it

/// A realm's live calendars and events as they stand now.
fn held(app: &App, realm: &RealmKey) -> (Vec<Memory>, Vec<Memory>) {
  app
    .cache()
    .realms
    .get(realm)
    .map(|held| (held.calendars.values().cloned().collect(), held.events.values().cloned().collect()))
    .unwrap_or_default()
}

fn calendar_memory(app: &App, realm: &RealmKey, id: &str) -> Option<Memory> {
  app.cache().realms.get(realm).and_then(|held| held.calendars.get(id)).cloned()
}

fn event_memory(app: &App, realm: &RealmKey, id: &str) -> Option<Memory> {
  app.cache().realms.get(realm).and_then(|held| held.events.get(id)).cloned()
}

fn told(app: &App, brain: i64, event: &str) -> Answer<Option<String>> {
  app.store.last_told(brain, event).map_err(ApiError::failed)
}

/// The event a memory is, with its `told`.
fn event_answer(app: &App, brain: i64, realm: &RealmKey, memory: &Memory) -> Answer<Event> {
  let id = memory.id_of()?;
  event_of(memory, realm.realm(), realm.company(), told(app, brain, id)?)
}

// ---------------------------------------------------------------------------------------------------------
// Words, times and ids, as every route reads them

pub(crate) fn one_line(text: &str, what: &str) -> Answer<String> {
  let text = text.trim();
  if text.is_empty() || text.contains('\n') {
    return Err(ApiError::bad_request(format!("The {what} is blank or more than one line.")));
  }
  Ok(text.to_owned())
}

/// The two local datetimes a span or an event names.
fn two_times(start: &str, end: &str) -> Answer<(NaiveDateTime, NaiveDateTime)> {
  let start = parse_local(start).ok_or_else(|| ApiError::bad_request("start is no local ISO datetime"))?;
  let end = parse_local(end).ok_or_else(|| ApiError::bad_request("end is no local ISO datetime"))?;
  Ok((start, end))
}

/// A span read from two local datetimes, at most 92 days long.
pub(crate) fn span(start: &str, end: &str) -> Answer<(NaiveDateTime, NaiveDateTime)> {
  let (start, end) = two_times(start, end)?;
  if end <= start || end - start > Duration::days(SPAN_DAYS) {
    return Err(ApiError::span_too_long());
  }
  Ok((start, end))
}

/// A start and an end, the end after the start.
pub(crate) fn times(start: &str, end: &str) -> Answer<(NaiveDateTime, NaiveDateTime)> {
  let (start, end) = two_times(start, end)?;
  if end <= start {
    return Err(ApiError::end_before_start());
  }
  Ok((start, end))
}

/// The start of the occurrence a write names, refused where the series holds none there.
pub(crate) fn named_occurrence(
  start: NaiveDateTime,
  repeat: Repeat,
  skip: &[String],
  occurrence: &str,
) -> Answer<NaiveDateTime> {
  parse_local(occurrence)
    .filter(|at| repeat != Repeat::None && is_occurrence(start, repeat, skip, *at))
    .ok_or_else(|| ApiError::not_an_occurrence(occurrence))
}

/// An id in the shape a key takes, `subject` naming it in the refusal.
pub(crate) fn checked_id<'a>(id: &'a str, subject: &str) -> Answer<&'a str> {
  if valid_id(id) {
    Ok(id)
  } else {
    Err(ApiError::bad_request(format!("{subject} is 1 to 64 letters, digits, '-' and '_'.")))
  }
}
