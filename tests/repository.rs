//! What no tracked file may hold: the personal data `PERSONAL-DATA.md` names.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Every file git tracks or would track: the committed ones and the new ones it does not ignore.
fn tracked_files() -> Vec<String> {
  let output = Command::new("git")
    .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
    .current_dir(ROOT)
    .output()
    .expect("git ls-files runs");
  assert!(
    output.status.success(),
    "git ls-files failed: {}",
    String::from_utf8_lossy(&output.stderr)
  );
  let mut files: Vec<String> = String::from_utf8(output.stdout)
    .expect("tracked paths are UTF-8")
    .split('\0')
    .filter(|path| !path.is_empty())
    .map(str::to_owned)
    .collect();
  files.sort();
  files.dedup();
  files
}

/// The text of a tracked file, or nothing when it is gone from the work tree or is not UTF-8 text.
fn text_of(path: &str) -> Option<String> {
  match fs::read(Path::new(ROOT).join(path)) {
    Ok(bytes) => String::from_utf8(bytes).ok(),
    Err(error) if error.kind() == ErrorKind::NotFound => None,
    Err(error) => panic!("{path} is unreadable: {error}"),
  }
}

fn tracked_texts() -> Vec<(String, String)> {
  tracked_files()
    .into_iter()
    .filter_map(|path| text_of(&path).map(|text| (path, text)))
    .collect()
}

/// One form no tracked file may hold, and the kind the check reports it as (`PERSONAL-DATA.md`).
struct PersonalData {
  kind: &'static str,
  pattern: Regex,
}

/// The forms no tracked file may hold, each with the kind the check reports it as. No value is admitted:
/// every form a line holds fails (`PERSONAL-DATA.md`).
fn personal_data() -> &'static [PersonalData] {
  static FORMS: LazyLock<Vec<PersonalData>> = LazyLock::new(|| {
    let form = |kind, source: &str| PersonalData {
      kind,
      pattern: Regex::new(source).expect("a personal-data form"),
    };

    vec![
      form("a mail address", r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"),
      form("a home path", r"(?:/home/|/Users/|[A-Za-z]:\\Users\\)[A-Za-z0-9._-]+"),
      form("a telephone number", r"\b01[016789][-. ]?[0-9]{3,4}[-. ][0-9]{4}\b"),
      form("a telephone number", r"\b0[2-9][0-9]?[-. ][0-9]{3,4}[-. ][0-9]{4}\b"),
      form("a telephone number", r"\+\d{1,3}[-. ]\d{2,4}[-. ]\d{3,4}"),
      form("a telephone number", r"\+\d{9,15}\b"),
      form("a token", r"\bgh[pousr]_[A-Za-z0-9]{20,}"),
      form("a token", r"\bgithub_pat_[A-Za-z0-9_]{20,}"),
      form("a token", r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b"),
      form("a token", r"\bsk-[A-Za-z0-9_-]{20,}"),
      form("a token", r"\bxox[baprs]-[A-Za-z0-9-]{10,}"),
      form("a token", r"\bAIza[0-9A-Za-z_-]{35}"),
      form("a token", r"\bglpat-[A-Za-z0-9_-]{20,}"),
      form("a token", r"\bnpm_[A-Za-z0-9]{36}\b"),
      form("a token", r"-----BEGIN (?:[A-Z]+ )?PRIVATE KEY-----"),
      form("a private network address", r"\b10\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\b"),
      form("a private network address", r"\b192\.168\.[0-9]{1,3}\.[0-9]{1,3}\b"),
      form("a private network address", r"\b172\.(?:1[6-9]|2[0-9]|3[01])\.[0-9]{1,3}\.[0-9]{1,3}\b"),
      form(
        "a private network address",
        r"\b100\.(?:6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.[0-9]{1,3}\.[0-9]{1,3}\b",
      ),
      form("a private network address", r"(?i)\b(?:f[cd][0-9a-f]{2}|fe80):"),
    ]
  });

  FORMS.as_slice()
}

/// The kinds a line holds, each found by its form.
fn personal_data_in(line: &str) -> BTreeSet<&'static str> {
  personal_data()
    .iter()
    .filter(|form| form.pattern.is_match(line))
    .map(|form| form.kind)
    .collect()
}

#[test]
fn no_personal_data_in_tracked_files() {
  let mut found = Vec::new();

  for (path, text) in tracked_texts() {
    for (index, line) in text.lines().enumerate() {
      for kind in personal_data_in(line) {
        found.push(format!("{path}:{}: {kind}", index + 1));
      }
    }
  }

  assert!(found.is_empty(), "personal data in tracked files (PERSONAL-DATA.md): {found:#?}");
}

#[test]
fn the_personal_data_check_finds_each_form() {
  // The forms are put together here so that this file does not itself hold one.
  let (at, user, folder) = ("@", "tester", "notes");
  let (prefix, middle, last) = ("010", "1234", "5678");
  let (network, unit) = ("10", "0");
  let body = "a".repeat(36);

  let examples = [
    ("a mail address", format!("{user}{at}tester.test")),
    ("a home path", format!("/home/{user}/{folder}")),
    ("a telephone number", format!("{prefix}-{middle}-{last}")),
    ("a token", format!("ghp_{body}")),
    ("a private network address", format!("{network}.{unit}.{unit}.1")),
  ];

  for (kind, text) in examples {
    assert!(personal_data_in(&text).contains(kind), "{kind} is not found in its own form");
  }

  for text in ["a neutral line", "writer-a", "room:a", "release 1.2.3"] {
    assert!(personal_data_in(text).is_empty(), "the check flags the neutral line {text}");
  }
}
