use axum::{
    Json,
    extract::rejection::JsonRejection,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use shared::api::{ApiError, ErrorBody};

use crate::error::Error;

/// Why a request failed, as the API answers it.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// A refusal, answered as it is.
    #[error(transparent)]
    Refused(ApiError),
    /// A failure of the server; it is logged, and the caller only learns
    /// [`ApiError::Internal`].
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<Error> for AppError {
    fn from(error: Error) -> Self {
        match error {
            Error::Refused(refusal) => Self::Refused(refusal),
            other => Self::Internal(other.into()),
        }
    }
}

impl From<ApiError> for AppError {
    fn from(refusal: ApiError) -> Self {
        Self::Refused(refusal)
    }
}

impl From<JsonRejection> for AppError {
    fn from(rejection: JsonRejection) -> Self {
        Self::Refused(ApiError::Invalid {
            message: rejection.body_text(),
        })
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let error = match self {
            Self::Refused(refusal) => refusal,
            Self::Internal(failure) => {
                tracing::error!("request failed: {failure:#}");
                ApiError::Internal
            }
        };
        (status(&error), Json(ErrorBody { error })).into_response()
    }
}

/// The HTTP status of each refusal.
pub(super) fn status(error: &ApiError) -> StatusCode {
    match error {
        ApiError::NotAPeer | ApiError::AdminOnly => StatusCode::FORBIDDEN,
        ApiError::PeerNotFound { .. } => StatusCode::NOT_FOUND,
        ApiError::NameTaken { .. } | ApiError::AddressTaken { .. } | ApiError::PoolFull => {
            StatusCode::CONFLICT
        }
        ApiError::Invalid { .. } => StatusCode::UNPROCESSABLE_ENTITY,
        ApiError::ChallengeUnknown
        | ApiError::ChallengeUsed
        | ApiError::ChallengeExpired
        | ApiError::SignatureInvalid
        | ApiError::KeyNotAdmin => StatusCode::UNAUTHORIZED,
        ApiError::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
