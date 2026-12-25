//! The settings an earlier release wrote, settled before the new one reads them.

use bmo_calendar::settle::settle;

use crate::support::scratch;

#[test]
fn the_tables_of_peers_found_by_slots_go_and_the_others_stay() {
  let file = scratch().join("settings.local.toml");
  std::fs::write(
    &file,
    "[outlook]\ngraph_address = \"g\"\n\n[page_tokens]\naddress = \"a\"\ntoken = \"t\"\n",
  )
  .unwrap();

  assert_eq!(settle(&file), Ok(true));
  assert_eq!(std::fs::read_to_string(&file).unwrap(), "[outlook]\ngraph_address = \"g\"\n");
  assert_eq!(settle(&file), Ok(false));
}
