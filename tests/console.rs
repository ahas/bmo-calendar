//! The console's reach: the guard of every route (401, 403), the console face's manifest read through bmo-ui's
//! own reading of the contract on the release the client vendors, the face wired to the calendar's declaration
//! and credential, a 404 where no bundle is built, and the events a reader is given. The face's own rules are
//! bmo-console-face's tests'.

use std::path::{Path, PathBuf};
use std::process::Command;

use bmo_calendar::console::DECLARATION;
use bmo_calendar::events::KINDS;
use bmo_calendar::settings::{ENVIRONMENT_PREFIX, LOCAL_SETTINGS_FILE, SETTINGS_FOLDER};
use bmo_console_face::read_manifest;
use reqwest::Method;
use serde_json::{Value, json};

use crate::support::{CONSOLE, Service, TOKEN, scratch, stand};

#[tokio::test]
async fn every_route_is_guarded() {
  let service = Service::fresh().await;
  let get = async |bearer: Option<&str>, headers: &[(&str, &str)]| {
    let (status, answer) = service.ask(Method::GET, "/mine/calendars", bearer, headers, None).await;
    (status, answer["code"].as_str().unwrap_or("").to_owned())
  };

  assert_eq!(get(None, &[]).await, (401, "unauthorized".to_owned()));
  // A bearer that is neither token is a key, which the account service holds for no unit: refused, not unknown.
  assert_eq!(get(Some("wrong"), &[]).await, (403, "forbidden".to_owned()));
  // A console call is taken for the account its key names; one naming none is nobody's and is refused, and
  // no role it carries is read.
  assert_eq!(get(Some(CONSOLE), &[("Owner-Role", "member")]).await, (403, "forbidden".to_owned()));
  assert_eq!(get(Some(CONSOLE), &[("Owner-Key", "2")]).await.0, 200);
  assert_eq!(get(Some(CONSOLE), &[("Owner-Key", "2"), ("Owner-Role", "guest")]).await.0, 200);
  let long = "k".repeat(201);
  assert_eq!(get(Some(CONSOLE), &[("Owner-Key", &long)]).await, (403, "forbidden".to_owned()));

  let (status, refusal) =
    service.ask(Method::POST, "/beats", Some(CONSOLE), &[("Owner-Key", "1")], None).await;
  assert_eq!((status, refusal["code"].as_str()), (403, Some("forbidden")));
  let (status, refusal) = service.get("/nowhere/at/all").await;
  assert_eq!((status, refusal["code"].as_str()), (404, Some("no-route")));
  let (status, health) = service.ask(Method::GET, "/health", None, &[], None).await;
  assert_eq!(status, 401, "{health}");
}

#[tokio::test]
async fn no_face_is_answered_where_no_bundle_is_built() {
  let service = Service::fresh().await;
  assert_eq!(service.ask(Method::GET, "/console-manifest", Some(CONSOLE), &[], None).await.0, 404);
}

#[tokio::test]
async fn a_bundle_built_without_its_layer_is_not_served() {
  let folder = scratch();
  build(&folder, None);
  let service = Service::start(&stand().await, folder).await;
  assert_eq!(service.ask(Method::GET, "/console-manifest", Some(CONSOLE), &[], None).await.0, 404);
}

#[test]
fn the_declaration_names_a_notice_the_service_publishes() {
  let declared: Value = serde_json::from_str(DECLARATION).unwrap();
  for kind in declared["pushKinds"].as_array().unwrap() {
    assert!(KINDS.contains(&kind.as_str().unwrap()), "{kind}");
  }
}

#[tokio::test]
async fn the_served_manifest_is_read_by_the_contract_on_the_vendored_release() {
  let layer = installed_layer();
  let folder = scratch();
  build(&folder, Some(&layer));
  let service = Service::start(&stand().await, folder).await;

  let (status, served) = service.ask(Method::GET, "/console-manifest", Some(CONSOLE), &[], None).await;
  assert_eq!(status, 200, "{served}");
  let read = read_manifest(&served, &vendored_release()).unwrap_or_else(|why| panic!("{why}"));
  assert_eq!(read["layer"], layer.as_str());
  assert_eq!(read["name"], "calendar");

  // The face is guarded by the console's credential: the service's own token is refused as no credential at all,
  // which is what a deployment's probe of the face holds it to.
  assert_eq!(fetch(&service, "/console-manifest", TOKEN, &[]).await.0, 401);
  assert_eq!(service.ask(Method::GET, "/console-manifest", None, &[], None).await.0, 401);

  // The words are read for no reader, and name the screen in every locale they hold.
  let (status, _, words) = fetch(&service, read["words"].as_str().unwrap(), CONSOLE, &[]).await;
  assert_eq!(status, 200);
  let words: Value = serde_json::from_str(&words).unwrap();
  for locale in ["en", "ko", "ja", "zh-CN"] {
    assert!(words[locale]["calendar"]["title"].is_string(), "{locale}: {words}");
  }

  // The module and the stylesheet are a reader's, the owner key among what the declaration asks.
  let module = read["bundle"].as_str().unwrap();
  let stylesheet = read["stylesheet"].as_str().unwrap();
  assert_eq!(fetch(&service, module, CONSOLE, &[("Owner-Role", "member")]).await.0, 403);
  let reader = [("Owner-Key", "2"), ("Owner-Role", "member")];
  assert_eq!(fetch(&service, module, CONSOLE, &reader).await.2, MODULE);
  assert_eq!(fetch(&service, stylesheet, CONSOLE, &reader).await.2, STYLESHEET);
}

