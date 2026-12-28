# GameUP documentation

This index covers both end-user guides and the developer, maintainer, and agent
documentation required by [SPEC.md](../SPEC.md) capability C26.

## Using GameUP

- [README.md](../README.md) (English) and [README.uk.md](../README.uk.md)
  (Ukrainian): install, quick starts, CLI tasks, disk space, deletions, sharing,
  and optional features.
- [maintenance.md](maintenance.md): runtime dependencies, 7-Zip, `doctor` and
  logs, stored settings/profiles/resume/history/work data, cleanup, and
  troubleshooting.
- [zerotier-walkthrough.md](zerotier-walkthrough.md): share folders or archives
  between two machines over a ZeroTier VPN.
- [tui-checklist.md](tui-checklist.md): TUI controls and manual verification.
- [gui-checklist.md](gui-checklist.md): GUI controls and manual verification.

## Developing and maintaining GameUP

- [architecture.md](architecture.md): system overview, module map (every Rust
  source file), core data flows, invariants, persistence, and extension points.
- [development.md](development.md): build requirements, tests, fixtures,
  debugging, platform notes, and local checks.
- [release.md](release.md): versioning, the release workflow, local package
  builds, artifact verification, and hotfix/rollback procedures.
- [CONTRIBUTING.md](../CONTRIBUTING.md): contributor setup, build/run commands,
  and packaging quick reference.
- [AGENTS.md](../AGENTS.md): agent and maintainer workflow rules, documentation
  map, and synchronization requirements.

## Planning and status

- [SPEC.md](../SPEC.md): capabilities, limitations, policies, and change process.
- [PLAN.md](../PLAN.md): remaining tasks and verification scope.
- [PROGRESS.md](../PROGRESS.md): current status snapshot and next tasks.
- [CODING_STANDARDS.md](../CODING_STANDARDS.md): review standards for tests and
  fixtures.
