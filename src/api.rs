//! The routes (`docs/api.md`): who calls (the service token, a unit's key, or the console's credential with the reader's key), the realms, the calendars, the events, the alarms, the beat, the event stream, the console face
//! and the health; the sources and schedules other units push stand in their own module.

mod source;

use std::sync::Arc;
use std::time::Duration as StdDuration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::sse::{Event as Sent, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use bmo_console_face::ConsoleFace;
use chrono::{Duration, NaiveDateTime};
use futures_util::{StreamExt, stream};
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::alarms;
use crate::app::App;
use crate::cache::RealmKey;
use crate::error::ApiError;
use crate::events::{Record, Scope};
use crate::model::{
  CALENDAR_TYPE, EVENT_TYPE, Memory, calendar_key, calendar_labels, calendar_of, epoch_of, event_key,
  event_labels, event_of, event_text, fresh_id, hidden_accounts, is_occurrence, local_text, now_ms,
  parse_local, skipped, starts_between, valid_id,
};
use crate::peers;
use crate::realm::PLATFORM;
use crate::relations;
use crate::schedules;
use crate::wire::{
  AccountQuery, Alarm, AlarmMoment, AlarmsQuery, Calendar, CalendarChange, CancelQuery, Color, Event,
  EventChange, EventsQuery, Health, NewCalendar, NewEvent, Page, Realm, Repeat, SpanQuery, Tell, Writers,
};

/// The longest span a read takes, in days.
pub const SPAN_DAYS: i64 = 92;

/// How often a comment line keeps a stream open.
const KEEP_OPEN: StdDuration = StdDuration::from_secs(15);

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
    .route("/{realm}/calendars", get(list_calendars).post(create_calendar))
    .route(
      "/{realm}/calendars/{calendarId}",
      axum::routing::patch(change_calendar).delete(retire_calendar),
    )
    .merge(source::routes())
    .route("/{realm}/events", get(list_events).post(create_event))
    .route("/{realm}/events/{eventId}", get(read_event).patch(change_event).delete(cancel_event))
    .route("/{realm}/alarms", get(list_alarms))
    .merge(schedules::routes())
    .merge(crate::bookings::routes())
    .merge(crate::companies::routes());
  let mut routes = Router::new()
    .route("/health", get(health))
    .route("/beats", post(beats))
    .route("/events", get(events))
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
    (Some(named), _) => {
      if !valid_id(named) {
        return Err(ApiError::bad_request("A company is 1 to 64 letters, digits, '-' and '_'."));
      }
      named.to_owned()
    }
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
  match realm {
    Realm::Mine => {
      let own = account.ok_or_else(|| ApiError::no_account("The call names no account."))?;
      // The account owns its own realm; the relation records it, and no call reaches another's.
      if let Some(subject) = relations::user(&own) {
        let tuple = relations::Tuple::new(subject, relations::OWNER, relations::account_object(&own));
        if let Err(why) = relations::write(app, &tuple).await {
          eprintln!(
            "bmo-calendar: the realm of account {own} is not recorded as its own yet: {}",
            why.error
          );
        }
      }
      Ok(Asked {
        writes: keyed,
        realm: RealmKey::Mine(own.clone()),
        account: Some(own),
        caller,
      })
    }
    Realm::Organization => {
      let (realm, writes) = organization_realm(app, account.as_deref(), company.as_deref()).await?;
      Ok(Asked {
        realm,
        account,
        caller,
        writes: writes && keyed,
      })
    }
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
fn held(app: &App, realm: &RealmKey) -> Answer<(Vec<Memory>, Vec<Memory>)> {
  let cache = app.cache.lock().map_err(|_| ApiError::failed("the cache's lock is poisoned"))?;
  Ok(
    cache
      .realms
      .get(realm)
      .map(|held| (held.calendars.values().cloned().collect(), held.events.values().cloned().collect()))
      .unwrap_or_default(),
  )
}

fn calendar_memory(app: &App, realm: &RealmKey, id: &str) -> Answer<Option<Memory>> {
  let cache = app.cache.lock().map_err(|_| ApiError::failed("the cache's lock is poisoned"))?;
  Ok(cache.realms.get(realm).and_then(|held| held.calendars.get(id)).cloned())
}

fn event_memory(app: &App, realm: &RealmKey, id: &str) -> Answer<Option<Memory>> {
  let cache = app.cache.lock().map_err(|_| ApiError::failed("the cache's lock is poisoned"))?;
  Ok(cache.realms.get(realm).and_then(|held| held.events.get(id)).cloned())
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
// Calendars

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

async fn list_calendars(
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
  if asked.writes && held(app, &asked.realm)?.0.is_empty() {
    first_calendar(app, &asked, brain).await?;
  }
  let mut calendars: Vec<Calendar> = held(app, &asked.realm)?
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

pub(crate) fn one_line(text: &str, what: &str) -> Answer<String> {
  let text = text.trim();
  if text.is_empty() || text.contains('\n') {
    return Err(ApiError::bad_request(format!("The {what} is blank or more than one line.")));
  }
  Ok(text.to_owned())
}

async fn create_calendar(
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
  let brain = app
    .realm(&asked.realm, true)
    .await?
    .ok_or_else(|| ApiError::failed("no brain was made"))?;
  let written = write_calendar(app, &asked, brain, &calendar).await?;
  let answer = calendar_of(&written, asked.realm.realm(), asked.realm.company(), asked.account.as_deref())?;
  Ok(json_answer(StatusCode::CREATED, answer))
}

async fn change_calendar(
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
  let (Some(brain), Some(memory)) = (brain, calendar_memory(app, &asked.realm, &id)?) else {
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

async fn retire_calendar(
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
  let (Some(brain), Some(memory)) = (brain, calendar_memory(app, &asked.realm, &id)?) else {
    return Err(ApiError::not_found(format!("The realm holds no live calendar {id}.")));
  };
  let standing = calendar_of(&memory, asked.realm.realm(), asked.realm.company(), None)?;
  may_set(app, &asked, &standing.id).await?;
  let calls = app.brain()?;
  let actor = actor(&asked)?;
  let moved = calls.done(brain, memory.id, &actor, "retired").await?;
  app.take_in(&asked.realm, &moved);
  for event in held(app, &asked.realm)?.1.into_iter().filter(|event| event.label("calendar") == id) {
    let moved = calls.done(brain, event.id, &actor, "retired with its calendar").await?;
    app.take_in(&asked.realm, &moved);
  }
  Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------------------------------------
// Events

/// A span read from two local datetimes, at most 92 days long.
pub(crate) fn span(start: &str, end: &str) -> Answer<(NaiveDateTime, NaiveDateTime)> {
  let start = parse_local(start).ok_or_else(|| ApiError::bad_request("start is no local ISO datetime"))?;
  let end = parse_local(end).ok_or_else(|| ApiError::bad_request("end is no local ISO datetime"))?;
  if end <= start || end - start > Duration::days(SPAN_DAYS) {
    return Err(ApiError::span_too_long());
  }
  Ok((start, end))
}

/// The rows of one event that overlap a span: itself, or one per occurrence of a repeating event.
fn rows(event: &Event, memory: &Memory, low: NaiveDateTime, high: NaiveDateTime) -> Vec<Event> {
  let (Some(start), Some(end)) = (parse_local(&event.start), parse_local(&event.end)) else {
    return Vec::new();
  };
  let length = end - start;
  if event.repeat == Repeat::None {
    return if start < high && end > low { vec![event.clone()] } else { Vec::new() };
  }
  starts_between(start, event.repeat, &skipped(memory), low - length, high)
    .into_iter()
    .filter(|occurrence| *occurrence + length > low)
    .map(|occurrence| Event {
      start: local_text(occurrence),
      end: local_text(occurrence + length),
      occurrence: Some(local_text(occurrence)),
      ..event.clone()
    })
    .collect()
}

async fn list_events(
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
  for memory in held(app, &asked.realm)?.1 {
    let event = event_answer(app, brain, &asked.realm, &memory)?;
    items.extend(rows(&event, &memory, low, high));
  }
  items.sort_by(|a, b| (&a.start, &a.id).cmp(&(&b.start, &b.id)));
  Ok(Json(Page { items, more: false }))
}

async fn read_event(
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
  let (Some(brain), Some(memory)) = (brain, event_memory(app, &asked.realm, &id)?) else {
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
  calendar_memory(app, &asked.realm, id)?.ok_or_else(|| ApiError::unknown_calendar(id))
}

/// An event's start and end, the end after the start.
fn times(start: &str, end: &str) -> Answer<(NaiveDateTime, NaiveDateTime)> {
  let start = parse_local(start).ok_or_else(|| ApiError::bad_request("start is no local ISO datetime"))?;
  let end = parse_local(end).ok_or_else(|| ApiError::bad_request("end is no local ISO datetime"))?;
  if end <= start {
    return Err(ApiError::end_before_start());
  }
  Ok((start, end))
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
  let labels = event_labels(event, skip);
  let text = event_text(event);
  let calls = app.brain()?;
  let written = match standing {
    Some(memory) if memory.labels == labels && memory.text == text => return Ok(memory.clone()),
    Some(memory) => {
      let body =
        json!({ "actorName": actor(asked)?, "text": text, "validFrom": epoch_of(start), "labels": labels });
      calls.version(brain, memory.id, &body).await?
    }
    None => {
      let body = json!({
        "key": event_key(&event.id),
        "type": EVENT_TYPE,
        "text": text,
        "validFrom": epoch_of(start),
        "actorName": actor(asked)?,
        "labels": labels,
      });
      calls.write(brain, &body).await?
    }
  };
  app.take_in(&asked.realm, &written);
  Ok(written)
}

async fn create_event(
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
  if !valid_id(&id) {
    return Err(ApiError::bad_request("An id is 1 to 64 letters, digits, '-' and '_'."));
  }
  let title = one_line(&new.title, "title")?;
  times(&new.start, &new.end)?;
  let brain = app
    .realm(&asked.realm, true)
    .await?
    .ok_or_else(|| ApiError::failed("no brain was made"))?;
  let calendar = live_calendar(app, &asked, &new.calendar_id)?;
  let standing = event_memory(app, &asked.realm, &id)?;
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

async fn change_event(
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
  let (Some(brain), Some(memory)) = (brain, event_memory(app, &asked.realm, &id)?) else {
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
  let at = parse_local(&occurrence).ok_or_else(|| ApiError::not_an_occurrence(&occurrence))?;
  if standing.repeat == Repeat::None || !is_occurrence(start, standing.repeat, &skip, at) {
    return Err(ApiError::not_an_occurrence(&occurrence));
  }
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

async fn cancel_event(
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
  let (Some(brain), Some(memory)) = (brain, event_memory(app, &asked.realm, &id)?) else {
    return Err(ApiError::not_found(format!("The realm holds no live event {id}.")));
  };
  let standing = event_of(&memory, asked.realm.realm(), asked.realm.company(), None)?;
  if let Some(calendar) = calendar_memory(app, &asked.realm, &standing.calendar_id)? {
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
      let at = parse_local(&occurrence).ok_or_else(|| ApiError::not_an_occurrence(&occurrence))?;
      if standing.repeat == Repeat::None || !is_occurrence(start, standing.repeat, &skip, at) {
        return Err(ApiError::not_an_occurrence(&occurrence));
      }
      let mut skip = skip;
      skip.push(occurrence);
      put_event(app, &asked, brain, &standing, &skip, Some(&memory)).await?;
    }
  }
  Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------------------------------------
// Alarms

async fn list_alarms(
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
  for memory in held(app, &asked.realm)?.1 {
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

async fn beats(State(served): State<Served>, headers: HeaderMap) -> Answer<Json<crate::wire::Beat>> {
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

// ---------------------------------------------------------------------------------------------------------
// The event stream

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
  let keyed_reads_stream = match &credential {
    Credential::Key(key) if !headers.contains_key("owner-key") => {
      key_holds(app, key, relations::VIEWER, relations::STREAM_OBJECT, None).await?
    }
    _ => false,
  };
  if keyed_reads_stream {
    return Ok((
      Caller {
        service: false,
        key: None,
        holder: None,
        via: None,
      },
      true,
    ));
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
    return Ok((
      Caller {
        service: false,
        key: None,
        holder: None,
        via: None,
      },
      true,
    ));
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

async fn events(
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
