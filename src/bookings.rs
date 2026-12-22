//! A company's resources and their bookings (`docs/design.md`, 「Resources and bookings」; `docs/api.md`,
//! 「Resources and bookings」): the routes, the one writer that keeps two bookings of a resource from meeting and
//! the keepers' decisions; the resources' own routes and the beat's tellings stand in the modules under this
//! one.

mod resources;
mod tellings;

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Json, Response};
use axum::routing::{get, patch, post};
use chrono::NaiveDateTime;
use serde_json::{Value, json};

use self::resources::keeps;
use crate::alarms;
use crate::api::{
  Answer, Asked, Named, Served, actor, asked, asked_organization, body, checked_id, json_answer,
  named_occurrence, one_line, own_company, query, span, times,
};
use crate::app::App;
use crate::booking::{
  Times, booking_key, booking_labels, booking_of, first_meeting, holds_span, requested_at, resource_of,
};
use crate::cache::RealmKey;
use crate::error::ApiError;
use crate::events::Scope;
use crate::model::{
  BOOKING_TYPE, Memory, epoch_of, fresh_id, local_text, now_ms, parse_local, skipped, spans_between,
};
use crate::relations;
use crate::wire::{
  AccountQuery, Booking, BookingChange, BookingDecided, BookingState, BookingsQuery, CancelQuery, Decision,
  NewBooking, Page, Realm, Repeat, Resource,
};

pub use tellings::tell_due;

/// The routes of resources and bookings, under the same guard as the screens' others.
pub fn routes() -> Router<Served> {
  Router::new()
    .route("/{realm}/resources", get(resources::list_resources).post(resources::create_resource))
    .route("/{realm}/resources/free", get(resources::free_resources))
    .route(
      "/{realm}/resources/{resourceId}",
      patch(resources::change_resource).delete(resources::retire_resource),
    )
    .route("/{realm}/bookings", get(list_bookings).post(create_booking))
    .route("/{realm}/bookings/requests", get(list_requests))
    .route(
      "/{realm}/bookings/{bookingId}",
      get(read_booking).patch(change_booking).delete(cancel_booking),
    )
    .route("/{realm}/bookings/{bookingId}/decision", post(decide))
}

// ---------------------------------------------------------------------------------------------------------
// The cache, as these routes read it

/// A realm's live resources and bookings as they stand now.
fn held(app: &App, realm: &RealmKey) -> (Vec<Memory>, Vec<Memory>) {
  app
    .cache()
    .realms
    .get(realm)
    .map(|held| (held.resources.values().cloned().collect(), held.bookings.values().cloned().collect()))
    .unwrap_or_default()
}

fn resource_memory(app: &App, realm: &RealmKey, id: &str) -> Option<Memory> {
  held(app, realm).0.into_iter().find(|memory| memory.own_id() == Some(id))
}

fn booking_memory(app: &App, realm: &RealmKey, id: &str) -> Option<Memory> {
  held(app, realm).1.into_iter().find(|memory| memory.own_id() == Some(id))
}

/// The company word of a realm's rows.
fn company_word(realm: &RealmKey) -> String {
  realm.company().unwrap_or_default()
}

fn resource_answer(realm: &RealmKey, memory: &Memory) -> Answer<Resource> {
  resource_of(memory, &company_word(realm))
}

fn booking_answer(realm: &RealmKey, read_in: Realm, memory: &Memory) -> Answer<Booking> {
  booking_of(memory, read_in, &company_word(realm))
}

/// A booking's or a resource's memory written, unless the standing one already holds the words and labels.
async fn put(
  app: &App,
  at: (&RealmKey, i64),
  named: (&str, String),
  standing: Option<&Memory>,
  body: Value,
) -> Answer<Memory> {
  if let Some(memory) = standing
    && body["text"].as_str() == Some(memory.text.as_str())
    && serde_json::to_value(&memory.labels).ok().as_ref() == Some(&body["labels"])
    && body["validFrom"].as_i64().is_none_or(|from| from == memory.valid_from)
  {
    return Ok(memory.clone());
  }
  app.put_memory(at, named, standing, body).await
}

