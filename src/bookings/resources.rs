//! A company's resources: listed, made, changed, retired, and those free in a span.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Json, Response};
use serde_json::json;

use super::{held, meeting, put, resource_answer, resource_memory};
use crate::api::{
  Answer, Asked, Named, Served, actor, asked_organization, body, checked_id, json_answer, one_line, query,
  times,
};
use crate::app::App;
use crate::booking::{MOST_SEATS, Times, resource_key, resource_labels};
use crate::cache::RealmKey;
use crate::error::ApiError;
use crate::model::{Memory, RESOURCE_TYPE, fresh_id, now_ms};
use crate::peers;
use crate::relations;
use crate::wire::{
  AccountQuery, FreeQuery, NewResource, Page, Repeat, Resource, ResourceChange, ResourcesQuery,
};

/// Whether the caller makes, changes and retires a company's resources: the relation store's `admin` on the
/// company's realm. Resources stand in a company's realm alone.
async fn may_keep_resources(app: &App, asked: &Asked) -> Answer<String> {
  let RealmKey::Company(company) = &asked.realm else {
    return Err(ApiError::no_company());
  };
  let object = relations::company_object(company);
  if relations::holds_any(app, asked.account.as_deref(), &[relations::ADMIN], &object).await? {
    return Ok(company.clone());
  }
  Err(
    ApiError::not_a_writer("Only those who govern the company keep its resources.")
      .who_may(format!("those the account service's relations let govern the company {company}"))
      .next("Ask the company's head to make the change."),
  )
}

/// A resource's keepers recorded as its editors: those it names now hold `editor` on it, those it no longer
/// names hold it no more.
async fn record_keepers(
  app: &App,
  company: &str,
  id: &str,
  before: &[String],
  after: &[String],
) -> Answer<()> {
  let object = relations::resource_object(company, id);
  for gone in before.iter().filter(|keeper| !after.contains(keeper)) {
    if let Some(subject) = relations::user(gone) {
      relations::remove(app, &relations::Tuple::new(subject, relations::EDITOR, object.clone())).await?;
    }
  }
  for keeper in after {
    if let Some(subject) = relations::user(keeper) {
      relations::write(app, &relations::Tuple::new(subject, relations::EDITOR, object.clone())).await?;
    }
  }
  Ok(())
}

/// Whether the account keeps a resource: the relation store's `editor` on it.
pub(super) async fn keeps(app: &App, asked: &Asked, resource: &str, account: &str) -> Answer<bool> {
  let Some(company) = asked.company() else {
    return Ok(false);
  };
  let object = relations::resource_object(company, resource);
  relations::holds_any(app, Some(account), &[relations::EDITOR], &object).await
}

/// A resource's fields in their shape, its keepers each of the company.
async fn checked_resource(app: &App, company: &str, resource: &mut Resource) -> Answer<()> {
  resource.name = one_line(&resource.name, "name")?;
  resource.kind = one_line(&resource.kind, "kind")?;
  if resource.place.contains('\n') {
    return Err(ApiError::bad_request("A place is one line."));
  }
  resource.place = resource.place.trim().to_owned();
  if !(1..=MOST_SEATS).contains(&resource.seats) {
    return Err(ApiError::bad_request("Seats are a whole number from 1 to 10000."));
  }
  let mut keepers: Vec<String> = Vec::new();
  for keeper in resource.keepers.iter().map(|keeper| keeper.trim()).filter(|keeper| !keeper.is_empty()) {
    if keeper.chars().count() > 200 || keeper.contains(',') {
      return Err(ApiError::bad_request("A keeper is an account key of at most 200 characters."));
    }
    if !keepers.iter().any(|known| known == keeper) {
      keepers.push(keeper.to_owned());
    }
  }
  if resource.approval && keepers.is_empty() {
    return Err(ApiError::bad_request("A resource whose bookings wait for approval has a keeper."));
  }
  for keeper in &keepers {
    let stands = peers::company_of(&app.http, &app.settings, keeper).await?;
    if stands.is_none_or(|stands| stands.id != company) {
      return Err(ApiError::not_in_company(format!("The keeper {keeper} stands in no company {company}.")));
    }
  }
  resource.keepers = keepers;
  Ok(())
}

async fn write_resource(
  app: &Arc<App>,
  asked: &Asked,
  resource: &Resource,
  standing: Option<&Memory>,
) -> Answer<Memory> {
  let brain = app.made_brain(&asked.realm).await?;
  let body = json!({
    "actorName": actor(asked)?,
    "text": resource.name,
    "labels": resource_labels(resource),
  });
  put(app, (&asked.realm, brain), (RESOURCE_TYPE, resource_key(&resource.id)), standing, body).await
}

pub(super) async fn list_resources(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(realm): Path<String>,
  given: Result<Query<ResourcesQuery>, QueryRejection>,
) -> Answer<Json<Page<Resource>>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked_organization(app, &headers, &realm, named).await?;
  app.realm(&asked.realm, false).await?;
  let mut items = Vec::new();
  for memory in held(app, &asked.realm).0 {
    let resource = resource_answer(&asked.realm, &memory)?;
    if given.kind.as_ref().is_none_or(|kind| *kind == resource.kind) {
      items.push(resource);
    }
  }
  items.sort_by(|a, b| (&a.kind, &a.place, &a.name, &a.id).cmp(&(&b.kind, &b.place, &b.name, &b.id)));
  Ok(Json(Page { items, more: false }))
}

