//! What the unit's own design allows, declared to the account service (`relations.toml`, `docs/api.md`,
//! 「Who calls」): the unit calls the account service under its own key once it starts, and the whole list replaces what
//! it declared before.

use std::sync::Arc;
use std::time::Duration;

use bmo_app_service::{Chain, DeclarationRefused, Designed, identity_key, read_designed};

use crate::app::App;
use crate::peers::{self, NAMESPACE};
use crate::settings::Settings;

/// The unit's relations, as the file at the repository's root states them.
pub const RELATIONS: &str = include_str!("../relations.toml");

/// How long the account service has to answer one declaration.
const WAIT: Duration = Duration::from_secs(30);

/// The lines of the unit's own `relations.toml`.
pub fn lines() -> Result<Vec<Designed>, String> {
  read_designed(RELATIONS)
}

/// The relations declared as soon as the account service answers, asked again after `pause` while it does not. Where
/// the unit has no key, or no account service is named anywhere, nothing is asked: the standalone unit. A refusal is
/// the error, since asking again does not change it.
pub async fn declare(settings: &Settings, pause: Duration) -> Result<(), String> {
  let Ok(reach) = peers::accounts(settings) else {
    return Ok(());
  };
  let key = identity_key(&settings.data_root(), NAMESPACE)?;
  let chain = Chain::new(&reach.address, &reach.token, NAMESPACE, WAIT)
    .with_road(|builder, address| bmo_app_transport::apply(builder.no_proxy(), address));
  chain
    .declare_when_answered(&key, &lines()?, pause)
    .await
    .map_err(|why: DeclarationRefused| why.to_string())
}

/// The declaration begun in the background: a refusal or a missing key is said once in the journal, and the unit
/// serves all the same.
pub fn start(app: &Arc<App>, pause: Duration) {
  let settings = app.settings.clone();
  tokio::spawn(async move {
    if let Err(why) = declare(&settings, pause).await {
      eprintln!("bmo-calendar: the relations were not declared: {why}");
    }
  });
}
