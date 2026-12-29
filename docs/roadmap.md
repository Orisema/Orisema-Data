# Orisema Data roadmap (formerly RustDB)

No promised dates. Checked items below track implemented work. See the [release checklist](release-checklist.md) for separate release gates.

## Existing RustDB v0.2
- [x] PostgreSQL connection manager and tests.
- [x] Schema explorer, Monaco SQL editor and result grid.
- [x] Saved queries, tabs, history, CSV and cancellation.
- [x] Encrypted stored credentials, local Compose and CI.
- [ ] Authentication, users, RBAC and audit.

## Phase 0 — Rebranding (complete)
- [x] Introduce Orisema Data project identity and migration plan in documentation.
- [x] Rename Rust package identifiers and server binary, retaining legacy directory and environment variable names.
- [x] Update frontend HTML title and package metadata.
- [x] Verify workbench branding, CSV filenames, package metadata and GitHub publishing guidance.
- [x] Migrate primary repository to GitHub `Orisema/Orisema-Data`.

## Phase 1 — Security for shared use

[Proposed security RFC](rfcs/0001-phase-1-security.md) · [Phase 1 tracker](https://github.com/Orisema/Orisema-Data/issues/19)

- [x] [1.1-A — local administrator storage and bootstrap](admin-init.md).
- [x] [1.1-B — local HTTPS, login and single-process sessions](local-access.md).
- [ ] Browser data isolation, access recovery and broader session lifecycle.
- [ ] User roles, connection-scoped permissions and audit trail.
- [ ] Security tests and threat model; prohibit unauthenticated public exposure.

## Phase 2 — Database instance management
- [ ] Discover/register PostgreSQL instances and health status.
- [ ] Manage connection inventory without exposing credentials.
- [ ] Define safe, least-privilege instance administration.

## Phase 3 — Optional Orisema Infrastructure integration
- [ ] RFC for versioned API, authentication, error contracts and lifecycle ownership.
- [ ] Mock integration and failure-isolation tests.
- [ ] Optional PostgreSQL instance discovery/registration and connection diagnostics.
- [ ] Infrastructure manages container lifecycle; Data manages logical database administration.
- [ ] Neither project requires the other to run.

## Phase 4 — Expand
- [ ] MySQL/MariaDB drivers.
- [ ] Tested backup/restore and additional administration.
- [ ] Remote access only with authenticated, audited security design.
- [ ] Future drivers: SQL Server, Firebird, Oracle as separately prioritized.

**Out of scope:** Gera Base integration, automatic public exposure, mandatory coupling, or an unreviewed license change.