/// The tellings of requests and decisions made soon, apart from the call that made them.
fn tell_soon(app: &Arc<App>) {
  let app = Arc::clone(app);
  tokio::spawn(async move {
    if let Err(why) = alarms::tell_bookings(&app).await {
      eprintln!("bmo-calendar: a booking's telling failed: {}", why.error);
    }
  });
}

// ---------------------------------------------------------------------------------------------------------
// Bookings

/// An all-day booking's span widened to its days whole: from its first day's midnight to the midnight after
/// its last.
fn whole_days(booking: &mut Booking) {
  let (Some(start), Some(end)) = (parse_local(&booking.start), parse_local(&booking.end)) else {
    return;
  };
  if !booking.all_day {
    return;
  }
  let first = start.date().and_time(chrono::NaiveTime::MIN);
  let last = if end.time() == chrono::NaiveTime::MIN {
    end
  } else {
    end.date().and_time(chrono::NaiveTime::MIN) + chrono::Duration::days(1)
  };
  booking.start = local_text(first);
  booking.end = local_text(last);
}

/// The standing booking of a resource a span would meet, and the first occurrence of the span that meets it:
/// every requested or booked one but those named.
fn meeting(
  bookings: &[Memory],
  resource: &str,
  wanted: &Times,
  except: &[&str],
) -> Answer<Option<(Memory, String)>> {
  bookings
    .iter()
    .filter(|memory| memory.label("resource") == resource)
    .filter(|memory| memory.own_id().is_some_and(|id| !except.contains(&id)))
    .map(|memory| {
      let booking = booking_of(memory, Realm::Organization, "")?;
      if !holds_span(booking.state) {
        return Ok(None);
      }
      let other = Times::of_memory(memory)?;
      Ok(first_meeting(wanted, &other).map(|at| (memory.clone(), at)))
    })
    .find_map(Result::transpose)
    .transpose()
}

/// A booking's span refused where it meets another standing booking of its resource.
fn refuse_meeting(bookings: &[Memory], booking: &Booking, skip: &[String], except: &[&str]) -> Answer<()> {
  if !holds_span(booking.state) {
    return Ok(());
  }
  let wanted =
    Times::of(booking, skip.to_vec()).ok_or_else(|| ApiError::bad_request("the times do not read"))?;
  match meeting(bookings, &booking.resource_id, &wanted, except)? {
    Some((other, at)) => Err(ApiError::overlap(format!(
      "The booking meets the booking \"{}\" ({}) of the same resource, first at its occurrence starting {at}.",
      other.text,
      other.own_id().unwrap_or_default()
    ))),
    None => Ok(()),
  }
}

/// The state a written booking stands in: requested on a resource that waits for approval where the writer
/// keeps it not, else booked.
fn arriving_state(resource: &Resource, keeps: bool) -> BookingState {
  if resource.approval && !keeps { BookingState::Requested } else { BookingState::Booked }
}

/// A booking brought to the state a write that moved its span leaves it in.
fn arrive(booking: &mut Booking, resource: &Resource, keeps: bool, now: i64) -> Option<i64> {
  booking.state = arriving_state(resource, keeps);
  booking.decided_by = None;
  booking.decided_at = None;
  booking.reason = None;
  (booking.state == BookingState::Requested).then_some(now)
}

/// The supervisor whose voice tells a booking's booker after a write by `account` through the tool session of
/// `holder`: the booker's own supervisor makes it theirs; a keeper's write or one from a screen keeps the
/// standing one.
fn voice_after(
  account: &str,
  booker: &str,
  holder: Option<&str>,
  standing: Option<&Booking>,
) -> Option<String> {
  let standing = standing.and_then(|booking| booking.set_by.clone());
  if account == booker { holder.map(str::to_owned).or(standing) } else { standing }
}

/// Whether the caller changes or cancels a booking: the relation store's `owner` of it, its booker, or `editor`
/// on its live resource, a keeper.
async fn may_change(
  app: &App,
  asked: &Asked,
  booking: &Booking,
  resource: Option<&Resource>,
) -> Answer<()> {
  if let Some(company) = asked.company() {
    let mut asking = vec![(relations::OWNER, relations::booking_object(company, &booking.id))];
    if let Some(resource) = resource {
      asking.push((relations::EDITOR, relations::resource_object(company, &resource.id)));
    }
    if relations::any_of(app, asked.account.as_deref(), &asking).await? {
      return Ok(());
    }
  }
  Err(
    ApiError::not_a_writer("Only its booker and a keeper of its resource change this booking.")
      .who_may("the booking's booker and the keepers of its resource")
      .next("Ask the booker or a keeper of the resource to change it."),
  )
}

