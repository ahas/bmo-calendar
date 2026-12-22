//! Stored rows and peers' answers read as they stand: what does not read fails the call naming it, and no
//! label, field or file is read as an empty or made-up value.

use bmo_calendar::peers::{self, CallFault};
use bmo_calendar::settings::Peer;
use reqwest::Method;
use serde_json::{Value, json};

use crate::support::{Service, scratch, settings, stand};

fn row(key: &str, kind: &str, text: &str, labels: Value) -> Value {
  json!({ "key": key, "type": kind, "text": text, "labels": labels })
}

fn calendar_row(color: &str) -> Value {
  row(
    "calendar:mine",
    "calendar",
    "Mine",
    json!({ "color": color, "realm": "mine", "hidden": "", "creator": "2", "createdAt": "1" }),
  )
}

/// Stored rows of one realm, the read that meets them, and what the failure names.
struct Unread {
  brain: &'static str,
  rows: Vec<Value>,
  path: &'static str,
  names: &'static [&'static str],
}

#[tokio::test]
async fn a_stored_row_that_does_not_read_fails_the_read_naming_the_row_and_the_label() {
  let cases = [
    Unread {
      brain: "account:2",
      rows: vec![calendar_row("chartreuse")],
      path: "/mine/calendars?account=2",
      names: &["calendar:mine", "color", "chartreuse"],
    },
    Unread {
      brain: "account:2",
      rows: vec![
        calendar_row("primary"),
        row(
          "event:lunch",
          "event",
          "Lunch",
          json!({ "calendar": "mine", "start": "2026-03-02T12:00:00", "end": "2026-03-02T13:00:00",
            "allDay": "false", "repeat": "none", "creator": "2", "realm": "mine", "createdAt": "1", "skip": "" }),
        ),
      ],
      path: "/mine/events/lunch?account=2",
      names: &["event:lunch", "alarm"],
    },
    Unread {
      brain: "account:2",
      rows: vec![
        calendar_row("primary"),
        row(
          "event:lunch",
          "event",
          "Lunch",
          json!({ "calendar": "mine", "end": "2026-03-02T13:00:00", "allDay": "false", "alarm": "none",
            "repeat": "none", "creator": "2", "realm": "mine", "createdAt": "1", "skip": "" }),
        ),
      ],
      path: "/mine/events/lunch?account=2",
      names: &["event:lunch", "start"],
    },
    Unread {
      brain: "company:10",
      rows: vec![row(
        "booking:b1",
        "booking",
        "Planning",
        json!({ "resource": "r1", "start": "2026-03-02T12:00:00", "end": "2026-03-02T13:00:00", "allDay": "false",
          "repeat": "none", "skip": "", "booker": "2", "state": "booked", "decidedBy": "2", "decidedAt": "soon",
          "reason": "", "requestedAt": "", "realm": "organization", "createdAt": "1" }),
      )],
      path: "/organization/bookings/b1?company=10&account=2",
      names: &["booking:b1", "decidedAt"],
    },
    Unread {
      brain: "company:10",
      rows: vec![row(
        "booking:b1",
        "booking",
        "Planning",
        json!({ "resource": "r1", "start": "2026-03-02T12:00:00", "end": "2026-03-02T13:00:00", "allDay": "false",
          "repeat": "none", "skip": "", "state": "booked", "decidedBy": "", "decidedAt": "", "reason": "",
          "requestedAt": "", "realm": "organization", "createdAt": "1" }),
      )],
      path: "/organization/bookings/b1?company=10&account=2",
      names: &["booking:b1", "booker"],
    },
    Unread {
      brain: "company:10",
      rows: vec![row(
        "calendar:team",
        "calendar",
        "Team",
        json!({ "color": "primary", "realm": "organization", "tell": "creator", "hidden": "", "creator": "2",
          "createdAt": "1" }),
      )],
      path: "/organization/calendars?company=10&account=2",
      names: &["calendar:team", "writers"],
    },
    Unread {
      brain: "organization",
      rows: vec![row(
        "source:lunch",
        "source",
        "Lunch",
        json!({ "realm": "organization", "hiddenMine": "", "hiddenOrganization": "", "createdAt": "1" }),
      )],
      path: "/organization/sources?account=2",
      names: &["source:lunch", "color"],
    },
  ];

  for case in cases {
    let service = Service::fresh().await;
    let brain = service.stand.brain(case.brain);
    for one in case.rows {
      service.stand.write(brain, one);
    }

    let (status, refusal) = service.get(case.path).await;
    assert_eq!((status, refusal["code"].as_str()), (500, Some("failed")), "{:?}: {refusal}", case.names);
    let words = refusal["error"].as_str().unwrap();
    assert!(case.names.iter().all(|name| words.contains(name)), "{:?}: {words}", case.names);
  }
}

#[tokio::test]
async fn a_peer_env_file_that_cannot_be_read_is_named_and_one_that_does_not_stand_is_empty() {
  let folder = scratch();
  let stand = stand().await;
  let mut settings = settings(&stand, &folder);
  settings.brain = Peer::default();
  std::fs::create_dir_all(folder.join("data/env/brain.env")).unwrap();

  let Err(CallFault::Broken(why)) = peers::brain(&settings) else {
    panic!("a brain.env that is a folder is no env file")
  };
  assert!(why.contains("brain.env") && why.contains("cannot be read"), "{why}");

  std::fs::remove_dir(folder.join("data/env/brain.env")).unwrap();
  let Err(CallFault::Broken(why)) = peers::brain(&settings) else {
    panic!("a brain set nowhere is no brain")
  };
  assert!(why.contains("set nowhere"), "{why}");
}

#[tokio::test]
async fn a_last_event_id_that_is_no_number_is_a_bad_request() {
  let service = Service::fresh().await;
  let (status, refusal) = service
    .ask(
      Method::GET,
      "/events",
      Some(crate::support::TOKEN),
      &[("Last-Event-ID", "not-a-number"), ("Accept", "application/json")],
      None,
    )
    .await;
  assert_eq!((status, refusal["code"].as_str()), (400, Some("bad-request")), "{refusal}");
}
