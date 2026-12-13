//! Who reaches what, as the account service's relation store answers it (`docs/design.md`, 「Who reaches what」):
//! the calendar names each thing it keeps as a relation object, writes who owns it and which organisation may
//! write under it, and asks the store whether a person holds a relation. It keeps no permission rule of its
//! own, and an unanswered check allows nothing.

use std::collections::BTreeMap;
use std::sync::Arc;

use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::App;
use crate::booking::{booking_of, resource_of};
use crate::cache::RealmKey;
use crate::error::ApiError;
use crate::model::{MIGRATION_TYPE, Memory, calendar_of, event_of};
use crate::peers::{self, CallFault};
use crate::wire::{Realm, Writers};

/// Owning: written for the person who made a thing, and for a company on its own organization realm.
pub const OWNER: &str = "owner";
/// Writing under a thing: an organization calendar open to every writer of its company, a resource's keeper.
pub const EDITOR: &str = "editor";
/// Reading a thing.
pub const VIEWER: &str = "viewer";
/// Adding under a thing and changing only what one owns: an organization calendar whose writers are its
/// creators.
pub const MEMBER: &str = "member";
/// Governing a thing: the store gives it to the platform administrators and to the heads above its owner.
pub const ADMIN: &str = "admin";
/// Calling for a person: a unit's alone, asked where a call under its key names one on a route no person holds.
pub const ACT_FOR: &str = "act_for";

/// The platform's root, on which the store answers `admin` for a platform administrator.
pub const PLATFORM_ROOT: &str = "platform:root";

/// The platform's own subject, on which the store allows `owner` alone: the console's read of the event stream,
/// made for nobody signed in.
pub const ROOT: &str = "system:root";

/// The key the record of the relations' first writing is kept under in the platform's brain.
pub const RECORD_KEY: &str = "migration:relations";

/// One relation: a subject, a relation and an object.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tuple {
  pub subject: String,
  pub relation: &'static str,
  pub object: String,
}

impl Tuple {
  pub fn new(subject: String, relation: &'static str, object: String) -> Self {
    Self {
      subject,
      relation,
      object,
    }
  }

  fn body(&self) -> Value {
    json!({ "subject": self.subject, "relation": self.relation, "object": self.object })
  }

  fn key(&self) -> String {
    format!("{} {} {}", self.subject, self.relation, self.object)
  }
}

/// A person as a subject, where the key is an account id the store can name.
pub fn user(account: &str) -> Option<String> {
  (!account.is_empty() && account.bytes().all(|byte| byte.is_ascii_digit()))
    .then(|| format!("user:{account}"))
}

/// Whether the person owns their own account realm as the store answers `owner` on it, the relation written first
/// as every call into that realm does. A person the store cannot name holds none.
pub async fn owns_own_account(app: &App, account: &str) -> Result<bool, ApiError> {
  let Some(subject) = user(account) else {
    return Ok(false);
  };
  let object = account_object(account);
  match write(app, &Tuple::new(subject, OWNER, object.clone())).await? {
    Written::Stands => holds_any(app, Some(account), &[OWNER], &object).await,
    Written::NoSubject => Ok(false),
  }
}

/// A company as a subject, where it is named by the id of a unit the store can name; a company named any other
/// way has no unit to stand for it.
pub fn unit(company: &str) -> Option<String> {
  (!company.is_empty() && company.bytes().all(|byte| byte.is_ascii_digit()))
    .then(|| format!("unit:{company}"))
}

/// An account's own realm.
pub fn account_object(account: &str) -> String {
  format!("calendar/account:{account}")
}

/// The person a unit acts for, as its `act_for` is asked.
pub fn person_object(account: &str) -> String {
  format!("calendar/user:{account}")
}

// The objects a call's key is judged on, one per class of route; the unit's own design gives them
// (`relations.toml`).