/// A booking written, its skips and the moment it came to stand requested with it.
async fn write_booking(
  app: &Arc<App>,
  asked: &Asked,
  brain: i64,
  booking: &Booking,
  (skip, requested): (&[String], Option<i64>),
  standing: Option<&Memory>,
) -> Answer<Memory> {
  let (start, _) = times(&booking.start, &booking.end)?;
  let body = json!({
    "actorName": actor(asked)?,
    "text": booking.title,
    "validFrom": epoch_of(start),
    "labels": booking_labels(booking, skip, requested),
  });
  put(app, (&asked.realm, brain), (BOOKING_TYPE, booking_key(&booking.id)), standing, body).await
}

/// The live resource a booking stands on, where one stands; a resource whose row does not read is a failure.
fn standing_resource(app: &App, realm: &RealmKey, id: &str) -> Answer<Option<Resource>> {
  resource_memory(app, realm, id)
    .map(|memory| resource_answer(realm, &memory))
    .transpose()
}

/// The live resource a booking is written on, or `unknown-resource`.
fn live_resource(app: &App, realm: &RealmKey, id: &str) -> Answer<Resource> {
  standing_resource(app, realm, id)?.ok_or_else(|| ApiError::unknown_resource(id))
}

async fn create_booking(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(realm): Path<String>,
  given: Result<Query<AccountQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Response> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked_organization(app, &headers, &realm, named).await?.for_writing()?;
  let new: NewBooking = body(&bytes)?;
  let id = new.id.clone().unwrap_or_else(fresh_id);
  checked_id(&id, "An id")?;
  let title = one_line(&new.title, "title")?;
  times(&new.start, &new.end)?;
  let account = asked.author()?;
  let brain = app.made_brain(&asked.realm).await?;
  let _writing = app.booking_lock.lock().await;
  let resource = live_resource(app, &asked.realm, &new.resource_id)?;
  let standing = booking_memory(app, &asked.realm, &id);
  let known = standing
    .as_ref()
    .map(|memory| booking_answer(&asked.realm, Realm::Organization, memory))
    .transpose()?;
  if let Some(known) = &known {
    let kept = standing_resource(app, &asked.realm, &known.resource_id)?;
    may_change(app, &asked, known, kept.as_ref()).await?;
  } else if let (Some(company), Some(subject)) = (asked.company(), relations::user(&account)) {
    relations::write(
      app,
      &relations::Tuple::new(subject, relations::OWNER, relations::booking_object(company, &id)),
    )
    .await?;
  }
  let keeps_it = keeps(app, &asked, &resource.id, &account).await?;
  let now = now_ms();
  let booker = known.as_ref().map_or_else(|| account.clone(), |known| known.booker.clone());
  let set_by = voice_after(&account, &booker, asked.caller.holder.as_deref(), known.as_ref());
  let mut booking = Booking {
    id: id.clone(),
    realm: Realm::Organization,
    company: company_word(&asked.realm),
    resource_id: resource.id.clone(),
    title,
    start: new.start.clone(),
    end: new.end.clone(),
    all_day: new.all_day.unwrap_or(false),
    repeat: new.repeat.unwrap_or(Repeat::None),
    occurrence: None,
    booker,
    set_by,
    state: BookingState::Booked,
    decided_by: None,
    decided_at: None,
    reason: None,
    created_at: known.as_ref().map_or(now, |known| known.created_at),
    changed_at: now,
  };
  whole_days(&mut booking);
  let requested = match (&known, &standing) {
    (Some(known), Some(memory)) if !moved(known, &booking) && known.state != BookingState::Refused => {
      booking.state = known.state;
      booking.decided_by = known.decided_by.clone();
      booking.decided_at = known.decided_at;
      booking.reason = known.reason.clone();
      requested_at(memory)?
    }
    _ => arrive(&mut booking, &resource, keeps_it, now),
  };
  let skip = standing.as_ref().map(skipped).unwrap_or_default();
  refuse_meeting(&held(app, &asked.realm).1, &booking, &skip, &[id.as_str()])?;
  let written = write_booking(app, &asked, brain, &booking, (&skip, requested), standing.as_ref()).await?;
  if booking.state == BookingState::Requested {
    tell_soon(app);
  }
  let status = if standing.is_some() { StatusCode::OK } else { StatusCode::CREATED };
  Ok(json_answer(status, booking_answer(&asked.realm, Realm::Organization, &written)?))
}

