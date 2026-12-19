//! robots.txt rules (RFC 9309).

use std::time::Duration;

use serde::Serialize;
use texting_robots::Robot;

/// Where a robots decision came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RobotsSource {
    /// The policy has robots checking turned off.
    NotChecked,
    /// robots.txt was read and its rules applied.
    Rules,
    /// The site has no robots.txt (a 4xx answer): everything is allowed.
    Missing,
    /// robots.txt could not be read (server error or no answer): nothing is
    /// allowed, as RFC 9309 requires.
    Unreachable,
}

/// The robots.txt decision for one request.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RobotsOutcome {
    pub source: RobotsSource,
    pub allowed: bool,
    /// `Crawl-delay` for this client, when the file gives one.
    pub crawl_delay_ms: Option<u64>,
}

impl RobotsOutcome {
    pub(crate) fn not_checked() -> Self {
        Self {
            source: RobotsSource::NotChecked,
            allowed: true,
            crawl_delay_ms: None,
        }
    }
}

/// The rules of one origin.
pub(crate) enum Rules {
    AllowAll,
    DenyAll,
    Parsed(Box<Robot>),
}

impl Rules {
    /// Rules from a robots.txt answer.
    pub(crate) fn from_response(token: &str, status: u16, body: &[u8]) -> Self {
        match status {
            200..=299 => match Robot::new(token, body) {
                Ok(robot) => Self::Parsed(Box::new(robot)),
                // An unparsable file is treated like a missing one.
                Err(_) => Self::AllowAll,
            },
            400..=499 => Self::AllowAll,
            _ => Self::DenyAll,
        }
    }

    pub(crate) fn check(&self, url: &str) -> RobotsOutcome {
        match self {
            Self::AllowAll => RobotsOutcome {
                source: RobotsSource::Missing,
                allowed: true,
                crawl_delay_ms: None,
            },
            Self::DenyAll => RobotsOutcome {
                source: RobotsSource::Unreachable,
                allowed: false,
                crawl_delay_ms: None,
            },
            Self::Parsed(robot) => RobotsOutcome {
                source: RobotsSource::Rules,
                allowed: robot.allowed(url),
                crawl_delay_ms: robot
                    .delay
                    .filter(|d| d.is_finite() && *d > 0.0)
                    .map(|d| Duration::from_secs_f32(d.min(86_400.0)).as_millis() as u64),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "FindriteDocumentEngine";

    #[test]
    fn rules_apply_to_everyone_or_to_the_token() {
        let rules = Rules::from_response(
            TOKEN,
            200,
            b"User-agent: *\nDisallow: /private/\nCrawl-delay: 2\n",
        );
        let ok = rules.check("https://a.test/public/page");
        assert!(ok.allowed);
        assert_eq!(ok.source, RobotsSource::Rules);
        assert_eq!(ok.crawl_delay_ms, Some(2000));
        assert!(!rules.check("https://a.test/private/page").allowed);

        let named = Rules::from_response(
            TOKEN,
            200,
            b"User-agent: *\nAllow: /\n\nUser-agent: findritedocumentengine\nDisallow: /\n",
        );
        assert!(!named.check("https://a.test/").allowed);
    }

    #[test]
    fn longest_match_wins() {
        let rules = Rules::from_response(
            TOKEN,
            200,
            b"User-agent: *\nDisallow: /docs/\nAllow: /docs/public/\n",
        );
        assert!(!rules.check("https://a.test/docs/secret").allowed);
        assert!(rules.check("https://a.test/docs/public/a").allowed);
    }

    #[test]
    fn missing_file_allows_and_server_error_denies() {
        let missing = Rules::from_response(TOKEN, 404, b"");
        assert!(missing.check("https://a.test/x").allowed);
        assert_eq!(
            missing.check("https://a.test/x").source,
            RobotsSource::Missing
        );

        let broken = Rules::from_response(TOKEN, 503, b"");
        assert!(!broken.check("https://a.test/x").allowed);
        assert_eq!(
            broken.check("https://a.test/x").source,
            RobotsSource::Unreachable
        );
    }
}
