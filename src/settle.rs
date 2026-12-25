//! The deployed settings an earlier release wrote, brought to what this one reads: the tables of peers now found by
//! their slots removed.

use std::path::{Path, PathBuf};

use toml_edit::DocumentMut;

/// The tables no release reads any more.
const GONE: [&str; 2] = ["node", "page_tokens"];

/// Settles the settings file `file`; true where it was written, false where it stands settled or does not stand.
pub fn settle(file: &Path) -> Result<bool, String> {
  let text = match std::fs::read_to_string(file) {
    Ok(text) => text,
    Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(false),
    Err(why) => return Err(format!("{} cannot be read: {why}", file.display())),
  };
  let mut document: DocumentMut =
    text.parse().map_err(|why| format!("{} does not parse: {why}", file.display()))?;
  if GONE.iter().filter_map(|table| document.remove(table)).count() == 0 {
    return Ok(false);
  }
  std::fs::write(file, document.to_string())
    .map_err(|why| format!("{} cannot be written: {why}", file.display()))?;
  Ok(true)
}

/// Takes out of the web console's environment the lines an earlier install wrote for this service, which the
/// console finds by its attachment; true where the file was written.
pub fn retire_console_lines() -> Result<bool, String> {
  let named = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
  let Some(data_root) =
    named("BMO_DATA_DIR").or_else(|| named("HOME").map(|home| home.join(".local/share/bmo/data")))
  else {
    return Err("neither BMO_DATA_DIR nor HOME is set".to_owned());
  };
  let link = data_root.join("env/web-console.env");
  let file = match std::fs::canonicalize(&link) {
    Ok(file) => file,
    Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(false),
    Err(why) => return Err(format!("{} cannot be found: {why}", link.display())),
  };
  let text =
    std::fs::read_to_string(&file).map_err(|why| format!("{} cannot be read: {why}", file.display()))?;
  let kept: String = text
    .split_inclusive('\n')
    .filter(|line| !line.starts_with("CALENDAR_ADDRESS=") && !line.starts_with("CALENDAR_TOKEN="))
    .collect();
  if kept == text {
    return Ok(false);
  }
  // Written beside it with its mode and put in its place, so the file is never read half written.
  let writing = file.with_extension("env.calendar-writing");
  std::fs::copy(&file, &writing)
    .and_then(|_| std::fs::write(&writing, kept))
    .and_then(|()| std::fs::rename(&writing, &file))
    .map_err(|why| format!("{} cannot be written: {why}", file.display()))?;
  Ok(true)
}
