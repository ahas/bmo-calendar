//! Anchors: each event's times kept in the brain as the event stands, sent again where the brain did not take
//! them.

use serde_json::{Value, json};

use crate::support::Service;

async fn anchored(service: &Service, key: &str, holds: impl Fn(Option<&Value>) -> bool) -> Option<Value> {
  service.until(async |service| holds(service.stand.anchor(key).as_ref())).await;
  service.stand.anchor(key)
}

async fn made(service: &Service, start: &str, end: &str, repeat: &str) -> String {
  service.get("/mine/calendars?account=1").await;
  let body =
    json!({ "calendarId": "mine", "title": "Review", "start": start, "end": end, "repeat": repeat });
  let (status, event) = service.post("/mine/events?account=1", body).await;
  assert_eq!(status, 201, "{event}");
  event["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn an_events_anchor_follows_it_until_it_is_cancelled() {
  let service = Service::fresh().await;
  let id = made(&service, "2027-01-31T09:00:00", "2027-01-31T10:30:00", "monthly").await;
  let key = format!("event:{id}");

  let anchor = anchored(&service, &key, |anchor| anchor.is_some()).await.unwrap();
  assert_eq!(anchor["lasts"], json!({ "minutes": 90 }));
  let schedule = &anchor["schedule"];
  assert!(!schedule["zone"].as_str().unwrap().is_empty());
  assert_eq!(
    schedule["rules"],
    json!([{ "every": { "unit": "month" }, "start": "2027-01-31T09:00:00" }])
  );
  assert_eq!(schedule["except"], json!([{ "monthDays": [28, 29, 30] }]));

  let skipped = format!("/mine/events/{id}?account=1&occurrence=2027-03-31T09:00:00");
  assert_eq!(service.delete(&skipped).await.0, 204);
  let anchor = anchored(&service, &key, |anchor| {
    anchor.is_some_and(|anchor| anchor["schedule"]["except"][0]["dates"] == json!(["2027-03-31"]))
  })
  .await;
  assert!(anchor.is_some());

  assert_eq!(service.delete(&format!("/mine/events/{id}?account=1")).await.0, 204);
  assert_eq!(anchored(&service, &key, |anchor| anchor.is_none()).await, None);
}

#[tokio::test]
async fn an_anchor_the_brain_did_not_take_is_sent_again_by_a_beat_and_a_restart() {
  let service = Service::fresh().await;
  service.stand.peers.lock().unwrap().anchors_down = true;
  let id = made(&service, "2027-01-04T09:00:00", "2027-01-04T10:00:00", "none").await;
  let key = format!("event:{id}");
  assert_eq!(service.stand.anchor(&key), None);

  service.stand.peers.lock().unwrap().anchors_down = false;
  service.post("/beats", json!({})).await;
  let anchor = anchored(&service, &key, |anchor| anchor.is_some()).await.unwrap();
  assert_eq!(anchor["schedule"]["rules"], json!([{ "at": ["2027-01-04T09:00:00"] }]));

  service.stand.peers.lock().unwrap().anchors_down = true;
  assert_eq!(service.delete(&format!("/mine/events/{id}?account=1")).await.0, 204);
  let (stand, folder) = service.stop().await;
  stand.peers.lock().unwrap().anchors_down = false;
  let service = Service::start(&stand, folder).await;
  assert_eq!(anchored(&service, &key, |anchor| anchor.is_none()).await, None);
}
