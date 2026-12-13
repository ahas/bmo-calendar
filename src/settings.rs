//! The settings (`docs/api.md`, 「Settings」): the defaults built in from `settings.toml`, then the settings
//! folder's `settings.toml` and `settings.local.toml` where they stand, then the environment.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use config::{Config, Environment, File, FileFormat};
use serde::Deserialize;

/// The defaults, as the repository's own settings file states them.
const DEFAULTS: &str = include_str!("../settings.toml");
/// The settings file a deployment may give.
pub const SETTINGS_FILE: &str = "settings.toml";
/// The file a deployment overrides it with.
pub const LOCAL_SETTINGS_FILE: &str = "settings.local.toml";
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
  /// The node service, reached with the calendar's own caller token.
  pub node: Peer,
  /// The optional page-token service, reached with the calendar's own caller token; none where no address is named.
  pub page_tokens: Peer,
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
    let environment = Environment::with_prefix(ENVIRONMENT_PREFIX)
      .prefix_separator("_")
      .separator("__")
      .try_parsing(true)
      .source(environment);

    let mut settings: Self = Config::builder()
      .add_source(File::from_str(DEFAULTS, FileFormat::Toml))
      .add_source(File::from(dir.join(SETTINGS_FILE)).format(FileFormat::Toml).required(false))
      .add_source(File::from(dir.join(LOCAL_SETTINGS_FILE)).format(FileFormat::Toml).required(false))
      .add_source(environment)
      .build()
      .and_then(Config::try_deserialize)
      .map_err(|why| format!("the settings could not be read: {why}"))?;
    if settings.server.data_root.as_os_str().is_empty() {
      let home = std::env::var_os("HOME").filter(|home| !home.is_empty()).ok_or_else(|| {
        format!(
          "no data root: `server.data_root` ({ENVIRONMENT_PREFIX}_SERVER__DATA_ROOT) is empty and HOME is not set"
        )
      })?;
      settings.server.data_root = PathBuf::from(home).join(".local/share/bmo/data");
    }
    Ok(settings)
  }

  /// The data root, the settings' or the deployment's conventional one under the home, settled as they are read.
  pub fn data_root(&self) -> PathBuf {
    self.server.data_root.clone()
  }

  /// The service's own base address, as a caller on this machine reaches it.
  pub fn base_address(&self) -> String {
    let listen = self.server.listen;
    let host = if listen.ip().is_unspecified() {
      "127.0.0.1".to_owned()
    } else {
      listen.ip().to_string()
    };
    format!("http://{host}:{}", listen.port())
  }
}

/// The settings folder: the one the environment names, else the folder above the one holding the binary, a
/// deployment's root.
fn folder() -> Result<PathBuf, String> {
  if let Some(named) = std::env::var_os(SETTINGS_FOLDER).filter(|named| !named.is_empty()) {
    return Ok(PathBuf::from(named));
  }
  let binary = std::env::current_exe().map_err(|why| {
    format!("no settings folder: {SETTINGS_FOLDER} is not set and the binary's own place is unknown: {why}")
  })?;
  binary.parent().and_then(Path::parent).map(Path::to_path_buf).ok_or_else(|| {
    format!(
      "no settings folder: {SETTINGS_FOLDER} is not set and {} has no folder above its own",
      binary.display()
    )
  })
}
