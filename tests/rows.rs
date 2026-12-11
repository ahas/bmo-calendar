//! Stored rows and peers' answers read as they stand: what does not read fails the call naming it, and no
//! label, field or file is read as an empty or made-up value.

use bmo_calendar::peers::{self, CallFault};
use bmo_calendar::settings::Peer;
use reqwest::Method;
use serde_json::json;

use crate::support::{Service, scratch, settings, stand};

fn calendar_row(color: &str) -> serde_json::Value {
  json!({ "key": "calendar:mine", "type": "calendar", "text": "Mine", "labels": {
    "color": color, "realm": "mine", "hidden": "", "creator": "2", "createdAt": "1" } })
}

#[tokio::test]
async fn a_stored_calendar_whose_colour_is_no_word_fails_the_read_naming_the_row_and_the_label() {
  let service = Service::fresh().await;
  let brain = service.stand.brain("account:2");
  service.stand.write(brain, calendar_row("chartreuse"));

  let (status, refusal) = service.get("/mine/calendars?account=2").await;
  assert_eq!((status, refusal["code"].as_str()), (500, Some("failed")), "{refusal}");
  let words = refusal["error"].as_str().unwrap();
  assert!(
    words.contains("calendar:mine") && words.contains("color") && words.contains("chartreuse"),
    "{words}"
  );
}

#[tokio::test]
async fn a_stored_event_without_its_alarm_label_fails_the_read_naming_the_row_and_the_label() {
  let service = Service::fresh().await;
  let brain = service.stand.brain("account:2");
  service.stand.write(brain, calendar_row("primary"));
  service.stand.write(
    brain,
    json!({ "key": "event:lunch", "type": "event", "text": "Lunch", "labels": {
      "calendar": "mine", "start": "2026-03-02T12:00:00", "end": "2026-03-02T13:00:00", "allDay": "false",
      "repeat": "none", "creator": "2", "realm": "mine", "createdAt": "1", "skip": "" } }),
  );

  let (status, refusal) = service.get("/mine/events/lunch?account=2").await;
  assert_eq!((status, refusal["code"].as_str()), (500, Some("failed")), "{refusal}");
  let words = refusal["error"].as_str().unwrap();
  assert!(words.contains("event:lunch") && words.contains("alarm"), "{words}");
}

#[tokio::test]
async fn a_stored_booking_with_a_decision_time_that_is_no_moment_fails_naming_the_row() {
  let service = Service::fresh().await;
  let brain = service.stand.brain("company:10");
  service.stand.write(
    brain,
    json!({ "key": "booking:b1", "type": "booking", "text": "Planning", "labels": {
      "resource": "r1", "start": "2026-03-02T12:00:00", "end": "2026-03-02T13:00:00", "allDay": "false",
      "repeat": "none", "skip": "", "booker": "2", "state": "booked", "decidedBy": "2", "decidedAt": "soon",
      "reason": "", "requestedAt": "", "realm": "organization", "createdAt": "1" } }),
  );

  let (status, refusal) = service.get("/organization/bookings/b1?company=10&account=2").await;
  let words = refusal["error"].as_str().unwrap_or_default();
  assert!(
    status == 500 && words.contains("booking:b1") && words.contains("decidedAt"),
    "{status} {refusal}"
  );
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

#[tokio::test]
async fn a_stored_organization_calendar_without_its_writers_label_fails_the_read_naming_the_row_and_the_label()
 {
  let service = Service::fresh().await;
  let brain = service.stand.brain("company:10");
  service.stand.write(
    brain,
    json!({ "key": "calendar:team", "type": "calendar", "text": "Team", "labels": {
      "color": "primary", "realm": "organization", "tell": "creator", "hidden": "", "creator": "2",
      "createdAt": "1" } }),
  );

  let (status, refusal) = service.get("/organization/calendars?company=10&account=2").await;
  assert_eq!((status, refusal["code"].as_str()), (500, Some("failed")), "{refusal}");
  let words = refusal["error"].as_str().unwrap();
  assert!(words.contains("calendar:team") && words.contains("writers"), "{words}");
}

#[tokio::test]
async fn a_stored_source_without_its_colour_label_fails_the_read_naming_the_row_and_the_label() {
  let service = Service::fresh().await;
  let brain = service.stand.brain("organization");
  service.stand.write(
    brain,
    json!({ "key": "source:lunch", "type": "source", "text": "Lunch", "labels": {
      "realm": "organization", "hiddenMine": "", "hiddenOrganization": "", "createdAt": "1" } }),
  );

  let (status, refusal) = service.get("/organization/sources?account=2").await;
  assert_eq!((status, refusal["code"].as_str()), (500, Some("failed")), "{refusal}");
  let words = refusal["error"].as_str().unwrap();
  assert!(words.contains("source:lunch") && words.contains("color"), "{words}");
}

#[tokio::test]
async fn a_stored_event_without_its_start_label_fails_the_read_naming_the_row_and_the_label() {
  let service = Service::fresh().await;
  let brain = service.stand.brain("account:2");
  service.stand.write(brain, calendar_row("primary"));
  service.stand.write(
    brain,
    json!({ "key": "event:lunch", "type": "event", "text": "Lunch", "labels": {
      "calendar": "mine", "end": "2026-03-02T13:00:00", "allDay": "false", "alarm": "none",
      "repeat": "none", "creator": "2", "realm": "mine", "createdAt": "1", "skip": "" } }),
  );

  let (status, refusal) = service.get("/mine/events/lunch?account=2").await;
  assert_eq!((status, refusal["code"].as_str()), (500, Some("failed")), "{refusal}");
  let words = refusal["error"].as_str().unwrap();
  assert!(words.contains("event:lunch") && words.contains("start"), "{words}");
}

#[tokio::test]
async fn a_stored_booking_without_its_booker_label_fails_the_read_naming_the_row_and_the_label() {
  let service = Service::fresh().await;
  let brain = service.stand.brain("company:10");
  service.stand.write(
    brain,
    json!({ "key": "booking:b1", "type": "booking", "text": "Planning", "labels": {
      "resource": "r1", "start": "2026-03-02T12:00:00", "end": "2026-03-02T13:00:00", "allDay": "false",
      "repeat": "none", "skip": "", "state": "booked", "decidedBy": "", "decidedAt": "", "reason": "",
      "requestedAt": "", "realm": "organization", "createdAt": "1" } }),
  );

  let (status, refusal) = service.get("/organization/bookings/b1?company=10&account=2").await;
  let words = refusal["error"].as_str().unwrap_or_default();
  assert!(
    status == 500 && words.contains("booking:b1") && words.contains("booker"),
    "{status} {refusal}"
  );
}