/// Whether a write moves a booking: its span, all-day, repeat or resource changed.
fn moved(before: &Booking, after: &Booking) -> bool {
  before.start != after.start
    || before.end != after.end
    || before.all_day != after.all_day
    || before.repeat != after.repeat
    || before.resource_id != after.resource_id
}

async fn change_booking(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<AccountQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Json<Booking>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked_organization(app, &headers, &realm, named).await?.for_writing()?;
  let change: BookingChange = body(&bytes)?;
  let brain = app.realm(&asked.realm, false).await?;
  let account = asked.author()?;
  let _writing = app.booking_lock.lock().await;
  let (Some(brain), Some(memory)) = (brain, booking_memory(app, &asked.realm, &id)) else {
    return Err(ApiError::not_found(format!("The company holds no live booking {id}.")));
  };
  let standing = booking_answer(&asked.realm, Realm::Organization, &memory)?;
  let kept = standing_resource(app, &asked.realm, &standing.resource_id)?;
  may_change(app, &asked, &standing, kept.as_ref()).await?;
  let resource_id = change.resource_id.clone().unwrap_or_else(|| standing.resource_id.clone());
  let resource = live_resource(app, &asked.realm, &resource_id)?;
  let keeps_it = keeps(app, &asked, &resource.id, &account).await?;
  let mut next = standing.clone();
  next.set_by = voice_after(&account, &standing.booker, asked.caller.holder.as_deref(), Some(&standing));
  next.resource_id = resource_id;
  if let Some(title) = &change.title {
    next.title = one_line(title, "title")?;
  }
  next.all_day = change.all_day.unwrap_or(next.all_day);
  next.changed_at = now_ms();
  let skip = skipped(&memory);
  let bookings = held(app, &asked.realm).1;
  let Some(occurrence) = change.occurrence.clone() else {
    next.start = change.start.clone().unwrap_or(next.start);
    next.end = change.end.clone().unwrap_or(next.end);
    next.repeat = change.repeat.unwrap_or(next.repeat);
    times(&next.start, &next.end)?;
    whole_days(&mut next);
    let mut requested = requested_at(&memory)?;
    if moved(&standing, &next) || standing.state == BookingState::Refused {
      let now = next.changed_at;
      requested = arrive(&mut next, &resource, keeps_it, now);
    }
    refuse_meeting(&bookings, &next, &skip, &[id.as_str()])?;
    let written = write_booking(app, &asked, brain, &next, (&skip, requested), Some(&memory)).await?;
    if next.state == BookingState::Requested {
      tell_soon(app);
    }
    return booking_answer(&asked.realm, Realm::Organization, &written).map(Json);
  };
  // One occurrence changed on its own: the series skips it, and it stands as a booking of its own.
  let (start, end) = times(&standing.start, &standing.end)?;
  let at = named_occurrence(start, standing.repeat, &skip, &occurrence)?;
  let mut series_skip = skip.clone();
  series_skip.push(occurrence);
  let mut series = standing.clone();
  series.changed_at = next.changed_at;
  let mut own = next.clone();
  own.id = fresh_id();
  own.repeat = Repeat::None;
  own.created_at = next.changed_at;
  let as_it_was = Booking {
    start: local_text(at),
    end: local_text(at + (end - start)),
    repeat: Repeat::None,
    ..standing.clone()
  };
  own.start = change.start.clone().unwrap_or_else(|| as_it_was.start.clone());
  own.end = change.end.clone().unwrap_or_else(|| as_it_was.end.clone());
  times(&own.start, &own.end)?;
  whole_days(&mut own);
  let mut requested = requested_at(&memory)?;
  if moved(&as_it_was, &own) || standing.state == BookingState::Refused {
    let now = own.changed_at;
    requested = arrive(&mut own, &resource, keeps_it, now);
  }
  // The series, with the occurrence skipped, stands beside the new booking; the two are checked as they will be.
  let mut after: Vec<Memory> =
    bookings.into_iter().filter(|other| other.own_id() != Some(id.as_str())).collect();
  let mut series_memory = memory.clone();
  series_memory.labels = booking_labels(&series, &series_skip, requested_at(&memory)?);
  after.push(series_memory);
  refuse_meeting(&after, &own, &[], &[own.id.as_str()])?;
  write_booking(app, &asked, brain, &series, (&series_skip, requested_at(&memory)?), Some(&memory)).await?;
  let written = write_booking(app, &asked, brain, &own, (&[], requested), None).await?;
  if own.state == BookingState::Requested {
    tell_soon(app);
  }
  booking_answer(&asked.realm, Realm::Organization, &written).map(Json)
}

