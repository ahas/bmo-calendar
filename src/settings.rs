//! The settings (`docs/api.md`, 「Settings」): the defaults built in from `settings.toml`, then the settings
//! folder's `settings.toml` and `settings.local.toml` where they stand, then the environment.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use bmo_app_settings as shared;
pub use bmo_app_settings::LOCAL_SETTINGS_FILE;
use serde::Deserialize;

/// The defaults, as the repository's own settings file states them.
const DEFAULTS: &str = include_str!("../settings.toml");
/// The environment variable naming the settings folder.
pub const SETTINGS_FOLDER: &str = "BMO_CALENDAR_SETTINGS";
/// What every environment variable that sets a key begins with.
pub const ENVIRONMENT_PREFIX: &str = "BMO_CALENDAR";

/// Everything the service and its command are started with.
#[derive(Clone, Debug, Deserialize)]
pub struct Settings {
  pub server: Server,
  pub console: Console,
  pub store: Store,
  pub calendars: Calendars,
  pub brain: Peer,
  pub receiver: Peer,
  pub accounts: Peer,
  pub agency: Peer,
  pub outlook: Outlook,
}

/// Where a person's Outlook day is read (`docs/design.md`, 「A person's Outlook day」).
#[derive(Clone, Debug, Deserialize)]
pub struct Outlook {
  /// Microsoft Graph's base address.
  pub graph_address: String,
}

/// The HTTP server.
#[derive(Clone, Debug, Deserialize)]
pub struct Server {
  /// Where the service answers.
  pub listen: SocketAddr,
  /// The service token; an empty one lets no caller in on it, and units call under their own keys.
  pub token: String,
  /// The data root; the deployment's conventional one under the home where empty.
  pub data_root: PathBuf,
}

/// The console bundle and the console's credential.
#[derive(Clone, Debug, Deserialize)]
pub struct Console {
  /// The console's credential; with an empty one no console face is served.
  pub token: String,
  /// The bundle's built folder; a relative one is read from where the process starts.
  pub folder: PathBuf,
}

/// The store of the told marks.
#[derive(Clone, Debug, Deserialize)]
pub struct Store {
  /// The SQLite file; a relative one is read from where the process starts.
  pub path: PathBuf,
}

/// The names of the calendar a realm is given when it holds none.
#[derive(Clone, Debug, Deserialize)]
pub struct Calendars {
  pub mine_name: String,
  pub organization_name: String,
  /// The name the platform's own organization realm is listed by among the companies.
  pub platform_name: String,
}

/// A peer named outright: its base address and token, or nothing where the data root's files are read.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Peer {
  pub address: String,
  pub token: String,
}

impl Settings {
  /// The settings of this process: its settings folder, then its environment.
  pub fn load() -> Result<Self, String> {
    Self::read(&folder()?, None)
  }

  /// The settings read from `dir`, then from `environment` where it is given and from the process's own
  /// environment where it is not.
  pub fn read(dir: &Path, environment: Option<HashMap<String, String>>) -> Result<Self, String> {
    let mut settings: Self = shared::read(DEFAULTS, ENVIRONMENT_PREFIX, dir, environment)?;
    settings.server.data_root = shared::data_root_of(&settings.server.data_root, std::env::var_os("HOME"))
      .map_err(|_| {
        format!(
          "no data root: `server.data_root` ({ENVIRONMENT_PREFIX}_SERVER__DATA_ROOT) is empty and HOME is not set"
        )
      })?;
    Ok(settings)
  }

  /// The data root, the settings' or the deployment's conventional one under the home, settled as they are read.
  pub fn data_root(&self) -> PathBuf {
    self.server.data_root.clone()
  }

  /// The service's own base address, as a caller on this machine reaches it.
  pub fn base_address(&self) -> String {
    shared::base_address(self.server.listen)
  }
}

/// The deployed settings file of this process.
pub fn local_file() -> Result<PathBuf, String> {
  Ok(folder()?.join(LOCAL_SETTINGS_FILE))
}

/// The settings folder: the one the environment names, else the folder above the one holding the binary, a
/// deployment's root.
fn folder() -> Result<PathBuf, String> {
  shared::folder(SETTINGS_FOLDER)
}
