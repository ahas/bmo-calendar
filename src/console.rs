//! The console face the service serves (`docs/api.md`, 「Console」), through bmo-chat's `bmo-console-face`: the
//! calendar's declaration of the manifest fields it decides, over the bundle build's folder, guarded by the
//! console's credential or the console's key.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use bmo_console_face::{BundleFolder, Call, Console, ConsoleCredential, ConsoleFace, ConsoleFaceError};

use crate::api::key_holds;
use crate::app::App;
use crate::relations;
use crate::settings::Settings;

/// The manifest fields the calendar decides, as bmo-ui's console plugin contract names them.
pub const DECLARATION: &str = include_str!("console.json");

// What the bundle's build writes into its folder.
const MODULE_FILE: &str = "bundle.js";
const STYLESHEET_FILE: &str = "bundle.css";
const WORDS_FILE: &str = "words.json";

/// The console as a unit calling under a key of its own: the unit whose key holds `editor` on the console's own
/// standing, which no other unit's does.
struct KeyedConsole {
  app: Arc<App>,
}

#[async_trait]
impl Console for KeyedConsole {
  async fn admits(&self, key: &str, _call: &Call<'_>) -> bool {
    key_holds(&self.app, key, relations::EDITOR, relations::CONSOLE, None)
      .await
      .unwrap_or_else(|why| {
        eprintln!(
          "bmo-calendar: a key on the console face was not judged, so it is refused: {}",
          why.error
        );
        false
      })
  }
}

/// The face over the bundle built into `folder`, guarded by the console's credential or the key of the console the
/// account service answers for, or why it cannot be served.
pub fn face(folder: &Path, app: &Arc<App>) -> Result<ConsoleFace, ConsoleFaceError> {
  let bundle = BundleFolder::new(folder, MODULE_FILE, WORDS_FILE).with_stylesheet(STYLESHEET_FILE);
  let credential =
    ConsoleCredential::new(&app.settings.console.token).with_console(Arc::new(KeyedConsole {
      app: Arc::clone(app),
    }));
  ConsoleFace::new(DECLARATION, &bundle, credential)
}

/// How a console reaches the service, as the testbed's console probe asks it: the base address, the console's
/// credential and the service's own token (`docs/api.md`, 「Console」).
pub fn reach(settings: &Settings) -> serde_json::Value {
  serde_json::json!({
    "address": settings.base_address(),
    "consoleToken": settings.console.token,
    "token": settings.server.token,
  })
}
