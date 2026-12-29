# Local administrator bootstrap (Phase 1.1-A)

**This command creates an account only. The HTTP API still has no login or
authorization.** Keep the application on a trusted single-operator workstation.
The account has no assigned target connections. There is no browser signup,
password reset or recovery command in this increment.

## Before starting

Verify the internal PostgreSQL database, backup and original encryption key
using [upgrade safety](upgrade-safety.md). Use a trusted working directory and
check which configuration is active. The command reads `RUSTDB_DATABASE_URL`
from the process environment or local dotenv configuration and applies pending
migrations to that database. Never point it at a target database.

Use a private interactive terminal without input recording. With the current
Compose image and the internal database running, choose one command:

```sh
docker compose exec rustdb orisema-data-server admin init
# Or with Podman
podman compose exec rustdb orisema-data-server admin init
```

For a native installation, run `orisema-data-server admin init` with the same
internal configuration. The command exits without starting a web listener.
Do not pass a username or password as arguments, redirect input or put the
administrator password in the environment.

1. Enter a named account of 3–32 lowercase ASCII letters, digits, dots,
   underscores or hyphens, beginning with a letter.
2. Enter a unique passphrase twice at the hidden prompts. Use a password manager.
   The command accepts 15–128 Unicode characters after NFC normalization and
   preserves spaces. It rejects the account name, repeated characters and a
   [small offline list](../crates/rustdb-server/src/common-passwords.txt) of
   predictable values. This list is not a comprehensive breach corpus.
3. Expect exit status 0 and a confirmation. Store the password securely.
   Repeating initialization cannot replace the account, even if disabled.

## Verification and failure handling

Migration 0003 adds local accounts, installation state and security events.
It grants no target access and does not modify saved connections. The server
also applies this migration at startup without creating an administrator.
The CLI stores an Argon2id PHC record with an independent random salt, 64 MiB,
three iterations and one lane. The existing target encryption key is unrelated.

The account, initialization timestamp and `admin.initialized` event commit
together. A failed transaction leaves bootstrap pending. An interrupted client
may miss a successful commit. Before retrying, inspect only non-secret fields
on the internal database as the trusted operator:

```sql
SELECT initialized_at FROM installation_state WHERE singleton;
SELECT id, username, enabled FROM local_accounts WHERE is_admin;
SELECT occurred_at, account_id FROM local_security_events
WHERE action = 'admin.initialized';
```

If the installation is pending with no accounts or events, resolve the error
and retry interactively. If state is inconsistent, the password is lost or the
administrator is disabled, stop and consult the maintainer. Do not clear the
marker, delete accounts, regenerate the encryption key or remove a volume.
Keep a tested backup. Session enforcement and recovery require later Phase 1
work and review before shared use.
