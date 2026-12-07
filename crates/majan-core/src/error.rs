use thiserror::Error;

/// Every error the core can raise. The web layer maps each variant to an HTTP status.
#[derive(Debug, Error, PartialEq)]
pub enum CoreError {
    #[error("invalid identifier `{0}`")]
    InvalidIdentifier(String),

    #[error("the name `{0}` is reserved")]
    ReservedIdentifier(String),

    #[error("unknown collection `{0}`")]
    UnknownCollection(String),

    #[error("unknown field `{field}` in collection `{collection}`")]
    UnknownField { collection: String, field: String },

    #[error("invalid filter: {0}")]
    InvalidFilter(String),

    #[error("invalid value for field `{field}`: {reason}")]
    InvalidValue { field: String, reason: String },

    #[error("forbidden")]
    Forbidden,

    #[error("limit exceeded: {0}")]
    LimitExceeded(String),

    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// A sign-in proof (token, signature, code) was not accepted.
    #[error("{0}")]
    Unauthorized(String),
}

impl CoreError {
    /// The HTTP status code the web layer should answer with.
    pub fn status(&self) -> u16 {
        match self {
            CoreError::Unauthorized(_) => 401,
            CoreError::Forbidden => 403,
            CoreError::UnknownCollection(_) => 404,
            _ => 422,
        }
    }
}

pub type CoreResult<T> = Result<T, CoreError>;
