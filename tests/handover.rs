//! An alarm handed over to a promise: the alarm off, the promise written once, and no moment lost or rung
//! twice wherever the handover is cut off.

use bmo_calendar::model::{epoch_of, now_ms, parse_local};
use serde_json::{Value, json};

use crate::support::{MEMBER_SUPERVISOR, OWNER_ROOM, OWNER_SUPERVISOR, Service, local_in};

const AGENT: &str = OWNER_SUPERVISOR;

/// An event an hour ahead with an alarm five minutes before it, set by the supervisor.
async fn armed(service: &Service) -> String {
  service.get("/mine/calendars?account=1").await;
  let body = json!({
    "calendarId": "mine", "title": "Call the bank", "start": local_in(60), "end": local_in(90), "alarm": "5",
  });
  let (status, event) = service.post(&format!("/mine/events?account=1&holderName={AGENT}"), body).await;
  assert_eq!(status, 201, "{event}");
  event["id"].as_str().unwrap().to_owned()
}

async fn hand(service: &Service, id: &str, body: Value) -> (u16, Value) {
  service.post(&format!("/mine/events/{id}/alarm-handover?account=1"), body).await
}

fn event(service: &Service, id: &str) -> Value {
  service.stand.live(&format!("event:{id}")).remove(0)
}

#[tokio::test]
async fn a_handed_alarm_becomes_one_promise_beside_the_event() {
  let service = Service::fresh().await;
  let brain = service.stand.agent_brain(AGENT);
  let id = armed(&service).await;
  let begins = event(&service, &id)["validFrom"].clone();

  let (status, handed) = hand(&service, &id, json!({ "room": OWNER_ROOM })).await;
  assert_eq!(status, 200, "{handed}");

  let written = service.stand.of_brain(brain);
  assert_eq!(written.len(), 1, "{written:?}");
  assert_eq!(written[0]["id"], handed["memoryId"]);
  assert_eq!(written[0]["type"], "promise");
  assert_eq!(written[0]["schedule"]["room"], OWNER_ROOM);
  assert_eq!(
    written[0]["schedule"]["rules"][0]["near"],
    json!({ "of": { "anchor": { "unit": "calendar", "key": format!("event:{id}") } }, "offset": { "minutes": -5 } })
  );
  assert!(service.stand.anchor(&format!("event:{id}")).is_some());
  let labels = &event(&service, &id)["labels"];
  assert_eq!((&labels["alarm"], &labels["handover"]), (&json!("none"), &Value::Null));
  assert!(service.stand.instructions().is_empty());
  assert_eq!(event(&service, &id)["validFrom"], begins);

  assert_eq!(
    hand(&service, &id, json!({ "room": OWNER_ROOM })).await.0,
    422,
    "no alarm is left to hand"
  );
}

#[tokio::test]
async fn a_promise_that_stands_takes_the_schedule_given() {
  let service = Service::fresh().await;
  let brain = service.stand.agent_brain(AGENT);
  let id = armed(&service).await;
  let stood = service.stand.write(
    brain,
    json!({ "type": "promise", "text": "Call the bank.", "labels": { "kept": "yes" }, "actorName": "tester" }),
  );
  let schedule = json!({ "rules": [{ "at": ["2099-01-04T09:00"] }] });

  let asked = json!({ "room": "private", "memoryId": stood["id"], "schedule": schedule });
  let (status, handed) = hand(&service, &id, asked).await;
  assert_eq!(status, 200, "{handed}");

  let written = service.stand.of_brain(brain);
  let live: Vec<&Value> = written.iter().filter(|memory| memory["status"] == "active").collect();
  assert_eq!((written.len(), live.len()), (2, 1), "{written:?}");
  assert_eq!(live[0]["id"], handed["memoryId"]);
  assert_eq!(live[0]["labels"]["kept"], "yes");
  assert_eq!(live[0]["schedule"]["rules"], schedule["rules"]);
  assert_eq!(live[0]["schedule"]["room"], "private");
}

#[tokio::test]
async fn another_accounts_supervisor_takes_nothing_from_this_one() {
  let service = Service::fresh().await;
  let brain = service.stand.agent_brain(MEMBER_SUPERVISOR);
  service.get("/mine/calendars?account=1").await;
  let body = json!({
    "calendarId": "mine", "title": "Call the bank", "start": local_in(60), "end": local_in(90), "alarm": "5",
  });
  let path = format!("/mine/events?account=1&holderName={MEMBER_SUPERVISOR}");
  let (_, made) = service.post(&path, body).await;
  let id = made["id"].as_str().unwrap();

  assert_eq!(hand(&service, id, json!({ "room": OWNER_ROOM })).await.0, 403);
  assert!(service.stand.of_brain(brain).is_empty());
  assert_eq!(event(&service, id)["labels"]["alarm"], "5");
}

