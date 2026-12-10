//! Errors that cross the FFI boundary.
//!
//! Messages are the core's own user-facing texts (the same strings the desktop
//! commands return). Nothing here is logged: messages can name accounts.

use wealthfolio_core::errors::Error as CoreError;

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum BridgeError {
    /// Input the core rejected; the message is safe to show to the user.
    #[error("{message}")]
    Validation { message: String },
    /// Any other core failure, with the core's stable public error code.
    #[error("{message}")]
    Core { code: String, message: String },
    /// The profile cannot open yet: `PROFILE_LOCKED` (password needed),
    /// `PROFILE_PASSWORD_INVALID`, `PROFILE_COOLDOWN`, `PROFILE_CHOICE_REQUIRED`,
    /// or another `PROFILE_*` code from the core's profile registry.
    #[error("{message}")]
    Profile { code: String, message: String },
    /// The bridge could not open its database or build its services.
    #[error("{message}")]
    Setup { message: String },
    /// A background task was cancelled (the core is shutting down).
    #[error("The operation was cancelled")]
    Cancelled,
}

pub type BridgeResult<T> = std::result::Result<T, BridgeError>;

impl From<CoreError> for BridgeError {
    fn from(error: CoreError) -> Self {
        match &error {
            CoreError::Validation(_) => Self::Validation {
                message: error.to_string(),
            },
            _ => Self::Core {
                code: error.public_error().error_code,
                message: error.to_string(),
            },
        }
    }
}

impl From<wealthfolio_core::profiles::ProfileError> for BridgeError {
    fn from(error: wealthfolio_core::profiles::ProfileError) -> Self {
        // The core's texts are "CODE: message".
        let text = error.to_string();
        let (code, message) = text
            .split_once(": ")
            .unwrap_or(("PROFILE_UNAVAILABLE", &text));
        Self::Profile {
            code: code.to_string(),
            message: message.to_string(),
        }
    }
}

impl From<tokio::task::JoinError> for BridgeError {
    fn from(_: tokio::task::JoinError) -> Self {
        Self::Cancelled
    }
}

impl BridgeError {
    pub(crate) fn validation(message: impl Into<String>) -> Self {
        Self::Validation {
            message: message.into(),
        }
    }

    pub(crate) fn setup(message: impl std::fmt::Display) -> Self {
        Self::Setup {
            message: message.to_string(),
        }
    }
}
