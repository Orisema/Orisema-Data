"""Exercise the legacy and candidate images against disposable PostgreSQL 17 servers."""

import argparse
import base64
from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
import pty
import select
import secrets
import subprocess
import time

POSTGRES = "docker.io/library/postgres:17"
DEMO = Path(__file__).resolve().parents[1] / "docs/demo.sql"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def new_key():
    return base64.b64encode(secrets.token_bytes(32)).decode()


def wait_for(probe, service):
    for _ in range(60):
        try:
            if probe():
                return
        except subprocess.CalledProcessError:
            pass
        time.sleep(1)
    raise RuntimeError(f"{service} did not become ready")


class Rehearsal:
    def __init__(self, engine):
        self.engine = engine
        self.network = "data-upgrade-" + secrets.token_hex(8)
        self.db_password = secrets.token_hex(24)
        self.reader_password = secrets.token_hex(24)
        self.key = new_key()
        self.secure = False
        self.csrf = ""
        self.passwords = {user: secrets.token_urlsafe(24) for user in ("admin", "operator")}

    def run(self, *args, data=None, env=None):
        # Pass secrets by environment or stdin. Never print SQL, dumps or responses.
        return subprocess.run(
            [self.engine, *args], input=data if data is not None else b"", env={**os.environ, **(env or {})},
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT if args[0] == "logs" else subprocess.PIPE,
            check=True, timeout=120,
        ).stdout

    @contextmanager
    def container(self, image, alias, **env):
        options = [item for name in env for item in ("-e", name)]
        command = []
        if alias == "workbench" and self.secure:
            command = ["sh", "-ec",
                       "openssl req -x509 -nodes -newkey rsa:2048 -days 1 -subj /CN=localhost "
                       "-addext subjectAltName=DNS:localhost -out /tmp/cert -keyout /tmp/key; "
                       "exec orisema-data-server"]
        cid = self.run(
            "create", "--pull=never", "--network", self.network, "--network-alias", alias,
            *options, image, *command, env=env,
        ).decode().strip()
        try:
            self.run("start", cid)
            yield cid
        finally:
            # PostgreSQL's anonymous data volume belongs only to this container.
            self.run("rm", "-f", "-v", cid)

    def sql(self, cid, sql):
        return self.run(
            "exec", "-i", cid, "psql", "-XAt", "-v", "ON_ERROR_STOP=1",
            "-U", "rustdb", "-d", "rustdb", data=sql.encode(),
        )

    def database(self, stack, alias):
        cid = stack.enter_context(self.container(
            POSTGRES, alias, POSTGRES_USER="rustdb", POSTGRES_DB="rustdb",
            POSTGRES_PASSWORD=self.db_password,
        ))
        # The temporary init server only listens on a Unix socket.
        wait_for(lambda: self.run(
            "exec", cid, "pg_isready", "-q", "-h", "127.0.0.1", "-U", "rustdb"
        ) == b"", alias)
        return cid

    def initialize(self, cid, user):
        # Drive the actual protected terminal prompts without a CI credential bypass.
        master, slave = pty.openpty()
        command = "init" if user == "admin" else "init-all"
        try:
            with subprocess.Popen([self.engine, "exec", "-it", cid, "orisema-data-server",
                                   user, command], stdin=slave, stdout=slave, stderr=slave) as proc:
                try:
                    for prompt, value in [(b"username: ", user), (b"Password: ", self.passwords[user]),
                                          (b"Confirm password: ", self.passwords[user])]:
                        output = b""
                        while prompt not in output:
                            require(select.select([master], [], [], 30)[0], "CLI prompt timeout")
                            output += os.read(master, 4096)
                        require(self.passwords[user].encode() not in output, "Password echoed")
                        time.sleep(0.1)
                        os.write(master, value.encode() + b"\n")
                    require(proc.wait(timeout=60) == 0, "Account initialization failed")
                finally:
                    if proc.poll() is None:
                        proc.kill()
        finally:
            os.close(master)
            os.close(slave)

    def login(self, cid, user, password, status=200):
        self.csrf = self.api(cid, "auth/csrf")["csrf"]
        result = self.api(cid, "auth/login", "POST", {"username": user, "password": password}, status)
        if status == 200:
            require(result["csrf"] != self.csrf and result["admin"] == (user == "admin"),
                    "Unexpected session")
            self.csrf = result["csrf"]

    def api(self, cid, path, method="GET", body=None, status=200, origin="https://localhost:8080"):

        payload = json.dumps(body).encode() if body is not None else None
        options = ["-H", "Content-Type: application/json", "--data-binary", "@-"] if payload else []
        if self.secure:
            options = ["--cacert", "/tmp/cert", "-b", "/tmp/jar", "-c", "/tmp/jar", "-K", "-"]
            config = []
            if method != "GET":
                if origin:
                    config.append("header = " + json.dumps("Origin: " + origin))
                config.append("header = " + json.dumps("X-CSRF-Token: " + self.csrf))
            if payload:
                config.extend(['header = "Content-Type: application/json"',
                               "data-binary = " + json.dumps(payload.decode())])
            payload = ("\n".join(config) + "\n").encode()
        response = self.run(
            "exec", "-i", cid, "curl", "-sS", "--max-time", "10", "-X", method,
            *options, "-w", "\\n%{http_code}", self.url + "/api/v1/" + path,
            data=payload,
        )
        raw, _, code = response.rpartition(b"\n")
        require(code == str(status).encode(), f"{method} {path}: unexpected HTTP status {code!r}")
        require(self.reader_password.encode() not in raw and b'encrypted_password' not in raw,
                "Credential exposed in an API response")
        return json.loads(raw) if raw else None

    @contextmanager
    def server(self, image, host, key):
        self.secure = image == self.candidate
        self.csrf = ""
        self.url = "https://localhost:8080" if self.secure else "http://127.0.0.1:8080"
        with self.container(
            image, "workbench", RUSTDB_TLS_CERT_FILE="/tmp/cert", RUSTDB_TLS_KEY_FILE="/tmp/key",
            RUSTDB_DATABASE_URL=f"postgresql://rustdb:{self.db_password}@{host}:5432/rustdb",
            RUSTDB_ENCRYPTION_KEY=key,
        ) as cid:
            wait_for(lambda: self.api(cid, "health") == {"status": "ok"}, "API")
            tls = ["--cacert", "/tmp/cert"] if self.secure else []
            page = self.run("exec", cid, "curl", "-fsS", *tls, self.url + "/")
            require(b'id="root"' in page, "Missing frontend")
            yield cid
            logs = self.run("logs", cid)
            for value in (key, self.db_password, self.reader_password, *self.passwords.values()):
                require(value.encode() not in logs, "Credential exposed in application logs")

    def snapshot(self, db):
        values = self.sql(db, "SELECT id, encrypted_password FROM connections ORDER BY id")
        require(self.sql(db, """
            SELECT count(*), count(DISTINCT encrypted_password)
            FROM connections WHERE encrypted_password LIKE 'v1:%'
        """) == b"2|2\n", "Expected two distinct encrypted passwords")
        require(self.reader_password.encode() not in values, "Plaintext password in storage")
        return values

    def seed(self, app):
        require(self.api(app, "connections") == [], "Expected an empty installation")
        for name in ("Inventory", "Reports"):
            self.api(app, "connections", "POST", {
                "name": name, "database_type": "postgresql", "host": "target",
                "port": 5432, "database_name": "rustdb", "username": "reader",
                "password": self.reader_password, "read_only": True, "ssl_mode": "disable",
            }, 201)
        rows = self.connections(app)
        require(len(rows) == 2 and len({r["id"] for r in rows}) == 2, "Missing connections")
        return rows

    def connections(self, app):
        return sorted(self.api(app, "connections"), key=lambda row: row["id"])

    def verify(self, app, expected, wrong_key=False):
        require(self.connections(app) == expected, "Connection metadata changed")
        for row in expected:
            require(row["read_only"] and row["has_password"], "Unexpected connection settings")
            path = "connections/" + row["id"]
            if wrong_key:
                error = self.api(app, path + "/test", "POST", status=500)
                require(error["error"]["code"] == "internal_error", "Unexpected key error")
                continue
            require(self.api(app, path + "/test", "POST") == {"status": "ok"}, "Test failed")
            result = self.api(app, path + "/query", "POST", {
                "sql": "SELECT current_user, count(*)::int FROM produtos"
            })
            require(result["rows"] == [["reader", 4]], "Unexpected target result")
            error = self.api(app, path + "/query", "POST", {
                "sql": "INSERT INTO produtos (descricao) VALUES ('blocked')"
            }, 422)
            require(error["error"]["code"] == "query_rejected", "Write was not rejected")

    def exercise(self, legacy, candidate):
        self.candidate = candidate
        legacy_id = self.run("image", "inspect", "--format", "{{.Id}}", legacy)
        candidate_id = self.run("image", "inspect", "--format", "{{.Id}}", candidate)
        require(legacy_id != candidate_id, "Legacy and candidate image IDs must differ")
        with ExitStack() as stack:
            self.run("network", "create", "--internal", self.network)
            stack.callback(self.run, "network", "rm", self.network)
            original = self.database(stack, "original")
            restored = self.database(stack, "restored")
            target = self.database(stack, "target")
            self.sql(target, DEMO.read_text(encoding="utf-8") + f"""
                CREATE ROLE reader LOGIN PASSWORD '{self.reader_password}';
                GRANT SELECT ON produtos, produtos_ativos TO reader;
            """)
            with self.server(legacy, "original", self.key) as app:
                rows = self.seed(app)
                self.verify(app, rows)
                baseline = self.snapshot(original)
            print("Legacy connections verified", flush=True)

            migrations = "SELECT version, checksum, success FROM _sqlx_migrations ORDER BY version"
            history = self.sql(original, migrations)
            require(history, "Missing migration history")
            dump = self.run("exec", original, "pg_dump", "-Fc", "-U", "rustdb", "rustdb")
            self.run("exec", "-i", restored, "pg_restore", "--exit-on-error",
                     "--single-transaction", "-U", "rustdb", "-d", "rustdb", data=dump)
            require(self.sql(restored, migrations) == history, "Restore changed migration history")
            require(self.snapshot(restored) == baseline, "Restore changed credentials")

            for label, image, host, db, wrong in [
                ("Legacy recovery", legacy, "restored", restored, False),
                ("In-place upgrade", candidate, "original", original, False),
                ("Wrong key rejection", candidate, "restored", restored, True),
                ("Candidate recovery", candidate, "restored", restored, False),
            ]:
                with self.server(image, host, new_key() if wrong else self.key) as app:
                    if image == candidate:
                        self.api(app, "connections", status=401)
                        if not self.api(app, "auth/setup")["ready"]:
                            pending = self.sql(db, """
                                SELECT initialized_at IS NULL
                                    AND NOT EXISTS (SELECT FROM local_accounts)
                                    AND NOT EXISTS (SELECT FROM local_security_events)
                                FROM installation_state WHERE singleton
                            """)
                            require(pending == b"t\n", "Expected pending administrator setup")
                            for user in self.passwords:
                                self.initialize(app, user)
                        else:
                            require(label == "Candidate recovery", "Unexpected existing accounts")
                        self.login(app, "admin", self.passwords["admin"])
                        self.api(app, "connections", status=403)
                        self.api(app, "auth/logout", "POST", status=204)
                        self.api(app, "auth/session", status=401)
                        self.login(app, "operator", self.passwords["operator"])
                        for origin in ("", "null", "https://other.invalid"):
                            self.api(app, "auth/logout", "POST", status=403, origin=origin)
                        current, self.csrf = self.csrf, "bad"
                        self.api(app, "auth/logout", "POST", status=403)
                        self.csrf = current
                    self.verify(app, rows, wrong)
                    if image == candidate:
                        self.api(app, "auth/logout", "POST", status=204)
                        self.api(app, "connections", status=401)
                require(self.snapshot(db) == baseline, f"{label}: credentials changed")
                print(f"{label} passed", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", choices=["docker", "podman"], default="docker")
    parser.add_argument("legacy")
    parser.add_argument("candidate")
    args = parser.parse_args()
    Rehearsal(args.engine).exercise(args.legacy, args.candidate)