async fn cancel_booking(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<CancelQuery>, QueryRejection>,
) -> Answer<StatusCode> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked_organization(app, &headers, &realm, named).await?.for_writing()?;
  let brain = app.realm(&asked.realm, false).await?;
  asked.author()?;
  let _writing = app.booking_lock.lock().await;
  let (Some(brain), Some(memory)) = (brain, booking_memory(app, &asked.realm, &id)) else {
    return Err(ApiError::not_found(format!("The company holds no live booking {id}.")));
  };
  let standing = booking_answer(&asked.realm, Realm::Organization, &memory)?;
  let kept = standing_resource(app, &asked.realm, &standing.resource_id)?;
  may_change(app, &asked, &standing, kept.as_ref()).await?;
  match given.occurrence {
    None => {
      let moved = app.brain()?.done(brain, memory.id, &actor(&asked)?, "cancelled").await?;
      app.take_in(&asked.realm, &moved);
    }
    Some(occurrence) => {
      let (start, _) = times(&standing.start, &standing.end)?;
      let mut skip = skipped(&memory);
      named_occurrence(start, standing.repeat, &skip, &occurrence)?;
      skip.push(occurrence);
      write_booking(app, &asked, brain, &standing, (&skip, requested_at(&memory)?), Some(&memory)).await?;
    }
  }
  Ok(StatusCode::NO_CONTENT)
}

async fn decide(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<AccountQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Json<Booking>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked_organization(app, &headers, &realm, named).await?.for_writing()?;
  let decision: Decision = body(&bytes)?;
  let brain = app.realm(&asked.realm, false).await?;
  let account = asked.author()?;
  let _writing = app.booking_lock.lock().await;
  let (Some(brain), Some(memory)) = (brain, booking_memory(app, &asked.realm, &id)) else {
    return Err(ApiError::not_found(format!("The company holds no live booking {id}.")));
  };
  let mut booking = booking_answer(&asked.realm, Realm::Organization, &memory)?;
  let keeps = match standing_resource(app, &asked.realm, &booking.resource_id)? {
    Some(resource) => keeps(app, &asked, &resource.id, &account).await?,
    None => false,
  };
  if !keeps {
    return Err(
      ApiError::not_a_keeper("Only a keeper of its resource decides a booking.")
        .who_may("the keepers of the booking's resource")
        .next("Ask a keeper of the resource to decide it."),
    );
  }
  if booking.state != BookingState::Requested {
    return Err(ApiError::not_requested(&id));
  }
  booking.state = if decision.approve { BookingState::Booked } else { BookingState::Refused };
  booking.decided_by = Some(account);
  booking.decided_at = Some(now_ms());
  booking.reason = if decision.approve {
    None
  } else {
    decision
      .reason
      .map(|reason| reason.trim().replace('\n', " "))
      .filter(|reason| !reason.is_empty())
  };
  let skip = skipped(&memory);
  let written =
    write_booking(app, &asked, brain, &booking, (&skip, requested_at(&memory)?), Some(&memory)).await?;
  app.events.publish(
    "booking.decided",
    BookingDecided {
      company: booking.company.clone(),
      booking_id: booking.id.clone(),
      state: booking.state,
      title: booking.title.clone(),
    },
    Scope::Account(booking.booker.clone()),
  );
  tell_soon(app);
  booking_answer(&asked.realm, Realm::Organization, &written).map(Json)
}

