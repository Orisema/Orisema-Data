# Release readiness checklist

Orisema Data is an experimental, single-operator application. **Do not publish a production-ready or multi-user release** until authentication, authorization, auditing and a security review are implemented.

## Before tagging a release

- [ ] GitHub Actions: Rust formatting, check, tests, Clippy, frontend checks and container build pass.
- [ ] Both [frontend dependency audits](../CONTRIBUTING.md#frontend-dependency-audits) pass on the candidate commit.
- [ ] Confirm the container image starts, serves `/api/v1/health` and serves the frontend.
- [ ] Validate a fresh Compose installation with generated credentials on a trusted local machine.
- [ ] Verify an upgrade from an existing RustDB installation with a tested PostgreSQL backup, unchanged `RUSTDB_ENCRYPTION_KEY` and existing volume mapping.
- [ ] Verify saved encrypted connections can still be opened after upgrade.
- [ ] Check `.env` and logs for secret exposure; ensure no credentials are committed.
- [ ] Verify documentation, license (AGPL-3.0-only), changelog and version number match the tag.
- [ ] Document the known limitations: PostgreSQL-only, local/single operator, local login only, no general RBAC/audit.
- [ ] Publish release notes with a migration warning: `RUSTDB_*` variables, Compose service, image and volume names remain legacy-compatible.

## Scope of CI

CI runs Rust and frontend checks, builds both images and performs a
[disposable upgrade and restore rehearsal](upgrade-safety.md#automated-upgrade-rehearsal).
This covers one pinned RustDB baseline and synthetic data. The installation-specific
Compose, backup, key management and security checks above still require verification.

## Compatibility warning

Do not rename `rustdb-data` or regenerate the encryption key as part of a cosmetic rebrand. See [upgrade-safety.md](upgrade-safety.md).
