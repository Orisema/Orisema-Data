# Security policy

Orisema Data v0.2 is an experimental, single-operator local application. It is **not
production-ready** and has no HTTP authentication, RBAC or general audit trail.
[Local bootstrap](docs/admin-init.md) stores the first administrator and one event.
It does not restrict HTTP access. Protect internal database access and backups,
which now also contain password hashes.

## Reporting vulnerabilities

Keep vulnerability details, credentials and reproductions out of public issues,
pull requests and discussions. On the [GitHub repository](https://github.com/Orisema/Orisema-Data),
use **Security → Report a vulnerability** only if private reporting is available.
Otherwise, ask a maintainer for a private contact without disclosing the issue.
Wait for a confirmed private channel before sending any technical details.

Include the affected version, impact and a minimal reproduction using synthetic data.
No security email address or response SLA has been established.

## Deployment boundary

- Bind to loopback. Never expose Orisema Data directly to the Internet. CORS and Host/Origin
  validation are defense in depth, not authentication. Any local process able to reach
  this service can operate its saved connections.
- Do not use privileged accounts or connect to production databases in this MVP.
  A user of Orisema Data can choose target hosts and ports: access to Orisema Data is access to
  the server's network. Use firewall/egress restrictions and a trusted workstation.
- Never expose a database to the Internet to make Orisema Data work. The Agent is not implemented.
- Use a dedicated PostgreSQL account with only SELECT permissions for read-only connections.
  Do not grant superuser, filesystem/program execution or powerful extension functions.
- TLS `verify_full` is the default for targets. TLS `disable` is an explicit local-only
  opt-out. Use trusted OS CA certificates; custom per-connection certificates are not supported.
- Keep the internal database separate from queried databases. Restrict access to both it
  and the encryption key. Back up them separately and securely. Losing the key loses
  credential access. Changing it does not rotate ciphertext; re-enter saved passwords.

## Implemented controls and limitations

Passwords use AES-256-GCM with a fresh 96-bit nonce and connection UUID as authenticated
associated data. API DTOs never return plaintext or ciphertext. Connection metadata
(host, database, username) is not encrypted. Secrets can exist in process memory and
container environment; this does not defend against a compromised host.

The SQL allowlist uses `sqlparser`, accepts one statement, rejects transaction/session
control, DDL and COPY, and only allows SELECT in read-only mode. PostgreSQL `READ ONLY`
transactions enforce ordinary write restrictions. These are **not a sandbox for SQL
functions**, extensions, external side effects, expensive queries or privileged accounts.
See [PostgreSQL's transaction semantics](https://www.postgresql.org/docs/current/sql-set-transaction.html).
Write-enabled connections allow INSERT/UPDATE/DELETE, including without WHERE. There
are no fine-grained policies or user confirmation for individual SQL writes yet.

Dedicated target connections, client deadlines, server statement timeouts, row limits,
an 8 MiB estimated result budget (including cell overhead and JSON escaping) and 16 concurrent HTTP handlers reduce accidental
resource consumption. The driver must receive an individual row before measuring it;
one huge PostgreSQL field can still allocate significant memory. Row limits do not cap
database CPU, scan cost or affected rows. Set PostgreSQL resource and role limits too.
Timeout/disconnect near COMMIT may leave a write outcome unknown; never blindly retry.

SQL text, credentials, connection URLs, driver error details and row values are omitted
from application logs. Avoid verbose third-party tracing in deployments. SQL errors
are intentionally sanitized; inspect the target database securely for detailed diagnosis.
Query tabs, execution history and saved queries are persisted unencrypted in the
browser's local storage. Do not put passwords, access tokens or sensitive production
data in SQL text on a shared workstation. Clearing site data removes this client-side
history. This convenience history is not a tamper-resistant audit log.