#[test]
fn console_reach_answers_the_address_and_both_credentials() {
  let folder = scratch();
  let settings = "[server]\nlisten = \"0.0.0.0:4321\"\ntoken = \"the-token\"\ndata_root = \"unused\"\n\n\
                  [console]\ntoken = \"the-console-token\"\n";
  std::fs::write(folder.join(LOCAL_SETTINGS_FILE), settings).unwrap();

  let mut reach = Command::new(env!("CARGO_BIN_EXE_bmo-calendar"));
  for (name, _) in std::env::vars_os() {
    if name.to_string_lossy().starts_with(ENVIRONMENT_PREFIX) {
      reach.env_remove(name);
    }
  }
  let answered = reach.env(SETTINGS_FOLDER, &folder).arg("console-reach").output().unwrap();

  assert!(answered.status.success(), "{}", String::from_utf8_lossy(&answered.stderr));
  assert_eq!(
    serde_json::from_slice::<Value>(&answered.stdout).unwrap(),
    json!({
      "address": "http://127.0.0.1:4321",
      "consoleToken": "the-console-token",
      "token": "the-token",
    })
  );
}

const MODULE: &str = "export default {};\n";
const STYLESHEET: &str = ".calendar {}\n";

/// A built bundle in the folder the service reads, its layer file written where one is given.
fn build(folder: &Path, layer: Option<&str>) {
  let bundle = folder.join("bundle");
  std::fs::create_dir_all(&bundle).unwrap();
  std::fs::write(bundle.join("bundle.js"), MODULE).unwrap();
  std::fs::write(bundle.join("bundle.css"), STYLESHEET).unwrap();
  let title = json!({ "calendar": { "title": "Calendar" } });
  let words = json!({ "en": title, "ko": title, "ja": title, "zh-CN": title });
  std::fs::write(bundle.join("words.json"), words.to_string()).unwrap();
  if let Some(layer) = layer {
    std::fs::write(bundle.join("layer.json"), json!({ "layer": layer }).to_string()).unwrap();
  }
}

/// The client's folder.
const CLIENT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/client");

/// The layer the bundle is built on: the release of bmo-ui the client vendors, as its file is named
/// (`bmo-ui-<version>.tgz`), which is what the bundle build writes into its layer file. It is read from the
/// file's name, since the suite runs where the client's packages are not installed.
fn installed_layer() -> String {
  let release = vendored_release();
  let name = release.file_name().and_then(|name| name.to_str()).unwrap_or_default();
  name
    .strip_prefix("bmo-ui-")
    .and_then(|rest| rest.strip_suffix(".tgz"))
    .expect("the vendored release is named bmo-ui-<version>.tgz")
    .to_owned()
}

/// The bmo-ui release file the client vendors, as its package manifest names it.
fn vendored_release() -> PathBuf {
  let manifest: Value =
    serde_json::from_slice(&std::fs::read(Path::new(CLIENT).join("package.json")).unwrap()).unwrap();
  let taken = manifest["devDependencies"]["bmo-ui"].as_str().unwrap();
  Path::new(CLIENT).join(taken.strip_prefix("file:").expect("bmo-ui is taken as a file"))
}

/// One GET under `bearer` with `headers`: its status, its cache line and its body.
async fn fetch(
  service: &Service,
  path: &str,
  bearer: &str,
  headers: &[(&str, &str)],
) -> (u16, String, String) {
  let mut request = reqwest::Client::new().get(format!("{}{path}", service.address)).bearer_auth(bearer);
  for (name, value) in headers {
    request = request.header(*name, *value);
  }
  let response = request.send().await.unwrap();
  let status = response.status().as_u16();
  let kept = response
    .headers()
    .get("cache-control")
    .and_then(|value| value.to_str().ok())
    .unwrap_or("")
    .to_owned();
  (status, kept, response.text().await.unwrap())
}

#[tokio::test]
async fn a_reader_is_given_the_organizations_events_and_its_own() {
  let service = Service::fresh().await;
  for account in ["2", "3"] {
    service.console(Method::GET, "/mine/calendars", account, None).await;
  }
  service.get("/organization/calendars?account=1").await;
  let read = async |key: &str| {
    let headers = [("Owner-Key", key), ("accept", "application/json")];
    let (status, page) = service
      .ask(Method::GET, "/events?kinds=calendar.changed", Some(CONSOLE), &headers, None)
      .await;
    assert_eq!(status, 200, "{page}");
    page["items"]
      .as_array()
      .unwrap()
      .iter()
      .map(|one| one["data"]["calendarId"].as_str().unwrap().to_owned())
      .collect::<Vec<_>>()
  };

  assert_eq!(read("2").await, ["mine", "organization"]);
  assert_eq!(read("3").await, ["mine", "organization"]);
  let (_, all) = service
    .ask(Method::GET, "/events", Some(TOKEN), &[("accept", "application/json")], None)
    .await;
  assert!(
    all["items"].as_array().unwrap().is_empty(),
    "the service token naming no account is given no account's or company's events: {all}"
  );

  let (status, refusal) = service
    .ask(Method::GET, "/events?after=1", Some(TOKEN), &[("accept", "application/json")], None)
    .await;
  assert_eq!((status, refusal["code"].as_str()), (410, Some("gone")));
}

