mod admin;
mod api;
mod auth;
mod config;
mod crypto;
mod error;
mod http;
mod models;
mod policy;
mod postgres;
mod repository;
mod service;
#[cfg(test)]
mod tests;
use sqlx::ConnectOptions;
use std::{sync::Arc, time::Duration};

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();
    let mut args = std::env::args_os().skip(1);
    if let Some(command) = args.next() {
        if command == "passwd" && args.next().is_none() {
            if let Err(error) = admin::change().await {
                eprintln!("{error}");
                std::process::exit(1);
            }
            return;
        }
        let operator = command == "operator";
        if (!operator && command != "admin")
            || args.next().as_deref()
                != Some(std::ffi::OsStr::new(if operator {
                    "init-all"
                } else {
                    "init"
                }))
            || args.next().is_some()
        {
            eprintln!("Usage: orisema-data-server [admin init | operator init-all | passwd]");
            std::process::exit(2);
        }
        if let Err(error) = admin::init(operator).await {
            eprintln!("{error}");
            std::process::exit(1);
        }
        println!("Local account initialized.");
        return;
    }
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    if run().await.is_err() {
        tracing::error!("Startup failed; check configuration and internal database availability");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = config::Config::from_env()?;
    let credentials = crypto::Credentials::new(&config.encryption_key)?;
    let options = config
        .database_url
        .parse::<sqlx::postgres::PgConnectOptions>()?
        .disable_statement_logging();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(config.connect_timeout))
        .connect_with(options)
        .await?;
    sqlx::migrate!("../../migrations").run(&pool).await?;
    let service = Arc::new(service::Service {
        repository: repository::Repository(pool, None),
        credentials,
        driver: Arc::new(postgres::PostgresDriver {
            connect_timeout: Duration::from_secs(config.connect_timeout),
            query_timeout: Duration::from_secs(config.query_timeout),
        }),
        active_queries: service::ActiveQueries::default(),
    });
    let browser_policy = Arc::new(http::BrowserPolicy::new(
        &config.cors_origin,
        config.bind.port(),
    )?);
    let protected = auth::router(service, config.max_rows).await?;
    let app = axum::Router::new()
        .nest("/api/v1", protected)
        .fallback_service(tower_http::services::ServeDir::new(
            std::env::var("RUSTDB_STATIC_DIR").unwrap_or_else(|_| "frontend/dist".into()),
        ))
        .layer(tower::limit::ConcurrencyLimitLayer::new(16))
        .layer(axum::middleware::from_fn_with_state(
            browser_policy,
            http::protect,
        ));
    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(
        std::env::var("RUSTDB_TLS_CERT_FILE")?,
        std::env::var("RUSTDB_TLS_KEY_FILE")?,
    )
    .await?;
    let handle = axum_server::Handle::new();
    let shutdown = handle.clone();
    tokio::spawn(async move {
        tokio::signal::ctrl_c().await.ok();
        shutdown.graceful_shutdown(Some(Duration::from_secs(30)));
    });
    axum_server::bind_rustls(config.bind, tls)
        .handle(handle)
        .serve(app.into_make_service())
        .await?;
    Ok(())
}
