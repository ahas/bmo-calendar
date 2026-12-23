//! What the unit declares to the account service: its own `relations.toml` read, the lines held to the unit's own
//! namespace and to the subjects a declaration may name, the declaration made under the unit's key at start, asked
//! again while the account service does not answer and given up where it refuses, and the key carried on the calls
//! the unit makes in turn.

use std::time::Duration;

use bmo_calendar::declared::{declare, lines};
use bmo_calendar::peers;
use bmo_calendar::settings::Settings;

use crate::support::{Service, scratch, settings, stand};

/// A key the unit calls under, kept in the data root as the testbed's identity step leaves it.
const OWN_KEY: &str = "key-calendar";

fn keep_key(folder: &std::path::Path, key: &str) {
  let identity = folder.join("data/env/identity");
  std::fs::create_dir_all(&identity).unwrap();
  std::fs::write(identity.join("calendar.token"), format!("{key}\n")).unwrap();
}

#[test]
fn every_line_stands_in_the_units_own_namespace_with_a_subject_a_declaration_may_name() {
  let lines = lines().expect("relations.toml reads");
  assert!(!lines.is_empty());
  let name = |text: &str| {
    !text.is_empty()
      && text
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
  };
  for line in &lines {
    // What it asks on another's object the account service judges (bmo-app-sdk's docs/attach.md).
    if !line.object.starts_with("calendar/") {
      assert_eq!(line.subject, "service:calendar", "{}", line.object);
      continue;
    }
    // A line opened to a slot names the slot's facet as its subject.
    if ["common/", "agency/", "receiver/", "approved:"]
      .iter()
      .any(|slot| line.subject.starts_with(slot))
    {
      continue;
    }
    let (namespace, rest) = line.object.split_once('/').expect("an object is <namespace>/<kind>:<id>");
    assert_eq!(namespace, "calendar", "{}", line.object);
    let (kind, id) = rest.split_once(':').expect("an object is <namespace>/<kind>:<id>");
    assert!(name(kind) && !id.is_empty(), "{}", line.object);
    assert!(!line.why.trim().is_empty(), "{} has no why", line.object);
    assert!(
      ["owner", "editor", "viewer", "member", "admin", "act_for"].contains(&line.relation.as_str()),
      "{}",
      line.relation
    );
    let subject = line.subject.as_str();
    let service = subject.strip_prefix("service:").is_some_and(name);
    // Every registered service is given viewer or editor, never act_for.
    let every = subject == "service:*" && ["viewer", "editor"].contains(&line.relation.as_str());
    assert!(
      service || every || ["public:anyone", "user:*", "system:root"].contains(&subject),
      "{subject} is no subject a declaration may name"
    );
    // A whole kind takes viewer, editor, member and act_for alone.
    if id == "*" {
      assert!(
        ["viewer", "editor", "member", "act_for"].contains(&line.relation.as_str()),
        "{}",
        line.object
      );
    }
    // `act_for` is held on the people of a kind, by a service.
    if line.relation == "act_for" {
      assert!(service && line.object == "calendar/user:*", "{} {}", subject, line.object);
    }
  }
}

#[tokio::test]
async fn the_unit_declares_its_lines_under_its_key() {
  let stand = stand().await;
  let folder = scratch();
  keep_key(&folder, OWN_KEY);
  stand.peers.lock().unwrap().keys.insert(OWN_KEY.to_owned(), "calendar".to_owned());

  declare(&settings(&stand, &folder), Duration::ZERO)
    .await
    .expect("the declaration is taken");

  let peers = stand.peers.lock().unwrap();
  assert_eq!(peers.declared.len(), 1);
  assert_eq!(peers.declared[0].0, "calendar");
  assert_eq!(peers.declared[0].1.len(), lines().unwrap().len());
  assert!(
    peers.declared[0]
      .1
      .iter()
      .all(|line| line["why"].as_str().is_some_and(|why| !why.is_empty()))
  );
}

#[tokio::test]
async fn a_declaration_is_asked_again_while_the_account_service_fails() {
  let stand = stand().await;
  let folder = scratch();
  keep_key(&folder, OWN_KEY);
  {
    let mut peers = stand.peers.lock().unwrap();
    peers.keys.insert(OWN_KEY.to_owned(), "calendar".to_owned());
    peers.declare_answers.extend([503, 500]);
  }

  declare(&settings(&stand, &folder), Duration::ZERO)
    .await
    .expect("the third ask is taken");

  let peers = stand.peers.lock().unwrap();
  assert_eq!((peers.declare_calls, peers.declared.len()), (3, 1));
}

#[tokio::test]
async fn a_refused_declaration_is_given_up_after_one_ask() {
  let stand = stand().await;
  let folder = scratch();
  keep_key(&folder, OWN_KEY);
  stand.peers.lock().unwrap().declare_answers.push_back(400);

  let refused = declare(&settings(&stand, &folder), Duration::ZERO).await;

  assert!(refused.is_err_and(|why| why.contains("400")));
  let peers = stand.peers.lock().unwrap();
  assert_eq!(peers.declare_calls, 1);
  assert!(peers.declared.is_empty());
}

#[tokio::test]
async fn a_unit_with_no_key_declares_nothing() {
  let stand = stand().await;
  let folder = scratch();

  let declared = declare(&settings(&stand, &folder), Duration::ZERO).await;

  assert!(declared.is_err_and(|why| why.contains("key")));
  assert_eq!(stand.peers.lock().unwrap().declare_calls, 0);
}

#[tokio::test]
async fn a_unit_with_no_account_service_named_declares_nothing() {
  let stand = stand().await;
  let folder = scratch();
  keep_key(&folder, OWN_KEY);
  let mut alone: Settings = settings(&stand, &folder);
  alone.accounts.address = String::new();
  alone.server.data_root = folder.join("empty");

  declare(&alone, Duration::ZERO).await.expect("nothing is asked, so nothing fails");

  assert_eq!(stand.peers.lock().unwrap().declare_calls, 0);
}

#[tokio::test]
async fn the_key_goes_with_the_calls_to_the_account_service() {
  let stand = stand().await;
  let folder = scratch();
  keep_key(&folder, OWN_KEY);
  let service = Service::start(&stand, folder).await;

  let (status, _) = service.console(reqwest::Method::GET, "/mine/calendars", "2", None).await;

  assert_eq!(status, 200);
  assert!(stand.peers.lock().unwrap().caller_keys_seen.iter().any(|key| key == OWN_KEY));
  service.stop().await;
}

#[tokio::test]
async fn the_units_it_calls_are_called_under_the_units_key() {
  let stand = stand().await;
  let folder = scratch();
  let files = settings(&stand, &folder);

  assert_eq!(peers::brain(&files).unwrap().token, "peer-token");
  assert_eq!(peers::receiver(&files).unwrap().token, "peer-token");
  keep_key(&folder, OWN_KEY);
  for reach in [
    peers::brain(&files),
    peers::receiver(&files),
    peers::agency(&files),
    peers::node(&files),
    peers::page_tokens(&files),
  ] {
    assert_eq!(reach.unwrap().token, OWN_KEY);
  }
  // The account service keeps the token it has and learns the key as a header beside it.
  let accounts = peers::accounts(&files).unwrap();
  assert_eq!((accounts.token.as_str(), accounts.key.as_deref()), ("peer-token", Some(OWN_KEY)));
}