pub(super) async fn create_resource(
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
  let company = may_keep_resources(app, &asked).await?;
  let new: NewResource = body(&bytes)?;
  let id = new.id.clone().unwrap_or_else(fresh_id);
  checked_id(&id, "An id")?;
  app.realm(&asked.realm, false).await?;
  let standing = resource_memory(app, &asked.realm, &id);
  let known = standing.as_ref().map(|memory| resource_answer(&asked.realm, memory)).transpose()?;
  let now = now_ms();
  let mut resource = Resource {
    id,
    company: company.clone(),
    name: new.name,
    kind: new.kind,
    place: new.place,
    seats: new.seats,
    approval: new.approval,
    keepers: new.keepers,
    creator: match &known {
      Some(known) => known.creator.clone(),
      None => asked.author()?,
    },
    created_at: known.as_ref().map_or(now, |known| known.created_at),
    changed_at: now,
  };
  checked_resource(app, &company, &mut resource).await?;
  let before = known.as_ref().map(|known| known.keepers.clone()).unwrap_or_default();
  record_keepers(app, &company, &resource.id, &before, &resource.keepers).await?;
  let written = write_resource(app, &asked, &resource, standing.as_ref()).await?;
  let status = if standing.is_some() { StatusCode::OK } else { StatusCode::CREATED };
  Ok(json_answer(status, resource_answer(&asked.realm, &written)?))
}

pub(super) async fn change_resource(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<AccountQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Json<Resource>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked_organization(app, &headers, &realm, named).await?.for_writing()?;
  let change: ResourceChange = body(&bytes)?;
  app.realm(&asked.realm, false).await?;
  let Some(memory) = resource_memory(app, &asked.realm, &id) else {
    return Err(ApiError::not_found(format!("The company holds no live resource {id}.")));
  };
  let company = may_keep_resources(app, &asked).await?;
  let mut resource = resource_answer(&asked.realm, &memory)?;
  let before = resource.keepers.clone();
  resource.name = change.name.unwrap_or(resource.name);
  resource.kind = change.kind.unwrap_or(resource.kind);
  resource.place = change.place.unwrap_or(resource.place);
  resource.seats = change.seats.unwrap_or(resource.seats);
  resource.approval = change.approval.unwrap_or(resource.approval);
  resource.keepers = change.keepers.unwrap_or(resource.keepers);
  checked_resource(app, &company, &mut resource).await?;
  record_keepers(app, &company, &resource.id, &before, &resource.keepers).await?;
  let written = write_resource(app, &asked, &resource, Some(&memory)).await?;
  resource_answer(&asked.realm, &written).map(Json)
}

pub(super) async fn retire_resource(
  State(served): State<Served>,
  headers: HeaderMap,
  Path((realm, id)): Path<(String, String)>,
  given: Result<Query<AccountQuery>, QueryRejection>,
) -> Answer<StatusCode> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account, given.holder_name, given.company);
  let asked = asked_organization(app, &headers, &realm, named).await?.for_writing()?;
  let brain = app.realm(&asked.realm, false).await?;
  let (Some(brain), Some(memory)) = (brain, resource_memory(app, &asked.realm, &id)) else {
    return Err(ApiError::not_found(format!("The company holds no live resource {id}.")));
  };
  may_keep_resources(app, &asked).await?;
  let _writing = app.booking_lock.lock().await;
  let calls = app.brain()?;
  let actor = actor(&asked)?;
  let moved = calls.done(brain, memory.id, &actor, "retired").await?;
  app.take_in(&asked.realm, &moved);
  for booking in held(app, &asked.realm).1.into_iter().filter(|booking| booking.label("resource") == id) {
    let moved = calls.done(brain, booking.id, &actor, "retired with its resource").await?;
    app.take_in(&asked.realm, &moved);
  }
  Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn free_resources(
  State(served): State<Served>,
  headers: HeaderMap,
  Path(realm): Path<String>,
  given: Result<Query<FreeQuery>, QueryRejection>,
) -> Answer<Json<Page<Resource>>> {
  let app = &served.app;
  let given = query(given)?;
  let named = Named::of(given.account.clone(), given.holder_name.clone(), given.company.clone());
  let asked = asked_organization(app, &headers, &realm, named).await?;
  let (start, end) = times(&given.start, &given.end)?;
  let wanted = Times {
    start,
    end,
    repeat: given.repeat.unwrap_or(Repeat::None),
    skip: Vec::new(),
  };
  let seats = given.seats.unwrap_or(1);
  app.realm(&asked.realm, false).await?;
  let (resources, bookings) = held(app, &asked.realm);
  let mut items = Vec::new();
  for memory in &resources {
    let resource = resource_answer(&asked.realm, memory)?;
    if resource.seats < seats || given.kind.as_ref().is_some_and(|kind| *kind != resource.kind) {
      continue;
    }
    if meeting(&bookings, &resource.id, &wanted, &[])?.is_none() {
      items.push(resource);
    }
  }
  items.sort_by(|a, b| (a.seats, &a.name, &a.id).cmp(&(b.seats, &b.name, &b.id)));
  Ok(Json(Page { items, more: false }))
}
