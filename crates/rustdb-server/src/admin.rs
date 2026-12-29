//! Local installation bootstrap. No HTTP handler calls this module.
use argon2::{Algorithm, Argon2, Params, PasswordHasher, Version, password_hash::SaltString};
use rand_core::{OsRng, RngCore};
use sqlx::{ConnectOptions, PgPool, postgres::PgPoolOptions};
use std::io::{self, IsTerminal, Write};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum InitError {
    #[error("Use an interactive terminal for admin init")]
    Terminal,
    #[error(
        "Use 3-32 lowercase ASCII letters, digits, dots, underscores or hyphens, starting with a letter"
    )]
    Username,
    #[error("Choose a less predictable password with 15-128 characters")]
    Password,
    #[error("Passwords do not match")]
    Mismatch,
    #[error("Administrator initialization already completed or accounts exist")]
    AlreadyInitialized,
    #[error("Cannot initialize administrator. Check the internal database and installation state")]
    Database,
    #[error("Password processing failed")]
    Hash,
}

impl From<sqlx::Error> for InitError {
    fn from(_: sqlx::Error) -> Self {
        Self::Database
    }
}

fn valid_name(name: &str) -> bool {
    (3..=32).contains(&name.len())
        && name.as_bytes()[0].is_ascii_lowercase()
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c))
}

fn password_hash(name: &str, password: &str, confirmation: &str) -> Result<String, InitError> {
    let normalized = Zeroizing::new(password.nfc().collect::<String>());
    if !normalized.chars().eq(confirmation.nfc()) {
        return Err(InitError::Mismatch);
    }
    let lower = Zeroizing::new(normalized.trim().to_lowercase());
    if !(15..=128).contains(&normalized.chars().count())
        || lower.is_empty()
        || lower.as_str() == name
        || lower.chars().all(|c| lower.starts_with(c))
        || include_str!("common-passwords.txt")
            .lines()
            .any(|s| s == lower.as_str())
    {
        return Err(InitError::Password);
    }
    let params = Params::new(64 * 1024, 3, 1, None).map_err(|_| InitError::Hash)?;
    let mut bytes = [0u8; 16];
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| InitError::Hash)?;
    let salt = SaltString::encode_b64(&bytes).map_err(|_| InitError::Hash)?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(normalized.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|_| InitError::Hash)
}

async fn initialize(pool: &PgPool, name: &str, phc: &str) -> Result<(), InitError> {
    let mut tx = pool.begin().await?;
    // Conditional UPDATE serializes competing initializers at READ COMMITTED.
    // A missing sentinel must never reopen bootstrap.
    let changed = sqlx::query(
        "UPDATE installation_state SET initialized_at = now()
         WHERE singleton AND initialized_at IS NULL AND NOT EXISTS (SELECT 1 FROM local_accounts)",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(InitError::AlreadyInitialized);
    }
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO local_accounts (id, username, password_phc, is_admin)
                 VALUES ($1, $2, $3, true)",
    )
    .bind(id)
    .bind(name)
    .bind(phc)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO local_security_events (id, action, account_id)
                 VALUES ($1, 'admin.initialized', $2)",
    )
    .bind(Uuid::new_v4())
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

fn prompt() -> Result<(String, Zeroizing<String>), InitError> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err(InitError::Terminal);
    }
    eprint!("Administrator username: ");
    io::stderr().flush().map_err(|_| InitError::Terminal)?;
    let mut input = String::new();
    io::stdin()
        .read_line(&mut input)
        .map_err(|_| InitError::Terminal)?;
    let name = input.trim_end_matches(['\r', '\n']);
    if !valid_name(name) {
        return Err(InitError::Username);
    }
    let read = |label: &str| {
        rpassword::prompt_password(label)
            .map(Zeroizing::new)
            .map_err(|_| InitError::Terminal)
    };
    let password = read("Password: ")?;
    let confirmation = read("Confirm password: ")?;
    let hash = password_hash(name, &password, &confirmation)?;
    Ok((name.to_owned(), Zeroizing::new(hash)))
}

