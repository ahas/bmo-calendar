//! The OpenAPI document: the committed one is what the code generates, and each tool entry's input is the
//! schema the tool's folder places.

use bmo_calendar::openapi::{openapi, openapi_json};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

#[test]
fn the_committed_document_is_the_generated_one() {
  let committed = std::fs::read_to_string(format!("{ROOT}/docs/openapi.json")).unwrap_or_default();
  assert!(
    committed == openapi_json(),
    "docs/openapi.json differs from what the code generates; write it again with `bmo-calendar openapi`"
  );
}

#[test]
fn each_tools_input_is_the_schema_its_folder_places() {
  let document = openapi();
  let manifest: toml::Table = std::fs::read_to_string(format!("{ROOT}/tools/calendar/tool.toml"))
    .unwrap()
    .parse()
    .unwrap();
  let entries = manifest["entry"].as_array().unwrap();
  let tools = document["x-tools"].as_array().unwrap();
  assert_eq!(tools.len(), entries.len());
  for (tool, entry) in tools.iter().zip(entries) {
    assert_eq!(tool["name"].as_str(), entry["name"].as_str());
    assert_eq!(tool["namespace"].as_str(), entry["namespace"].as_str());
    let file = entry["input"].as_str().unwrap();
    let placed: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(format!("{ROOT}/tools/calendar/{file}")).unwrap())
        .unwrap();
    assert_eq!(tool["input"], placed, "{file}");
  }
}
