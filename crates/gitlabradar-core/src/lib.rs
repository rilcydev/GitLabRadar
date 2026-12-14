pub mod gitlab;
pub mod migrate;
pub mod models;
pub mod notifications;
pub mod polling;
pub mod store;
pub mod update;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("keychain: {0}")]
    Keychain(String),
    #[error("store: {0}")]
    Store(String),
}
pub type CoreResult<T> = Result<T, CoreError>;
