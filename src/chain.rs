//! The delegation chain as the calendar asks it (`docs/design.md`, 「Resources and bookings」): the one kind a
//! company's resources are guarded by, declared on the account service the first time a keeper of them is
//! judged, and the skeleton's reach over a company's resources judged by it, so a head of the company or of a
//! unit above it keeps them and nobody else does.

use std::sync::atomic::Ordering;
use std::time::Duration;

use bmo_app_service::{Acting, Chain, Owner, Reach, unchecked};
use serde_json::{Value, json};

use crate::app::App;
use crate::error::ApiError;
use crate::peers;

/// The kind a company's resources are guarded by: a company's link of it is written by the company's heads.
pub const RESOURCES: &str = "calendar.resources";

/// The name the calendar declares its kinds under.
const DECLARED_BY: &str = "bmo-calendar";

/// How long one ask of the chain waits: no clock bounds it, as none bounds any call the calendar makes.
const WAIT: Duration = Duration::MAX;

/// Every kind the calendar declares, in the fields the account service takes a kind in.
pub fn kinds() -> Vec<Value> {
  vec![json!({
    "key": RESOURCES,
    "description": "Who keeps a company's resources in the calendar: the heads of the company and of the units above it.",
    "shape": "flag",
    "choices": [],
    "mode": "nearest",
    "rules": false,
    "levels": ["unit"],
    "unitPermission": "manage",
    "personWriter": "heads",
    "default": false,
  })]
}

/// The account service's chain as the settings reach it now, the calendar's kinds declared on it once.
async fn chain(app: &App) -> Result<Chain, ApiError> {
  let reach = peers::accounts(&app.settings)?;
  // The account service is asked over the road the base gives its address: its socket beside its port
  // where one answers on this machine, its address everywhere else.
  let chain =
    Chain::new(&reach.address, &reach.token, DECLARED_BY, WAIT).with_road(bmo_app_transport::apply);
  if !app.kinds_declared.load(Ordering::Acquire) {
    chain.declare(&kinds()).await.map_err(|_| ApiError::from(unchecked()))?;
    app.kinds_declared.store(true, Ordering::Release);
  }
  Ok(chain)
}

/// Whether `account` keeps the resources of `company`: where the chain answers the company's link of
/// [`RESOURCES`] to them as one who writes it, which a head of the company is.
pub async fn keeps_resources(app: &App, account: &str, company: &str) -> Result<bool, ApiError> {
  let (Ok(person), Ok(unit)) = (account.parse::<i64>(), company.parse::<i64>()) else {
    return Ok(false);
  };
  let chain = chain(app).await?;
  let mut reach = Reach::new(&chain, RESOURCES, Acting::Person(person));
  Ok(reach.writes(&Owner::unit(unit)).await?)
}
