use thiserror::Error;

#[derive(Debug, Error)]
pub enum DomainError {
    #[error("invalid hash: {0}")]
    InvalidHash(String),
    #[error("invalid identifier: {0}")]
    InvalidId(String),
    #[error("canonical encoding error: {0}")]
    Encoding(String),
    #[error("schema compatibility: {0}")]
    Compatibility(String),
}

pub type DomainResult<T> = Result<T, DomainError>;