#[tokio::test]
async fn the_platforms_own_read_is_given_every_event_where_the_relation_stands() {
  let service = Service::fresh().await;
  for account in ["2", "3"] {
    service.console(Method::GET, "/mine/calendars", account, None).await;
  }
  assert!(service.stand.related("system:root", "owner", "calendar/stream:events"));
  let read = async |headers: &[(&str, &str)]| {
    let mut headers = headers.to_vec();
    headers.push(("accept", "application/json"));
    service
      .ask(Method::GET, "/events?kinds=calendar.changed", Some(CONSOLE), &headers, None)
      .await
  };

  // No key and no role: every account's events, and a role it carries is read for nothing.
  let (status, all) = read(&[]).await;
  assert_eq!(status, 200, "{all}");
  let accounts = all["items"].as_array().unwrap().len();
  assert!(accounts >= 2, "{all}");
  assert_eq!(read(&[("Owner-Role", "administrator")]).await.1["items"], all["items"]);

  // A named key is still the person's own reading, never everything.
  let (_, own) = read(&[("Owner-Key", "2")]).await;
  assert!(own["items"].as_array().unwrap().len() < accounts, "{own}");
  assert_eq!(read(&[("Owner-Key", "")]).await.0, 403);

  // Without the relation, or without an answer to the check, the read is refused, a role or no.
  service.stand.peers.lock().unwrap().relations.remove(&(
    "system:root".to_owned(),
    "owner".to_owned(),
    "calendar/stream:events".to_owned(),
  ));
  for headers in [&[][..], &[("Owner-Role", "administrator")][..]] {
    let (status, refusal) = read(headers).await;
    assert_eq!((status, refusal["code"].as_str()), (403, Some("forbidden")), "{refusal}");
  }
  assert_eq!(read(&[("Owner-Key", "2")]).await.0, 200);
  service.stand.peers.lock().unwrap().relations_down = true;
  for headers in [&[][..], &[("Owner-Role", "administrator")][..]] {
    let (status, refusal) = read(headers).await;
    assert_eq!((status, refusal["code"].as_str()), (403, Some("forbidden")), "silent: {refusal}");
  }
  let (status, _) = service.ask(Method::GET, "/events", None, &[], None).await;
  assert_eq!(status, 401);
  service.stop().await;

  // No account service named: nothing to ask, so the read is refused the same.
  let unnamed = Service::spawn(&stand().await, scratch(), |settings| {
    settings.accounts.address.clear();
  })
  .await;
  let (status, refusal) = unnamed
    .ask(Method::GET, "/events", Some(CONSOLE), &[("accept", "application/json")], None)
    .await;
  assert_eq!((status, refusal["code"].as_str()), (403, Some("forbidden")), "unnamed: {refusal}");
  unnamed.stop().await;
}

#[tokio::test]
async fn a_keyed_read_is_the_persons_own_relation_and_no_role() {
  let service = Service::fresh().await;
  service.console(Method::GET, "/mine/calendars", "2", None).await;
  let read = async |headers: &[(&str, &str)]| {
    let mut headers = headers.to_vec();
    headers.push(("accept", "application/json"));
    service
      .ask(Method::GET, "/events?kinds=calendar.changed", Some(CONSOLE), &headers, None)
      .await
  };

  // A person the account service names owns their own realm, written before it is asked, and reads their own
  // events whatever role the call claims.
  let (status, own) = read(&[("Owner-Key", "2")]).await;
  assert_eq!(status, 200, "{own}");
  assert!(!own["items"].as_array().unwrap().is_empty(), "{own}");
  assert_eq!(read(&[("Owner-Key", "2"), ("Owner-Role", "guest")]).await.1["items"], own["items"]);

  // A key the account service holds no subject for holds no relation: refused, a role claimed or not.
  for headers in [&[("Owner-Key", "99")][..], &[("Owner-Key", "99"), ("Owner-Role", "administrator")][..]] {
    let (status, refusal) = read(headers).await;
    assert_eq!((status, refusal["code"].as_str()), (403, Some("forbidden")), "{refusal}");
  }
  assert!(!service.stand.related("user:99", "owner", "calendar/account:99"));

  // An account service that does not answer leaves the person no relation: refused, never an error of its own.
  service.stand.peers.lock().unwrap().relations_down = true;
  for headers in [&[("Owner-Key", "2")][..], &[("Owner-Key", "2"), ("Owner-Role", "administrator")][..]] {
    let (status, refusal) = read(headers).await;
    assert_eq!((status, refusal["code"].as_str()), (403, Some("forbidden")), "silent: {refusal}");
  }
}
