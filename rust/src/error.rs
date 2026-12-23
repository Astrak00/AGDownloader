use std::error::Error as StdError;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    /// AulaGlobal rejected the token (wrong or expired)
    InvalidToken,
    /// It will happen again if the request is repeated
    Permanent,
    Temporary,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    message: String,
    kind: Kind,
}

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), kind: Kind::Temporary }
    }

    pub fn permanent(message: impl Into<String>) -> Self {
        Self { message: message.into(), kind: Kind::Permanent }
    }

    pub fn invalid_token() -> Self {
        Self { message: "invalid or expired token".into(), kind: Kind::InvalidToken }
    }

    pub fn is_invalid_token(&self) -> bool {
        self.kind == Kind::InvalidToken
    }

    pub fn is_permanent(&self) -> bool {
        self.kind != Kind::Temporary
    }

    /// Explains what was being done when the error happened
    pub fn context(mut self, context: impl fmt::Display) -> Self {
        self.message = format!("{context}: {}", self.message);
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl StdError for Error {}

/// The URL is removed from the errors of the HTTP client, as it includes the token
impl From<reqwest::Error> for Error {
    fn from(err: reqwest::Error) -> Self {
        Self::new(with_causes(&err.without_url()))
    }
}

/// The errors of the HTTP client only explain the problem in their causes
pub fn with_causes(err: &dyn StdError) -> String {
    let mut message = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        message = format!("{message}: {cause}");
        source = cause.source();
    }
    message
}
