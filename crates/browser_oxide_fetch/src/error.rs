/// Why a fetch was refused or failed.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum FetchError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("only http and https URLs can be fetched, not {0}")]
    SchemeNotAllowed(String),
    #[error("the URL carries a user name or password; remove them")]
    CredentialsInUrl,
    #[error("{0} is a private or local address")]
    PrivateAddress(String),
    #[error("robots.txt does not allow fetching {0}")]
    RobotsDisallowed(String),
    #[error("the response is larger than the limit of {limit} bytes")]
    TooLarge { limit: usize },
    #[error("no complete response within {0} ms")]
    Timeout(u64),
    #[error("more than {0} redirects")]
    TooManyRedirects(usize),
    #[error("request failed: {0}")]
    Http(String),
}

impl FetchError {
    /// A short machine-readable name.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::InvalidUrl(_) => "invalid_url",
            Self::SchemeNotAllowed(_) => "scheme_not_allowed",
            Self::CredentialsInUrl => "credentials_in_url",
            Self::PrivateAddress(_) => "private_address",
            Self::RobotsDisallowed(_) => "robots_disallowed",
            Self::TooLarge { .. } => "too_large",
            Self::Timeout(_) => "timeout",
            Self::TooManyRedirects(_) => "too_many_redirects",
            Self::Http(_) => "http",
        }
    }
}
