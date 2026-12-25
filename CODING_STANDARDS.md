# GameUP coding standards

Read by the code-review Standards axis, alongside the invariants in
`AGENTS.md`.

## Tests

- A test that silently skips because an external tool or resource is absent
  is a coverage hole: flag it in review. A skip is acceptable only when
  `AGENTS.md` documents it as intentional (the 7z/RAR-dependent reinstall,
  verify, and doctor tests skip green when the required tool is absent) or when
  the test fails loudly with a clear message.
- Build test fixtures from library crates (e.g. `zip`) instead of shelling
  out to external tools when a crate exists; reserve external tools for the
  behaviour under test itself (the 7z/RAR reinstall path).
