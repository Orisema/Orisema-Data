use crate::{
    crypto::Credentials,
    error::AppError,
    models::{ConnectionInput, ConnectionView},
    repository::Repository,
};
use orisema_data_core::driver::{
    ConnectionConfig, DatabaseDriver, DriverError, QueryResult, SslMode,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::task::AbortHandle;
use uuid::Uuid;

#[derive(Clone)]
pub struct Service {
    pub repository: Repository,
    pub credentials: Credentials,
    pub driver: Arc<dyn DatabaseDriver>,
    pub active_queries: ActiveQueries,
}

#[derive(Clone, Default)]
pub struct ActiveQueries(Arc<Mutex<Registry>>);
#[derive(Default)]
struct Registry {
    closed: bool,
    tasks: HashMap<Uuid, AbortHandle>,
}

impl Service {
    pub async fn execute_query(
        &self,
        query_id: Uuid,
        connection_id: Uuid,
        sql: String,
        max_rows: usize,
    ) -> Result<QueryResult, AppError> {
        let target = self.target(connection_id).await?;
        let driver = Arc::clone(&self.driver);
        let task = {
            let mut registry = self
                .active_queries
                .0
                .lock()
                .map_err(|_| AppError::Internal)?;
            if registry.closed {
                return Err(DriverError::Cancelled.into());
            }
            if registry.tasks.contains_key(&query_id) {
                return Err(AppError::Validation("query_id is already active"));
            }
            let task =
                tokio::spawn(async move { driver.execute_query(&target, &sql, max_rows).await });
            registry.tasks.insert(query_id, task.abort_handle());
            task
        };
        let result = task.await;
        self.active_queries
            .0
            .lock()
            .map_err(|_| AppError::Internal)?
            .tasks
            .remove(&query_id);
        match result {
            Ok(result) => result.map_err(Into::into),
            Err(error) if error.is_cancelled() => Err(DriverError::Cancelled.into()),
            Err(_) => Err(AppError::Internal),
        }
    }

    pub async fn cancel_query(&self, query_id: Uuid) -> bool {
        if let Ok(registry) = self.active_queries.0.lock()
            && let Some(handle) = registry.tasks.get(&query_id)
        {
            handle.abort();
            true
        } else {
            false
        }
    }
    pub async fn save(
        &self,
        id: Option<Uuid>,
        input: ConnectionInput,
    ) -> Result<ConnectionView, AppError> {
        input.validate(id.is_none())?;
        let existing = match id {
            Some(id) => Some(self.repository.get(id).await?),
            None => None,
        };
        let id = id.unwrap_or_else(Uuid::new_v4);
        let encrypted = match &input.password {
            Some(password) => self.credentials.encrypt(id, password)?,
            None => existing
                .as_ref()
                .ok_or(AppError::Validation("Password required"))?
                .encrypted_password
                .clone(),
        };
        Ok(self
            .repository
            .save(id, &input, &encrypted, existing.is_none())
            .await?
            .into())
    }
    pub async fn target(&self, id: Uuid) -> Result<ConnectionConfig, AppError> {
        let r = self.repository.get(id).await?;
        Ok(ConnectionConfig {
            host: r.host,
            port: r.port as u16,
            database_name: r.database_name,
            username: r.username,
            password: self.credentials.decrypt(id, &r.encrypted_password)?,
            read_only: r.read_only,
            ssl_mode: match r.ssl_mode.as_str() {
                "disable" => SslMode::Disable,
                _ => SslMode::VerifyFull,
            },
        })
    }
}

impl ActiveQueries {
    pub fn stop(&self) {
        let Ok(mut registry) = self.0.lock() else {
            return;
        };
        registry.closed = true;
        for (_, task) in registry.tasks.drain() {
            task.abort();
        }
    }
}