/// The routes the screens and the tool call, as the person a key acts for: every signed-in person holds them, and
/// what a person then reaches is judged on the realms, calendars and events themselves.
pub const SCREENS: &str = "calendar/screen:*";
/// Every source the units push, which a person reads.
pub const SOURCES: &str = "calendar/source:*";
/// The console's own standing: a key that holds it is the console, whose screens the face guards.
pub const CONSOLE: &str = "calendar/console:root";
/// A source of schedules another unit pushes, by the id the unit pushes it under.
pub fn source_object(source: &str) -> String {
  format!("calendar/source:{source}")
}

/// A person's Outlook day, read through the tool.
pub const OUTLOOK: &str = "calendar/outlook:*";
/// What a removal of an account's or a company's data reaches.
pub const REMOVALS: &str = "calendar/removal:*";
/// The health route.
pub const HEALTH: &str = "calendar/health:root";
/// The beat route.
pub const BEAT: &str = "calendar/beat:root";

/// The event stream, which the platform reads for the console's notices.
pub const STREAM_OBJECT: &str = "calendar/stream:events";

/// The relation that lets the platform read the whole event stream for nobody signed in.
fn stream_reader() -> Tuple {
  Tuple::new(ROOT.to_owned(), OWNER, STREAM_OBJECT.to_owned())
}

/// Whether the store lets the platform read the whole event stream: `system:root` holds `viewer` on it.
pub async fn platform_reads_stream(app: &App) -> Result<bool, ApiError> {
  check(app, Tuple::new(ROOT.to_owned(), VIEWER, STREAM_OBJECT.to_owned())).await
}

/// Writes the relation that lets the platform read the event stream, asked again by the caller until it stands.
pub async fn allow_platform_stream(app: &App) -> Result<(), ApiError> {
  match write(app, &stream_reader()).await? {
    Written::Stands => Ok(()),
    Written::NoSubject => {
      Err(ApiError::upstream("The account service holds no subject for the platform's own read."))
    }
  }
}

/// A company's organization realm, or the platform's own (`platform`).
pub fn company_object(company: &str) -> String {
  format!("calendar/company:{company}")
}

/// An organization calendar of a company.
pub fn calendar_object(company: &str, id: &str) -> String {
  format!("calendar/calendar:{company}/{id}")
}

/// An organization event of a company.
pub fn event_object(company: &str, id: &str) -> String {
  format!("calendar/event:{company}/{id}")
}

/// A company's resource.
pub fn resource_object(company: &str, id: &str) -> String {
  format!("calendar/resource:{company}/{id}")
}

/// A company's booking.
pub fn booking_object(company: &str, id: &str) -> String {
  format!("calendar/booking:{company}/{id}")
}

/// The relation a calendar's `writers` gives its company: `everyone` writes every event under it, `creator`
/// adds and changes its own, `owner` gives the company nothing.
pub fn writers_relation(writers: Writers) -> Option<&'static str> {
  match writers {
    Writers::Everyone => Some(EDITOR),
    Writers::Creator => Some(MEMBER),
    Writers::Owner => None,
  }
}

/// The relations an organization calendar stands in: its creator owns it, and its company holds what its
/// `writers` gives.
pub fn calendar_tuples(company: &str, id: &str, creator: &str, writers: Option<Writers>) -> Vec<Tuple> {
  let object = calendar_object(company, id);
  let mut tuples: Vec<Tuple> = user(creator)
    .map(|creator| Tuple::new(creator, OWNER, object.clone()))
    .into_iter()
    .collect();
  if let (Some(relation), Some(unit)) = (writers.and_then(writers_relation), unit(company)) {
    tuples.push(Tuple::new(unit, relation, object));
  }
  tuples
}

fn unchecked(fault: &CallFault) -> ApiError {
  ApiError::access_unchecked(format!("The account service did not answer a relation check: {fault}"))
}

