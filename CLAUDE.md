# Working in this repository

This repository is bmo-calendar: the platform's dated events, kept as memories in the brain service
(the brain is the master, this unit the subordinate), shown in the console and told to the supervisor
when due. `docs/design.md` states what it is; `docs/api.md` is the boundary contract.

## Rules

- **A document is optional.** Where one is written, it states concise structural facts and goals only, as
  "feature A works through B"; an existing one that says far more may be cut down to that.
- **The brain holds the truth.** This unit keeps only what can be rebuilt from the brain: a cache and the
  told marks. No calendar or event is written anywhere but the brain.
- **Two realms, never one:** an account's and the organization's are different brains.
- **No clock bound on any request.** The minute beat is a schedule, not a bound.
- **Tests live in `tests/`,** one harness `tests/main.rs`; checks, all run by the testbed (`bmo check`): its
  Cargo workspace check (rustfmt, and clippy over every target with warnings denied) and `cargo check` on every
  crate a change marks, no Cargo step declared in `testbed.toml`; `cargo test`; the client's `bun run check`.
- **English only** in code, documents, tests and commits; other languages in the bundle's language packs
  (`ko`, `ja`, `zh-CN`) and the quick entry's data file alone.
- **No personal data, no names of agents, owners or hosts** in code, documents or commits.
- **Versions:** the set's, read off the git tag when a build is made and handed to it as `BMO_VERSION`, which
  the health and `--version` answer (bmo-chat's `docs/conventions.md`, 「Versions」); the manifest's version is a
  placeholder that never moves; no sibling version pins.
- Depend only on the base libraries (bmo-app-sdk's service, transport, settings, events, openapi, tool and testing
  crates, bmo-chat, bmo-chat-client, bmo-console-face, bmo-ui) and this unit's own crates; other units through their documented APIs, over HTTP on the road the transport gives
  them.
