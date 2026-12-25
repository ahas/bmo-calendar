//! The services filling the slots the calendar uses (bmo-app-sdk's `docs/slots.md`), found by the slot's name in
//! the account service's list of attachments and called under the unit's own key alone.

use std::sync::OnceLock;

use bmo_app_service::attach::{Account, Slots};
use serde_json::Value;

use super::{AGAIN, CallFault, Http, Reach, accounts, address, answered, own_key};
use crate::settings::Settings;

/// The slot of the machines and what runs on them.
pub const MACHINES: &str = "agency/machines";
/// The slot of the access tokens of a person's account.
pub const PERSON_TOKENS: &str = "common/person-tokens";

/// The fillers of the slots, the list they are read off kept as long as `Slots` keeps it.
#[derive(Default)]
pub struct Filled {
  slots: OnceLock<Slots>,
}

impl Filled {
  /// The service filling `slot`; none where nothing does.
  pub async fn reach(&self, settings: &Settings, slot: &'static str) -> Result<Option<Reach>, CallFault> {
    let key = own_key(settings)
      .ok_or_else(|| CallFault::Broken("the unit has no key of its own to call under".to_owned()))?;
    let slots = match self.slots.get() {
      Some(slots) => slots,
      None => {
        let web = accounts(settings)?;
        self.slots.get_or_init(|| Slots::new(Account::new(&web.address, &web.token, &key)))
      }
    };
    let filler = slots
      .first(slot)
      .await
      .map_err(|why| CallFault::Broken(format!("who fills {slot} could not be read: {why}")))?;
    Ok(filler.map(|filler| Reach {
      name: slot,
      address: address(&filler.address),
      token: key,
      key: None,
    }))
  }
}

/// One `POST` to the service filling `slot`, none where nothing fills it. A refused connection is asked again while
/// the slot stays filled, who fills it read again each time.
pub async fn call_filler(
  http: &Http,
  settings: &Settings,
  filled: &Filled,
  slot: &'static str,
  path: &str,
  body: &Value,
) -> Result<Option<Value>, CallFault> {
  loop {
    let Some(reach) = filled.reach(settings, slot).await? else {
      return Ok(None);
    };
    let url = format!("{}{path}", reach.address);
    match http.client(&reach.address)?.post(url).bearer_auth(&reach.token).json(body).send().await {
      Ok(response) => return answered(response, reach.name).await.map(Some),
      Err(why) if why.is_connect() => tokio::time::sleep(AGAIN).await,
      Err(why) => return Err(CallFault::Broken(format!("the {slot} could not be reached: {why}"))),
    }
  }
}
