use crate::{changes::Added, types::Portfolio};
use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

/// Why a sign-in could not be taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginFailure {
    NoBrowser,
    WindowClosed,
    TimedOut,
    NotSignedIn,
}

/// No variant ever carries a cookie.
#[derive(Debug)]
pub enum Error {
    /// The person cancelled before submitting this operation.
    Cancelled,
    /// No saved session for this profile.
    NoSession(String),
    /// Yahoo no longer accepts the saved session.
    SignedOut(String),
    /// Yahoo refused this request; a rest period started.
    Refused(String),
    /// An earlier refusal's rest period is still running.
    Resting(String),
    /// A change was sent but got no usable answer. Read the portfolio before any new try.
    UnknownResult(String),
    /// A change was answered but the read back does not show it.
    NotReadBack {
        message: String,
        found: Option<Box<Portfolio>>,
    },
    /// Everything was entered, but the shares differ from the file's `expect`.
    SharesDiffer(Box<Added>),
    Login(LoginFailure, String),
    /// Anything else: a wrong argument or file, or an answer that could not be used.
    Other(String),
}

impl Error {
    /// A stable name for machine readers.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::NoSession(_) => "no_session",
            Self::SignedOut(_) => "signed_out",
            Self::Refused(_) => "refused",
            Self::Resting(_) => "resting",
            Self::UnknownResult(_) => "unknown_result",
            Self::NotReadBack { .. } => "not_read_back",
            Self::SharesDiffer(_) => "shares_differ",
            Self::Login(LoginFailure::NoBrowser, _) => "no_browser",
            Self::Login(LoginFailure::WindowClosed, _) => "window_closed",
            Self::Login(LoginFailure::TimedOut, _) => "sign_in_timeout",
            Self::Login(LoginFailure::NotSignedIn, _) => "not_signed_in",
            Self::Other(_) => "error",
        }
    }

    /// True when no further request can succeed in this run.
    pub fn ends_the_session(&self) -> bool {
        matches!(
            self,
            Self::SignedOut(_) | Self::Refused(_) | Self::Resting(_)
        )
    }

    pub(crate) fn not_read_back(message: impl Into<String>) -> Self {
        Self::NotReadBack {
            message: message.into(),
            found: None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Nothing was saved."),
            Self::NoSession(profile) if profile == "default" => {
                f.write_str("not signed in to Yahoo yet: run yhfolio login")
            }
            Self::NoSession(profile) => {
                write!(f, "no saved session: run yhfolio --profile {profile} login")
            }
            Self::SharesDiffer(_) => f.write_str("the shares differ from the broker"),
            Self::SignedOut(m)
            | Self::Refused(m)
            | Self::Resting(m)
            | Self::UnknownResult(m)
            | Self::NotReadBack { message: m, .. }
            | Self::Login(_, m)
            | Self::Other(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

impl From<&str> for Error {
    fn from(message: &str) -> Self {
        Self::Other(message.to_owned())
    }
}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

macro_rules! other {
    ($($kind:ty),*) => {$(
        impl From<$kind> for Error {
            fn from(error: $kind) -> Self {
                Self::Other(error.to_string())
            }
        }
    )*};
}

other!(
    std::io::Error,
    serde_json::Error,
    ureq::Error,
    ureq::http::Error,
    rust_decimal::Error,
    std::num::ParseIntError,
    std::num::ParseFloatError
);