pub async fn init() -> Result<(), InitError> {
    let url = std::env::var("RUSTDB_DATABASE_URL").map_err(|_| InitError::Database)?;
    let options = url
        .parse::<sqlx::postgres::PgConnectOptions>()?
        .disable_statement_logging();
    // Do not hold a database connection while waiting for input or hashing.
    let (name, phc) = tokio::task::spawn_blocking(prompt)
        .await
        .map_err(|_| InitError::Hash)??;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    sqlx::migrate!("../../migrations")
        .run(&pool)
        .await
        .map_err(|_| InitError::Database)?;
    initialize(&pool, &name, &phc).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use argon2::{PasswordHash, PasswordVerifier};

    #[test]
    fn rejects_invalid_input_before_hashing() {
        assert!(valid_name("local.admin-2"));
        for name in ["", "ab", "Admin", "123", "a b", &"a".repeat(33)] {
            assert!(!valid_name(name));
        }
        for value in [
            "short",
            "passwordpassword",
            "123456789012345",
            &"é".repeat(15),
            &"xy".repeat(65),
        ] {
            assert!(matches!(
                password_hash("admin", value, value),
                Err(InitError::Password)
            ));
        }
        assert!(matches!(
            password_hash("admin", "example passphrase", "different"),
            Err(InitError::Mismatch)
        ));
    }

    #[test]
    fn salted_phc_round_trip_preserves_spaces_and_normalizes_unicode() {
        let value = " café with two spaces ";
        let first = password_hash("admin", value, " cafe\u{301} with two spaces ").unwrap();
        let second = password_hash("admin", value, value).unwrap();
        let parsed = PasswordHash::new(&first).unwrap();
        assert_ne!(parsed.salt, PasswordHash::new(&second).unwrap().salt);
        assert!(first.starts_with("$argon2id$v=19$m=65536,t=3,p=1$"));
        assert!(
            Argon2::default()
                .verify_password(value.as_bytes(), &parsed)
                .is_ok()
        );
        assert!(
            Argon2::default()
                .verify_password(value.trim().as_bytes(), &parsed)
                .is_err()
        );
    }

    #[tokio::test]
    #[ignore = "Requires RUSTDB_TEST_DATABASE_URL pointing to disposable PostgreSQL"]
    async fn bootstrap_is_atomic_and_single_use() -> Result<(), Box<dyn std::error::Error>> {
        let url = std::env::var("RUSTDB_TEST_DATABASE_URL")?;
        let schema = format!("bootstrap_{}", Uuid::new_v4().simple());
        let root = PgPool::connect(&url).await?;
        sqlx::query(&format!("CREATE SCHEMA {schema}"))
            .execute(&root)
            .await?;
        let opts = url
            .parse::<sqlx::postgres::PgConnectOptions>()?
            .options([("search_path", schema.as_str())]);
        let pool = PgPool::connect_with(opts).await?;
        sqlx::migrate!("../../migrations").run(&pool).await?;
        let phc = password_hash("admin", "A unique test phrase", "A unique test phrase")?;

        // Fail the last INSERT. Neither account nor marker may survive.
        sqlx::query("ALTER TABLE local_security_events ADD CONSTRAINT fail_event CHECK (false)")
            .execute(&pool)
            .await?;
        assert!(matches!(
            initialize(&pool, "first", &phc).await,
            Err(InitError::Database)
        ));
        assert!(sqlx::query_scalar::<_,bool>(
            "SELECT initialized_at IS NULL AND NOT EXISTS (SELECT FROM local_accounts) FROM installation_state"
        ).fetch_one(&pool).await?);
        sqlx::query("ALTER TABLE local_security_events DROP CONSTRAINT fail_event")
            .execute(&pool)
            .await?;

        let pair = tokio::join!(
            initialize(&pool, "first", &phc),
            initialize(&pool, "second", &phc)
        );
        assert!(matches!(
            pair,
            (Ok(()), Err(InitError::AlreadyInitialized))
                | (Err(InitError::AlreadyInitialized), Ok(()))
        ));
        let verified: bool = sqlx::query_scalar(
            "SELECT initialized_at IS NOT NULL
             AND (SELECT count(*) FROM local_accounts) = 1
             AND (SELECT count(*) FROM local_security_events) = 1
             AND EXISTS (SELECT FROM local_accounts a JOIN local_security_events e ON e.account_id=a.id
                WHERE a.is_admin AND a.enabled AND a.password_phc=$1 AND e.action='admin.initialized')
             FROM installation_state"
        ).bind(&phc).fetch_one(&pool).await?;
        assert!(verified);
        sqlx::query("UPDATE local_accounts SET enabled=false")
            .execute(&pool)
            .await?;
        assert!(matches!(
            initialize(&pool, "third", &phc).await,
            Err(InitError::AlreadyInitialized)
        ));
        pool.close().await;
        sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
            .execute(&root)
            .await?;
        Ok(())
    }
}
