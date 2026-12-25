//! Where the calendar's tool finds the service (`docs/api.md`, 「The tool」): the data root's env file, the
//! service's base address and token written into it from the settings, readable by the user alone and
//! rewritten only where it would change.

use std::path::Path;

pub use bmo_app_settings::Written;

use crate::settings::Settings;

/// The env file under the data root the tool reads the service's address and token from.
pub const ENV_FILE: &str = "env/calendar.env";
/// The variable naming the service's base address.
pub const ADDRESS_VARIABLE: &str = "CALENDAR_ADDRESS";
/// The variable naming the service token.
pub const TOKEN_VARIABLE: &str = "CALENDAR_TOKEN";

/// The env file written under the data root, where it would change.
pub fn write_env(settings: &Settings, data_root: &Path) -> Result<Written, String> {
  bmo_app_settings::write_env(
    data_root,
    ENV_FILE,
    (ADDRESS_VARIABLE, &settings.base_address()),
    (TOKEN_VARIABLE, &settings.server.token),
  )
}
