# RFC 0001 — Identity, connection permissions and audit for Orisema Data

**Status** — Proposed for human review. [Phase 1](https://github.com/Orisema/Orisema-Data/issues/19) · [Design milestone 1.0](https://github.com/Orisema/Orisema-Data/issues/20) · [Roadmap](../roadmap.md)

This document proposes a security contract for the [v0.2 architecture](../architecture.md).
Only the [current security policy](../../SECURITY.md) describes protections available today.
Keep the service on loopback on a trusted workstation with one operator. Accepting this
RFC does not authorize a shared deployment or change any existing installation.

## Decision and scope

Start with local accounts so an operator can use the application offline. Keep the
identity boundary independent of the account provider. An external identity provider
would centralize account lifecycle but introduces availability, identity mapping
and recovery decisions. Defer OIDC until those decisions have an owner.

Enforce permissions in the server before any target access. Preserve the separation
between internal configuration storage and target PostgreSQL servers. Keep the API
paths and document the new session requirement before rollout. Public hosting,
Infrastructure integration, additional database drivers and migration of runtime
identifiers are outside this RFC.

## Threat model

The browser sends untrusted requests to Axum. The server authenticates the caller,
checks the operation against current grants, then uses the repository or driver.
The internal PostgreSQL database holds identities, grants, session records,
encrypted target credentials and audit events. The host supplies the credential
encryption key separately. A target is outside this trust boundary. The operator
controls the host, backup media and recovery commands.

| Actor and boundary | Asset or failure | Required control | Verification |
|---|---|---|---|
| Unauthenticated visitor or foreign origin → API | Account takeover or unintended action | Local bootstrap, session validation, Host and Origin checks, CSRF protection | T1 |
| Authenticated user → another connection | Disclosure of inventory, metadata or results | Filter at the repository and authorize each object before credential use | T2 |
| User → query worker | Interference with another session or duplicate execution | Bind active work to principal, session and connection before dispatch | T3 |
| Connection manager → target network | Reuse of a stored credential at a different destination | Approved destinations, separate credentials and restricted egress | T4 |
| Next browser user → prior session | Disclosure of SQL drafts, results and history | Session-scoped state, cache clearing and explicit legacy import | T5 |
| Operator → installation or backup | Lost keys, accidental grants or revived sessions | Verified backup, explicit assignment and session invalidation on restore | T6 |
| Privileged application user → audit store | Event removal, sensitive data exposure or unrecorded writes | Separate database privileges, structured events and durable intent | T7 |

A compromised host can read process memory and change local records. Database
superusers can alter stored evidence. These risks require host controls and, if
independent tamper evidence is needed, an external audit destination. SQL parsing
cannot contain side effects of every PostgreSQL function. Restrict target roles,
extensions, network access and resource budgets independently.

## Authentication and sessions

1. **Bootstrap.** With no administrator configured, expose only the minimal
   health response, login shell and setup status. A host operator creates the first
   named administrator through a local command with a protected prompt. No default
   password, remote signup or credentials in arguments. Serialize initialization
   in the database so concurrent attempts cannot create a second initial account.
2. **Login.** Use a maintained Argon2id implementation with per-account salts and
   reviewed, measured parameters. Store password hashes independently of the
   reversible target credentials. Rate-limit attempts by account and source.
   Return generic errors and record attempts without raw identifiers for unknown users.
3. **Session.** Issue an opaque random identifier, store only its digest server-side
   and rotate it on login and privilege changes. Use a host-only HttpOnly cookie
   with SameSite=Strict and Secure over HTTPS. Require HTTPS for shared use.
   Resolve the existing HTTP loopback onboarding path before enabling login.
   Never store session tokens in browser storage. Apply CSRF protection to login
   and state-changing requests, including query execution and cancellation.
4. **Revocation.** Enforce idle and absolute expiration on the server. Revoke
   sessions on logout, account disablement, recovery or password reset. Recheck
   grants per request. On revocation, stop new work, request cancellation of
   affected active tasks and discard pending responses. Do not promise rollback
   of an operation that may have committed.
5. **Recovery.** Prevent removal or disablement of the last active administrator
   transactionally. Require host-level access for emergency recovery, invalidate
   existing sessions and record the action. Account recovery must never replace
   the target encryption key.

## Permission matrix

Roles are additive only within their assigned scope. **Admin** manages identities
and grants across the instance. **Manager** maintains assigned connections.
**Reader** can query assigned connections. **Editor** includes Reader and may
request permitted DML. **Auditor** reads assigned audit events. Administration
alone grants no SQL or event access. Prohibit self-assignment of additional
privileges. Record grant changes with actor and subject.

The following rows cover the [current API](../api.md) under `/api/v1`.
A dash means denied. A scoped role has no rights outside its grant. The public
health check reports liveness only. Static login assets and the login exchange
are separate from authenticated data routes.

| Method | Path | Admin | Manager | Reader | Editor | Auditor |
|---|---|---|---|---|---|---|
| GET | `/health` | Public | Public | Public | Public | Public |
| GET | `/connections` | — | Assigned | Assigned | Assigned | — |
| POST | `/connections` | — | Create grant | — | — | — |
| GET | `/connections/{id}` | — | Assigned | Assigned | Assigned | — |
| PUT | `/connections/{id}` | — | Assigned | — | — | — |
| DELETE | `/connections/{id}` | — | Assigned | — | — | — |
| POST | `/connections/{id}/test` | — | Assigned | — | — | — |
| GET | `/connections/{id}/schemas` | — | — | Assigned | Assigned | — |
| GET | `/connections/{id}/schemas/{schema}/tables` | — | — | Assigned | Assigned | — |
| GET | `/connections/{id}/schemas/{schema}/tables/{table}/columns` | — | — | Assigned | Assigned | — |
| POST | `/connections/{id}/query` | — | — | SELECT | SELECT or allowed DML | — |
| DELETE | `/queries/{query_id}` | — | — | Own session | Own session | — |

| Proposed operation | Required authority |
|---|---|
| View own session and log out | Authenticated session owner |
| Provision or disable accounts, revoke sessions, assign roles and approve destinations | Admin with recent authentication |
| Read or export audit events | Auditor within explicit event scope, with access itself audited |
| Claim legacy inventory or recover the last administrator | Local host operator through an audited maintenance operation |

- Deny unclassified routes and actions by default. Return 401 for missing or
  expired sessions, 404 for missing or hidden objects and 403 for a prohibited
  action on a visible resource. List only authorized rows. Apply equivalent
  checks to implicit methods such as HEAD. Preflight must never return data.
- A create grant covers an approved destination set. Assign management of the
  new record atomically, without granting SQL access. Require fresh credentials
  on changes to host, port, database, username or TLS policy. Invalidate prior
  execution grants when the target changes. Require explicit approval before
  enabling writes. Never expose either form of a saved password.
- Evaluate permissions before decrypting a password or contacting the target.
  Restrict actual network destinations and exclude internal configuration services.
  Keep TLS verification as the default. A Reader requires a least-privilege
  PostgreSQL account and a read-only transaction. If no suitable credential is
  available, deny the operation. Use separate connections for distinct target roles.
  DML also requires a writable connection, PostgreSQL privileges and the existing
  statement policy.
- Reserve query IDs before spawning work. Check ownership on cancellation,
  including the originating session. Release only the matching registration
  on completion, cancellation or disconnect.
- In shared mode, keep SQL and results out of persistent browser storage.
  Scope caches by identity and session. On logout or expiry, clear drafts,
  results and cached metadata across tabs and ignore late responses.

## Audit contract

Record bootstrap and recovery, login outcomes, logout, expiry and revocation,
role changes, denied actions, connection lifecycle and tests, metadata access,
execution, cancellation and audit access. Include UTC time, event ID, request
correlation ID, known actor ID, action, scoped resource ID, decision and outcome.
Use operation classes instead of SQL. Never capture SQL text, result data,
passwords, ciphertext, keys, connection URLs, cookies, tokens or raw driver errors.

Write administrative changes and their events in one internal transaction.
Before an external write, durably record its intent. If this fails, deny the
write. Record completion separately. An uncertain commit or missing confirmation
must remain pending for reconciliation. Never automatically replay the statement.
If the audit store is unavailable, deny privileged actions, alert the operator
and preserve logout and emergency revocation. Test these failure modes.

Separate event insertion, scoped reading and retention privileges. The ordinary
application role cannot update or delete events. Use a separate migration role.
Define retention, protected export, disposal and backup access before rollout.

## Migration and recovery

1. Follow the [upgrade checklist](../upgrade-safety.md). Inventory the current
   Compose project, service, volume, database, image and key custody. Stop writes,
   verify a restorable database backup and secure the original key separately.
   Rehearse on a disposable copy first.
2. Add identity, grant, session and event tables without changing existing
   connection UUIDs, ciphertext, `RUSTDB_*` settings or volume mappings. Record
   migration state. Block data routes during incomplete or failed initialization.
3. Bootstrap locally. Existing connections begin unassigned. Let the host
   operator explicitly grant scoped access to named accounts and record each
   assignment. Never give the first browser visitor ownership. Require a
   separate named operator for normal SQL access.
4. Preserve `rustdb.workbench.v1` for the original local profile. Offer an
   explicit, operator-confirmed export or import before enabling shared use.
   Do not attribute old SQL history to a new account. Require removal of the
   legacy copy or an isolated clean browser profile before switching users.
5. Verify metadata, recorded grants and real read-only queries with the original
   key. A healthy endpoint alone cannot prove credential access. On a disposable
   restore, verify refusal with a different key and recovery with the original.
   Revoke pre-restore sessions before accepting traffic and recheck grants against
   revocations made after the backup.
6. If validation fails, stop the candidate and preserve evidence. Restore the
   tested pre-upgrade backup into separate storage with the original key and
   matching legacy image in single-operator isolation. Reconcile changes since
   the backup before resuming. Never assume an image downgrade undoes migrations.

## Delivery and acceptance

| Increment | Deliverable | Required evidence |
|---|---|---|
| 1.0 | Review this design | Resolve or assign every decision below. Keep the parent issue open. |
| 1.1 | Bootstrap, sessions, recovery and initial events | T1 and T5, including expiry and concurrent bootstrap |
| 1.2 | Scoped authorization and cancellation | T2–T4 against the HTTP API and real PostgreSQL roles |
| 1.3 | Durable audit and operational controls | T7 with injected storage and completion failures |
| 1.4 | Migration rehearsal and independent review | T1–T7 in CI plus installation, recovery and residual-risk review |

- **T1** — Verify anonymous denial, foreign-origin rejection, CSRF, throttling,
  session rotation and expiry, recovery, concurrent setup and last-admin protection.
- **T2** — Use two accounts and two connections. Exercise each matrix row through
  direct HTTP for allowed and denied scopes. Verify filtered lists, hidden IDs,
  revoked grants and read-only enforcement on writable targets.
- **T3** — Verify owner cancellation, cross-session denial, duplicate IDs and
  concurrent cleanup without duplicate execution.
- **T4** — Check forbidden destinations, credential replacement, TLS changes
  and grant invalidation. Denied operations must make no target connection.
- **T5** — Switch users in one browser profile with multiple tabs. Verify cache,
  late responses, drafts and legacy data remain isolated.
- **T6** — Extend the [upgrade rehearsal](../../scripts/check-upgrade.py) with
  authenticated candidate access, explicit grants, a second post-migration
  backup, restored events and revocation of prior sessions. Use a Manager for
  connection tests and a Reader for queries. Retain the original legacy checks.
- **T7** — Verify event completeness, scope, retention and redaction with
  synthetic markers. Check that a failed intent prevents a write and an unknown
  result produces no automatic retry.

## Decisions for human review

| Decision | Proposed owner | Deadline |
|---|---|---|
| Local accounts or OIDC, password parameters and loopback HTTP transition | Authentication maintainer | Before 1.1 |
| Idle and absolute lifetimes, throttling and recovery procedure | Authentication maintainer | Before 1.1 |
| Grant delegation, target policy and cancellation on revocation | API maintainer | Before 1.2 |
| Event retention, recovery reconciliation and unavailable audit storage | Operations and security reviewers | Before 1.3 |
| Remaining risks and permission to consider shared use | Independent security reviewer and maintainer | Before any shared deployment |

## Design references

OWASP guidance on [password storage](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html),
[sessions](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html),
[CSRF](https://cheatsheetseries.owasp.org/cheatsheets/Cross-Site_Request_Forgery_Prevention_Cheat_Sheet.html),
[authorization](https://cheatsheetseries.owasp.org/cheatsheets/Authorization_Cheat_Sheet.html)
and [logging](https://cheatsheetseries.owasp.org/cheatsheets/Logging_Cheat_Sheet.html).