async fn read_booking(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<AccountQuery>, QueryRejection>,
) -> Answer<Json<Booking>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked_organization(app, &headers, &realm, named).await?;
  app.realm(&asked.realm, false).await?;
  let Some(memory) = booking_memory(app, &asked.realm, &id) else {
    return Err(ApiError::not_found(format!("The company holds no live booking {id}.")));
  };
  booking_answer(&asked.realm, Realm::Organization, &memory).map(Json)
}

/// The rows of one booking that overlap a span: itself, or one per occurrence of a repeating booking.
fn rows(booking: &Booking, memory: &Memory, low: NaiveDateTime, high: NaiveDateTime) -> Vec<Booking> {
  let (Some(start), Some(end)) = (parse_local(&booking.start), parse_local(&booking.end)) else {
    return Vec::new();
  };
  spans_between((start, end), booking.repeat, &skipped(memory), low, high)
    .into_iter()
    .map(|(at, until)| Booking {
      start: local_text(at),
      end: local_text(until),
      occurrence: (booking.repeat != Repeat::None).then(|| local_text(at)),
      ..booking.clone()
    })
    .collect()
}

async fn list_bookings(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(realm): Path<String>,
  given: Result<Query<BookingsQuery>, QueryRejection>,
) -> Answer<Json<Page<Booking>>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked(app, &headers, &realm, named).await?;
  let (low, high) = span(&given.start, &given.end)?;
  // A booker's own realm shows its bookings of its own company, every state of them.
  let kept = match &asked.realm {
    RealmKey::Mine(account) => {
      own_company(app, Some(account)).await?.map_or(RealmKey::NoCompany, RealmKey::Company)
    }
    organization => organization.clone(),
  };
  app.realm(&kept, false).await?;
  let mut items = Vec::new();
  for memory in held(app, &kept).1 {
    let booking = booking_answer(&kept, asked.realm.realm(), &memory)?;
    let shown = match &asked.realm {
      RealmKey::Mine(account) => booking.booker == *account,
      _ => {
        holds_span(booking.state)
          && given.resource_id.as_ref().is_none_or(|resource| *resource == booking.resource_id)
      }
    };
    if shown {
      items.extend(rows(&booking, &memory, low, high));
    }
  }
  items.sort_by(|a, b| (&a.start, &a.id).cmp(&(&b.start, &b.id)));
  Ok(Json(Page { items, more: false }))
}

async fn list_requests(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(realm): Path<String>,
  given: Result<Query<AccountQuery>, QueryRejection>,
) -> Answer<Json<Page<Booking>>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked_organization(app, &headers, &realm, named).await?;
  app.realm(&asked.realm, false).await?;
  let Some(account) = asked.account.clone() else {
    return Ok(Json(Page {
      items: Vec::new(),
      more: false,
    }));
  };
  let (resources, bookings) = held(app, &asked.realm);
  let ids: Vec<String> = resources
    .iter()
    .map(|memory| resource_answer(&asked.realm, memory).map(|resource| resource.id))
    .collect::<Answer<_>>()?;
  let (Some(company), Some(subject)) = (asked.company(), relations::user(&account)) else {
    return Ok(Json(Page {
      items: Vec::new(),
      more: false,
    }));
  };
  let asking: Vec<relations::Tuple> = ids
    .iter()
    .map(|id| {
      relations::Tuple::new(subject.clone(), relations::EDITOR, relations::resource_object(company, id))
    })
    .collect();
  let held_by = relations::checks(app, &asking).await?;
  let kept: Vec<String> =
    ids.into_iter().zip(held_by).filter(|(_, keeps)| *keeps).map(|(id, _)| id).collect();
  let mut waiting: Vec<(i64, Booking)> = Vec::new();
  for memory in &bookings {
    let booking = booking_answer(&asked.realm, Realm::Organization, memory)?;
    if booking.state == BookingState::Requested && kept.contains(&booking.resource_id) {
      waiting.push((requested_at(memory)?.unwrap_or(booking.changed_at), booking));
    }
  }
  waiting.sort_by(|a, b| (a.0, &a.1.id).cmp(&(b.0, &b.1.id)));
  Ok(Json(Page {
    items: waiting.into_iter().map(|(_, booking)| booking).collect(),
    more: false,
  }))
}