#[tokio::test]
async fn a_handover_the_brain_refuses_leaves_the_alarm_on() {
  let service = Service::fresh().await;
  let id = armed(&service).await;
  let (status, refusal) = hand(&service, &id, json!({ "room": OWNER_ROOM })).await;
  assert_eq!((status, &refusal["code"]), (422, &json!("no-handover")), "the agent has no brain");

  service.stand.agent_brain(AGENT);
  service.stand.peers.lock().unwrap().refuses_schedules = Some(400);
  assert_eq!(hand(&service, &id, json!({ "room": OWNER_ROOM })).await.0, 502);
  let labels = &event(&service, &id)["labels"];
  assert_eq!((&labels["alarm"], &labels["handover"]), (&json!("5"), &Value::Null));
}

#[tokio::test]
async fn a_handover_cut_off_is_finished_by_a_beat_through_an_edit() {
  let service = Service::fresh().await;
  let brain = service.stand.agent_brain(AGENT);
  let id = armed(&service).await;
  service.stand.peers.lock().unwrap().refuses_schedules = Some(500);
  assert_eq!(hand(&service, &id, json!({ "room": OWNER_ROOM })).await.0, 502);

  let path = format!("/mine/events/{id}?account=1");
  assert_eq!(service.patch(&path, json!({ "title": "Call the branch" })).await.0, 200);
  assert!(event(&service, &id)["labels"]["handover"].is_string(), "an edit keeps what is owed");

  service.stand.peers.lock().unwrap().refuses_schedules = None;
  service.post("/beats", json!({})).await;
  service.post("/beats", json!({})).await;
  assert_eq!(service.stand.of_brain(brain).len(), 1);
  assert_eq!(event(&service, &id)["labels"]["handover"], Value::Null);
}

/// An event whose alarm moment passed five minutes ago, its handover begun at `at` and cut off; then a beat.
async fn cut_off(service: &Service, id: &str, at: i64) {
  let brain = service.stand.brain("account:1");
  let pending = json!({ "at": at, "alarm": "15", "agent": AGENT, "room": OWNER_ROOM, "memoryId": null, "schedule": null });
  service.stand.write(
    brain,
    json!({
      "key": format!("event:{id}"), "type": "event", "text": "Standup", "actorName": "tester",
      "validFrom": epoch_of(parse_local(&local_in(10)).unwrap()),
      "labels": { "calendar": "mine", "start": local_in(10), "end": local_in(20), "allDay": "false",
        "alarm": "none", "repeat": "none", "creator": "1", "setBy": AGENT, "realm": "mine", "createdAt": "1",
        "skip": "", "handover": pending.to_string() },
    }),
  );
  let path = format!("/mine/events/{id}?account=1");
  service.until(async |service| service.get(&path).await.0 == 200).await;
  service.post("/beats", json!({})).await;
  service
    .until(async |service| !event(service, id)["labels"]["handover"].is_string())
    .await;
}

#[tokio::test]
async fn a_moment_between_the_alarm_going_off_and_the_promises_write_is_told_once() {
  let service = Service::fresh().await;
  let agent = service.stand.agent_brain(AGENT);
  service.get("/mine/calendars?account=1").await;

  cut_off(&service, "between", now_ms() - 600_000).await;

  assert_eq!(service.stand.of_brain(agent).len(), 1);
  service.post("/beats", json!({})).await;
  assert_eq!(service.stand.instructions().len(), 1);
}

#[tokio::test]
async fn a_promise_already_written_is_not_written_again_and_rings_what_came_after_it() {
  let service = Service::fresh().await;
  let agent = service.stand.agent_brain(AGENT);
  service.get("/mine/calendars?account=1").await;
  let at = now_ms() - 600_000;
  // Written before the alarm's moment, so that moment is the brain's to ring.
  service.stand.peers.lock().unwrap().written_at = Some(at + 1_000);
  service.stand.write(
    agent,
    json!({
      "key": "calendar-event:written", "type": "promise", "text": "Standup.", "actorName": "calendar",
      "labels": { "calendarHandover": format!("written:{at}") },
    }),
  );

  cut_off(&service, "written", at).await;

  assert_eq!(service.stand.of_brain(agent).len(), 1);
  assert!(service.stand.instructions().is_empty());
}
