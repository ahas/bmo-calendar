//! Who reaches what: the account service's relations alone say it. A console call reads its own account's
//! realm and never another's, a role it carries grants nothing, a company is read by those the relations let
//! read it, a call naming no account owns nothing, and a relation store that does not answer allows nothing.

use reqwest::Method;
use serde_json::{Value, json};

use crate::support::{Service, ids};

fn lunch() -> Value {
  json!({ "calendarId": "mine", "title": "Lunch", "start": "2026-03-02T12:00:00", "end": "2026-03-02T13:00:00" })
}

#[tokio::test]
async fn a_console_call_reads_its_own_realm_whatever_account_it_names() {
  let service = Service::fresh().await;
  service.console(Method::GET, "/mine/calendars", "2", None).await;
  let (_, own) = service.console(Method::POST, "/mine/events", "2", Some(lunch())).await;
  let id = own["id"].as_str().unwrap().to_owned();

  // The platform administrator naming another's account reads his own realm, where no such event stands.
  let one = format!("/mine/events/{id}?account=2");
  let (status, _) = service.console(Method::GET, &one, "1", None).await;
  assert_eq!(status, 404);
  let (status, refusal) =
    service.console(Method::PATCH, &one, "1", Some(json!({ "title": "Dinner" }))).await;
  assert_eq!((status, refusal["code"].as_str()), (404, Some("not-found")));
  assert_eq!(service.stand.live(&format!("event:{id}")).len(), 1);
  assert_eq!(
    service.stand.live(&format!("event:{id}"))[0]["text"]
      .as_str()
      .map(|text| text.starts_with("Lunch")),
    Some(true)
  );
  assert!(
    service.stand.related("user:2", "owner", "calendar/account:2"),
    "the account owns its own realm"
  );
}

#[tokio::test]
async fn a_role_grants_nothing_and_a_company_is_read_by_its_relations() {
  let service = Service::fresh().await;
  let path = "/organization/calendars?company=10";
  // Member 4 stands in company 20: an administrator's role carried in the call gives it nothing of company 10.
  let (status, _) = service.console(Method::GET, path, "4", None).await;
  assert_eq!(status, 404);
  // Member 3 stands in a unit below company 10, which owns its realm: it reads and writes there.
  let (status, page) = service.console(Method::GET, path, "3", None).await;
  assert_eq!((status, ids(&page)), (200, ["organization".to_owned()].into()));
  assert!(service.stand.related("unit:10", "owner", "calendar/company:10"));
  // The platform's own realm is nobody's: a member reads nothing of it.
  let (status, _) = service
    .console(Method::GET, "/organization/calendars?company=platform", "3", None)
    .await;
  assert_eq!(status, 404);
}

#[tokio::test]
async fn a_service_call_naming_no_account_owns_nothing() {
  let service = Service::fresh().await;
  let (status, refusal) = service.get("/mine/calendars").await;
  assert_eq!((status, refusal["code"].as_str()), (422, Some("no-account")));
  let (status, page) = service.get("/organization/calendars").await;
  assert_eq!((status, page["items"].as_array().map(Vec::len)), (200, Some(0)));
  let (status, page) = service.get("/organization/companies").await;
  assert_eq!((status, page["items"].as_array().map(Vec::len)), (200, Some(0)));
}

#[tokio::test]
async fn a_service_write_naming_no_account_is_refused_and_nothing_is_written() {
  let service = Service::fresh().await;
  let before = service.stand.peers.lock().unwrap().memories.len();
  let (status, refusal) = service
    .post("/organization/calendars", json!({ "name": "Holidays", "color": "info" }))
    .await;
  assert_eq!((status, refusal["code"].as_str()), (422, Some("no-account")), "{refusal}");
  assert_eq!(service.stand.peers.lock().unwrap().memories.len(), before);
}

#[tokio::test]
async fn an_unanswered_relation_check_allows_nothing() {
  let service = Service::fresh().await;
  let (status, _) = service.console(Method::GET, "/organization/calendars?company=10", "2", None).await;
  assert_eq!(status, 200);
  service.stand.peers.lock().unwrap().relations_down = true;
  let (status, refusal) =
    service.console(Method::GET, "/organization/calendars?company=10", "2", None).await;
  assert_eq!(refusal["code"].as_str(), Some("access-unchecked"), "{status}");
  let (status, refusal) = service.console(Method::GET, "/accounts/2/removal", "1", None).await;
  assert_eq!(refusal["code"].as_str(), Some("access-unchecked"), "{status}");
}
