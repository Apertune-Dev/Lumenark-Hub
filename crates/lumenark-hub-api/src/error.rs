//! JSON error format (design §2): `{ "error": { "code": "...", "message": "..." } }`.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use lumenark_hub_identity::IdentityError;
use serde::Serialize;

#[derive(Serialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Serialize)]
struct ErrorDetail {
    code: &'static str,
    message: String,
}

/// API error with a stable machine-readable code and HTTP status.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", message)
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(ErrorBody {
            error: ErrorDetail {
                code: self.code,
                message: self.message,
            },
        });
        (self.status, body).into_response()
    }
}

impl From<IdentityError> for ApiError {
    fn from(err: IdentityError) -> Self {
        match &err {
            IdentityError::AlreadyEnrolled => {
                ApiError::new(StatusCode::FORBIDDEN, "already_enrolled", err.to_string())
            }
            IdentityError::InvalidPairingCode
            | IdentityError::PairingCodeExpired
            | IdentityError::TooManyAttempts
            | IdentityError::InvalidRecoveryCode
            | IdentityError::InvalidInviteCode
            | IdentityError::InviteCodeExpired => {
                ApiError::new(StatusCode::FORBIDDEN, "invalid_code", err.to_string())
            }
            IdentityError::KeyNotFound => {
                ApiError::new(StatusCode::NOT_FOUND, "key_not_found", err.to_string())
            }
            IdentityError::KeyRevoked | IdentityError::Forbidden => {
                ApiError::new(StatusCode::FORBIDDEN, "forbidden", err.to_string())
            }
            IdentityError::InvalidApiKey => ApiError::bad_request(err.to_string()),
            IdentityError::Database(err) => {
                eprintln!("lumenark-hub: database error: {err}");
                ApiError::internal("database error")
            }
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(err: sqlx::Error) -> Self {
        eprintln!("lumenark-hub: database error: {err}");
        ApiError::internal("database error")
    }
}
