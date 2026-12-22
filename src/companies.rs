//! The companies (`docs/design.md`, 「Two realms, kept apart」; `docs/api.md`, 「Companies」): the companies a
//! caller reads, and a company's picture.

use std::collections::BTreeSet;

use axum::Router;
use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::Json;
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;

use crate::api::{Answer, Named, Served, asked_organization, caller, own_realm, query};
use crate::cache::RealmKey;
use crate::error::ApiError;
use crate::peers;
use crate::realm::PLATFORM;
use crate::relations;
use crate::wire::{AccountQuery, Company, Page};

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
