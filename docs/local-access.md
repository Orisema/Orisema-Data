# Local access (1.1-B)

Run one server on a trusted workstation. Keep the published port on loopback.
For upgrades, preserve the existing database and encryption key. Set
`RUSTDB_CORS_ORIGIN=https://localhost:8080` in the existing environment.
Use the built frontend on that origin. The old HTTP development origin cannot log in.

Run `sh scripts/init-tls.sh` from the repository root or provision a certificate
for localhost and matching PEM key in a private .tls directory. The helper creates
a 30-day self-signed certificate and refuses to overwrite an existing directory.
Keep the directory mode 0700. The individual files are readable by the non-root
container through read-only mounts. Never copy the key to shared storage.
For native startup set RUSTDB_TLS_CERT_FILE and RUSTDB_TLS_KEY_FILE as in .env.example.
Verify the SHA-256 fingerprint locally and trust only the certificate in a dedicated
browser profile, or use a certificate from an already trusted local CA. Never bypass
certificate errors. Renew before expiry and recreate the container after replacement.

```sh
curl --fail --cacert .tls/cert.pem https://localhost:8080/api/v1/health
```

![Local login screen](login.png)

Run [admin init](admin-init.md) once. The administrator cannot use target databases.
To grant one separate account control of **all existing and future connections**,
run `podman compose exec rustdb orisema-data-server operator init-all` in a private
terminal. Use separate credentials. If that scope is inappropriate, leave the
operator unassigned. Per-connection grants and shared use are outside this increment.

Use `podman compose exec rustdb orisema-data-server passwd` to change a known
password. Enter username, new password twice, then current password. A successful
change invalidates the previous credentials and sessions on their next check.
Old passwords on the expanded offline blocklist require this step before login.
The list is limited. Forgotten-password recovery is still pending.

[API contract](api.md). Sessions and attempt counters live in one process.
Restart clears both. Login replaces the browser session, using a new random
32-byte identifier. The store indexes sessions by digest. Cookies use Secure,
HttpOnly, SameSite=Strict and Path=/ without Domain. Sessions expire after
15 minutes idle or 8 hours total. Log out before switching profiles.
Five failures in 15 minutes trigger a 30-second delay, doubling up to 15 minutes.
The penalty stays at that cap until successful login or 15 quiet minutes after the last delay ends.
The whole workstation shares 30 attempts per five minutes and two Argon2 slots.
Logout and expiration interrupt pending requests. Inventory changes recheck the
session and lock the account and grant inside the transaction before commit.
Logout and session replacement reject new inventory commits and wait for commits
that passed the final authorization check, even if the requesting client disconnects.
The wait is scoped to one session. Expiration denies new authorizations but cannot
reverse an already authorized commit. A target operation may also have completed.
Check the outcome of interrupted writes before retrying.

The HTTPS origin does not import the old HTTP browser storage. SQL history,
tabs and saved queries remain in the local browser profile after logout.
Do not share the profile. Full browser storage isolation is pending.

Design references include OWASP guidance on [sessions](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html)
and [CSRF](https://cheatsheetseries.owasp.org/cheatsheets/Cross-Site_Request_Forgery_Prevention_Cheat_Sheet.html).