/// Whether each relation holds, in the order asked; one whose subject the store cannot name holds nothing.
pub async fn checks(app: &App, asked: &[Tuple]) -> Result<Vec<bool>, ApiError> {
  #[derive(Deserialize)]
  struct Allowed {
    allowed: Vec<bool>,
  }
  if asked.is_empty() {
    return Ok(Vec::new());
  }
  let body = json!({ "checks": asked.iter().map(Tuple::body).collect::<Vec<_>>() });
  let reach = peers::accounts(&app.settings).map_err(|fault| unchecked(&fault))?;
  let answer: Allowed = peers::call(&app.http, &reach, Method::POST, "/relations/checks", &[], Some(&body))
    .await
    .map_err(|fault| unchecked(&fault))?;
  if answer.allowed.len() != asked.len() {
    return Err(ApiError::access_unchecked("The account service answered a different number of checks."));
  }
  Ok(answer.allowed)
}

/// Whether one relation holds.
pub async fn check(app: &App, asked: Tuple) -> Result<bool, ApiError> {
  Ok(checks(app, &[asked]).await?.first().copied().unwrap_or(false))
}

/// Whether the person holds any of the relations on the object.
pub async fn holds_any(
  app: &App,
  account: Option<&str>,
  relations: &[&'static str],
  object: &str,
) -> Result<bool, ApiError> {
  let asked: Vec<(&'static str, String)> =
    relations.iter().map(|relation| (*relation, object.to_owned())).collect();
  any_of(app, account, &asked).await
}

/// Whether the person holds any of the relations asked, each on its own object; nobody the store can name
/// holds none.
pub async fn any_of(
  app: &App,
  account: Option<&str>,
  asked: &[(&'static str, String)],
) -> Result<bool, ApiError> {
  let Some(subject) = account.and_then(user) else {
    return Ok(false);
  };
  let asked: Vec<Tuple> = asked
    .iter()
    .map(|(relation, object)| Tuple::new(subject.clone(), relation, object.clone()))
    .collect();
  Ok(checks(app, &asked).await?.into_iter().any(|allowed| allowed))
}

/// What a write of a relation came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Written {
  Stands,
  /// The store holds no such user or unit.
  NoSubject,
}

/// A relation written; writing one that stands changes nothing.
pub async fn write(app: &App, tuple: &Tuple) -> Result<Written, ApiError> {
  if app.written().contains(&tuple.key()) {
    return Ok(Written::Stands);
  }
  let reach = peers::accounts(&app.settings).map_err(|fault| unchecked(&fault))?;
  match peers::call::<Value>(&app.http, &reach, Method::PUT, "/relations", &[], Some(&tuple.body())).await {
    Ok(_) => {
      app.written().insert(tuple.key());
      Ok(Written::Stands)
    }
    Err(fault) if fault.status() == Some(404) => Ok(Written::NoSubject),
    Err(fault) => Err(ApiError::upstream(format!("The account service did not write a relation: {fault}"))),
  }
}

/// Every relation written, the first failure stopping the rest.
pub async fn write_all(app: &App, tuples: &[Tuple]) -> Result<(), ApiError> {
  for tuple in tuples {
    write(app, tuple).await?;
  }
  Ok(())
}

/// A relation removed; removing one that does not stand changes nothing.
pub async fn remove(app: &App, tuple: &Tuple) -> Result<(), ApiError> {
  app.written().remove(&tuple.key());
  let reach = peers::accounts(&app.settings).map_err(|fault| unchecked(&fault))?;
  peers::call::<Value>(&app.http, &reach, Method::DELETE, "/relations", &[], Some(&tuple.body()))
    .await
    .map(|_| ())
    .map_err(|fault| ApiError::upstream(format!("The account service did not remove a relation: {fault}")))
}

/// The relations a realm's live memories stand in, and what of it has no owner to write.
fn realm_tuples(
  realm: &RealmKey,
  memories: &[Memory],
  ownerless: &mut Vec<String>,
) -> Result<Vec<Tuple>, ApiError> {
  let mut tuples = Vec::new();
  match realm {
    RealmKey::Mine(account) => {
      if let Some(subject) = user(account) {
        tuples.push(Tuple::new(subject, OWNER, account_object(account)));
      }
    }
    RealmKey::Company(company) => {
      let unit = unit(company);
      match &unit {
        Some(subject) => tuples.push(Tuple::new(subject.clone(), OWNER, company_object(company))),
        None => ownerless.push(format!("company {company}, named by no unit id,")),
      }
      for memory in memories {
        let id = memory.id_of()?;
        let mut owner = |creator: &str, what: &str, object: String| match user(creator) {
          Some(subject) => tuples.push(Tuple::new(subject, OWNER, object)),
          None => ownerless.push(format!("{what} {id} of company {company}")),
        };
        if memory.kind == crate::model::CALENDAR_TYPE {
          let calendar = calendar_of(memory, Realm::Organization, Some(company.clone()), None)?;
          owner(&calendar.creator, "calendar", calendar_object(company, id));
          if let (Some(relation), Some(unit)) = (calendar.writers.and_then(writers_relation), &unit) {
            tuples.push(Tuple::new(unit.clone(), relation, calendar_object(company, id)));
          }
        } else if memory.kind == crate::model::EVENT_TYPE {
          let event = event_of(memory, Realm::Organization, Some(company.clone()), None)?;
          owner(&event.creator, "event", event_object(company, id));
        } else if memory.kind == crate::model::RESOURCE_TYPE {
          let resource = resource_of(memory, company)?;
          for keeper in &resource.keepers {
            if let Some(subject) = user(keeper) {
              tuples.push(Tuple::new(subject, EDITOR, resource_object(company, id)));
            }
          }
        } else if memory.kind == crate::model::BOOKING_TYPE {
          let booking = booking_of(memory, Realm::Organization, company)?;
          owner(&booking.booker, "booking", booking_object(company, id));
        }
      }
    }
    RealmKey::Platform => {
      for memory in memories {
        if memory.kind == crate::model::CALENDAR_TYPE || memory.kind == crate::model::EVENT_TYPE {
          ownerless.push(format!("{} {} of the platform's own realm", memory.kind, memory.id_of()?));
        }
      }
    }
    RealmKey::NoCompany => {}
  }
  Ok(tuples)
}

/// The relations of everything the calendar held before it asked the relation store, written once: each
/// account owning its own realm, each company its organization realm, each creator, booker and keeper what
/// they made or keep. What names no owner is written for nobody and logged, so nobody writes it until an owner
/// is settled. A start that finds the record writes nothing.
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
    .any(|memory| memory.key.as_deref() == Some(RECORD_KEY))
  {
    return Ok(());
  }
  let realms: BTreeMap<RealmKey, Vec<Memory>> = match app.cache.lock() {
    Ok(cache) => cache
      .realms
      .iter()
      .map(|(realm, held)| {
        let memories = held
          .calendars
          .values()
          .chain(held.events.values())
          .chain(held.resources.values())
          .chain(held.bookings.values())
          .cloned()
          .collect();
        (realm.clone(), memories)
      })
      .collect(),
    Err(_) => return Err(ApiError::failed("the cache's lock is poisoned")),
  };
  let mut ownerless = Vec::new();
  let mut written = 0usize;
  let mut gone = 0usize;
  for (realm, memories) in &realms {
    for tuple in realm_tuples(realm, memories, &mut ownerless)? {
      match write(app, &tuple).await? {
        Written::Stands => written += 1,
        Written::NoSubject => {
          eprintln!(
            "bmo-calendar: {} no longer stands, so {} is written for nobody",
            tuple.subject,
            tuple.key()
          );
          gone += 1;
        }
      }
    }
  }
  for what in &ownerless {
    eprintln!("bmo-calendar: {what} names no owner; nobody writes it until one is settled");
  }
  let record = json!({
    "key": RECORD_KEY,
    "type": MIGRATION_TYPE,
    "text": "Who owns and writes what the calendar keeps stands in the account service's relations.",
    "actorName": "calendar",
    "labels": {
      "written": written.to_string(),
      "subjectsGone": gone.to_string(),
      "ownerless": ownerless.len().to_string(),
    },
  });
  calls.write(platform, &record).await?;
  Ok(())
}
