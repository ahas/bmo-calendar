//! The calendar as a project's source (`docs/api.md`, 「As a project's source」): the three reads answer the reader
//! `Owner-Key` names on a service-token call, over the events that reader reads alone.

use reqwest::Method;
use serde_json::json;

use crate::support::{CONSOLE, Service, TOKEN, local_in};

#[tokio::test]
async fn a_reader_finds_resolves_and_reads_their_own_events_and_nothing_of_anothers() {
  let service = Service::fresh().await;
  service.get("/mine/calendars?account=2").await;
  service.get("/mine/calendars?account=3").await;
  let (_, made) = service
    .post(
      "/mine/events?account=2",
      json!({ "calendarId": "mine", "title": "Launch review", "description": "Bring the plan.", "start": local_in(60), "end": local_in(120) }),
    )
    .await;
  let (_, theirs) = service
    .post(
      "/mine/events?account=3",
      json!({ "calendarId": "mine", "title": "Launch party", "start": local_in(60), "end": local_in(120) }),
    )
    .await;
  let mine = format!("mine:{}", made["id"].as_str().unwrap());
  let other = format!("mine:{}", theirs["id"].as_str().unwrap());
  let reader = [("Owner-Key", "2")];

  let (_, found) = service
    .ask(Method::GET, "/project-source/find?kind=event&q=launch", Some(TOKEN), &reader, None)
    .await;
  let (_, resolved) = service
    .ask(
      Method::POST,
      "/project-source/resolve",
      Some(TOKEN),
      &reader,
      Some(json!({ "refs": [mine, other] })),
    )
    .await;
  let (read, text) = service
    .ask(Method::GET, &format!("/project-source/read?ref={mine}"), Some(TOKEN), &reader, None)
    .await;
  let (console, _) = service
    .ask(Method::GET, "/project-source/find?kind=event", Some(CONSOLE), &reader, None)
    .await;

  let refs: Vec<&str> = found["items"]
    .as_array()
    .unwrap()
    .iter()
    .map(|item| item["ref"].as_str().unwrap())
    .collect();
  assert_eq!(refs, vec![mine.as_str()]);
  assert_eq!(resolved["items"][0]["state"], "ok");
  assert_eq!(resolved["items"][0]["title"], "Launch review");
  assert!(resolved["items"][0]["path"].as_str().unwrap().starts_with("/calendar/day/"));
  assert_eq!(resolved["items"][1]["state"], "gone");
  assert_eq!(read, 200);
  assert!(text["text"].as_str().unwrap().contains("Bring the plan."));
  assert_ne!(console, 200);
}
