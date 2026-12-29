# Upgrade safety and compatibility

Orisema Data v0.2 continues RustDB. This is a **local, single-operator** application with HTTPS login and no general RBAC or audit trail. Never expose it to the Internet.

## Current compatibility contract

| Surface | Current value | Policy |
| --- | --- | --- |
| Rust package names | `orisema-data-core`, `orisema-data-server` | Renamed |
| Server binary | `orisema-data-server` | Renamed |
| Source directories | `crates/rustdb-core`, `crates/rustdb-server` | Retained |
| Environment variables | `RUSTDB_*` | Retained and required |
| Compose application service | `rustdb` | Retained |
| Compose image | `localhost/rustdb:0.2` | Retained |
| PostgreSQL volume | `rustdb-data` | **Do not rename or delete** |
| PostgreSQL defaults | `rustdb` user/database | Retained |

## Upgrade procedure

1. **Back up the internal PostgreSQL database** using your established PostgreSQL backup procedure, and verify the backup is restorable. Preserve the `RUSTDB_ENCRYPTION_KEY` separately in a secure location: existing encrypted connection passwords require the original key.
2. Record the current Compose project name, volume name, `.env` values and image tag before changing anything.
3. Keep the existing `.env`, Compose service names, database names and volume mapping. Do not regenerate the encryption key and do not run `docker compose down -v` or `podman compose down -v`.
4. Follow [local access](local-access.md) to provision TLS and update the origin without replacing the existing key. Build and test the new image in a disposable environment **before** updating an existing installation. Run `docker compose config` or `podman compose config` to inspect the effective configuration without sharing its secrets.
5. Apply the update only after validating the backup and the expected volume mapping. Initialize missing accounts locally. Check the HTTPS health endpoint and confirm existing saved connections still decrypt.
6. If validation fails, stop and restore using the tested backup and the original encryption key. **Do not assume that downgrading the image will reverse database migrations.**

## Deferred migrations

Renaming source directories is an internal refactor, but must also update Cargo workspace members and local dependency paths. Changing Compose service, image, volume or environment-variable names requires a separate migration plan with explicit compatibility tests. Do not conflate code rebranding with persisted-state migration.

See [rebranding.md](rebranding.md) and [architecture.md](architecture.md).

## Automated upgrade rehearsal

The container job runs this test on pull requests and pushes to `main`. It builds
the candidate first, then checks out the pre-rename RustDB server at
`82fae3532482214f5d116547c67aac657600d251`. Keep this reference fixed when
updating the candidate. The legacy database has migrations 0001 and 0002. The candidate adds
[local administrator storage](admin-init.md) in migration 0003 and the explicit inventory assignment in 0004. The rehearsal initializes synthetic accounts via a pseudo-terminal and verifies encrypted connections over authenticated HTTPS.

To reproduce from the repository root on Linux, use Python 3.9+, Git and Docker
or Podman. Start with a clean checkout. Choose unused local image tags.
The following example uses Bash and creates a temporary checkout outside the
candidate build context.

```bash
(
  set -eu
  engine=docker  # or podman
  legacy=$(mktemp -d)
  git clone https://github.com/Orisema/Orisema-Data.git "$legacy"
  git -C "$legacy" checkout --detach 82fae3532482214f5d116547c67aac657600d251
  "$engine" build -t localhost/rustdb:rehearsal "$legacy"
  "$engine" build -t localhost/orisema-data:rehearsal .
  "$engine" pull docker.io/library/postgres:17
  python3 scripts/check-upgrade.py --engine "$engine" \
    localhost/rustdb:rehearsal localhost/orisema-data:rehearsal
  echo "Temporary checkout: $legacy"
)
```

The script creates an internal network and three PostgreSQL servers with separate
anonymous volumes. It publishes no ports and takes no database URLs, backups or
keys from the operator. It uses synthetic credentials and the four products from
`docs/demo.sql`. The custom-format dump travels in memory from `pg_dump` to
`pg_restore` in a single restore transaction. No dump is uploaded.

The legacy server creates two read-only connections and reopens them on the
restored copy. The candidate then opens the original storage. A different key
must fail on the restored copy even if health is green. With the original key,
both connections must work again without re-entering passwords. The test checks
public metadata, UUIDs, stored ciphertext, restored migration history, target queries
and rejected writes. It also checks application logs for the generated secrets.

The script removes its containers, anonymous volumes and network on normal exit
and handled errors. Remove the temporary checkout and test image tags after use.
After a forced interruption, inspect the specific test network and its containers
before removing them. Never run a global prune or delete an installation volume.

This tests the pinned server pair directly. Before a release, separately verify
the actual Compose project name, volume mapping, protected key backup and restore
procedure for the installation being upgraded.
