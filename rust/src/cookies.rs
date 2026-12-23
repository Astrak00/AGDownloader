//! Obtains the token of the mobile application from the session cookie of the browser

use std::sync::LazyLock;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use regex::Regex;
use reqwest::header::{COOKIE, LOCATION};
use reqwest::{Url, redirect};

use crate::api;
use crate::error::with_causes;

pub const TOKEN_URL: &str = "https://aulaglobal.uc3m.es/admin/tool/mobile/launch.php?service=moodle_mobile_app&passport=82.93261629596182&urlscheme=moodlemobile";
const MAX_REDIRECTS: usize = 10;

static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new("token=([^&]+)$").unwrap());
static SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new("^([a-zA-Z][a-zA-Z0-9+.-]*):").unwrap());

/// Converts the cookie to the token. Returns an empty string if it is not possible
pub async fn cookie_to_token(token_url: &str, cookie: &str) -> String {
    match get_token(token_url, cookie).await {
        Ok(token) => token,
        Err(err) => extract_token_from_error(&err).unwrap_or_else(|reason| {
            println!("{reason}");
            String::new()
        }),
    }
}

/// Gets the token from the body of the response. Usually, it fails with an error that includes the token
async fn get_token(token_url: &str, cookie: &str) -> Result<String, String> {
    let body = request(token_url, cookie).await?;

    let captures = TOKEN.captures(&body).ok_or("failed to find token in response")?;
    let encoded = captures[1].split(')').next().unwrap_or_default();
    let decoded = decode(encoded).map_err(|_| "failed to decode base64 token")?;
    second_field(&decoded).ok_or("failed to parse decoded token".into())
}

/// Returns the body of the final response.
///
/// Moodle redirects to moodlemobile://token=..., which is not a web page. That is an error, and its message
/// includes the address with the token. The redirects are followed here instead of in the HTTP client because
/// the token depends on that message.
async fn request(token_url: &str, cookie: &str) -> Result<String, String> {
    let client = api::client_builder().redirect(redirect::Policy::none()).build().map_err(|e| with_causes(&e))?;
    let first_url = Url::parse(token_url).map_err(|e| e.to_string())?;
    let mut url = first_url.clone();
    let mut send_cookie = true;

    for _ in 0..MAX_REDIRECTS {
        let mut request = client.get(url.clone());
        if send_cookie {
            request = request.header(COOKIE, format!("MoodleSessionag={cookie}"));
        }
        let response = request.send().await.map_err(|e| with_causes(&e))?;

        let location = response.headers().get(LOCATION).map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());
        let location = match (response.status().as_u16(), location) {
            (301 | 302 | 303 | 307 | 308, Some(location)) if !location.is_empty() => location,
            _ => {
                let body = response.bytes().await.map_err(|e| with_causes(&e))?;
                return Ok(String::from_utf8_lossy(&body).into_owned());
            }
        };

        if let Some(scheme) = SCHEME.captures(&location).map(|captures| captures[1].to_lowercase())
            && scheme != "http"
            && scheme != "https"
        {
            return Err(format!("Get \"{location}\": unsupported protocol scheme \"{scheme}\""));
        }
        url = url.join(&location).map_err(|e| format!("failed to parse Location header \"{location}\": {e}"))?;
        // The cookie must not be sent to other sites
        send_cookie = send_cookie && is_same_site(&first_url, &url);
    }
    Err(format!("Get \"{url}\": stopped after {MAX_REDIRECTS} redirects"))
}

fn is_same_site(first: &Url, url: &Url) -> bool {
    let (Some(first), Some(host)) = (first.host_str(), url.host_str()) else { return false };
    host == first || host.strip_suffix(first).is_some_and(|subdomain| subdomain.ends_with('.'))
}

/// This is the usual way of getting the token: Moodle redirects to moodlemobile://token=...,
/// which is rejected, leaving the token in the error message
fn extract_token_from_error(err: &str) -> Result<String, String> {
    let captures = TOKEN.captures(err).ok_or("Regex not found in the error")?;
    let token = captures[1].replace(')', "");
    let encoded = token.split('"').next().unwrap_or_default();
    let decoded = decode(encoded).map_err(|e| format!("Token: {e}"))?;
    // Moodle sends "siteid:::token", plus a third ":::privatetoken" field when the token is new
    // or the user has just logged in
    second_field(&decoded).ok_or("\":::\" not found in the token".into())
}

fn decode(encoded: &str) -> Result<String, base64::DecodeError> {
    let decoded = BASE64_STANDARD.decode(encoded.replace(['\r', '\n'], ""))?;
    Ok(String::from_utf8_lossy(&decoded).into_owned())
}

fn second_field(decoded: &str) -> Option<String> {
    decoded.split(":::").nth(1).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::FakeServer;

    const WANT_TOKEN: &str = "0123456789abcdef0123456789abcdef";

    fn redirect(location: &str) -> crate::test_util::FakeResponse {
        FakeServer::status(302).with_header(FakeServer::header("Location", location))
    }

    #[tokio::test]
    async fn token_from_successful_response() {
        let server = FakeServer::start(|request, _| {
            let cookie = request.headers().iter().find(|h| h.field.equiv("Cookie")).unwrap();
            assert_eq!(cookie.value.as_str(), "MoodleSessionag=session-cookie");
            FakeServer::ok(&format!("token={}", BASE64_STANDARD.encode("ignored:::mobile-token")))
        });
        assert_eq!(cookie_to_token(&server.url(), "session-cookie").await, "mobile-token");
    }

    #[tokio::test]
    async fn empty_when_token_cannot_be_parsed() {
        let server = FakeServer::start(|_, _| FakeServer::ok("no token here"));
        assert_eq!(cookie_to_token(&server.url(), "session-cookie").await, "");
    }

    /// Moodle redirects to moodlemobile://token=..., which is rejected. The token is obtained from that error
    #[tokio::test]
    async fn token_from_failed_redirect() {
        let payloads: [&[u8]; 3] = [
            &[b"siteid:::", WANT_TOKEN.as_bytes()].concat(),
            // A new token includes the private token
            &[b"siteid:::", WANT_TOKEN.as_bytes(), b":::privatetoken"].concat(),
            // Base64 with special characters
            &[b"??>>~~\xff\xfe\xfb:::", WANT_TOKEN.as_bytes()].concat(),
        ];
        for payload in payloads {
            let location = format!("moodlemobile://token={}", BASE64_STANDARD.encode(payload));
            let server = FakeServer::start(move |request, _| {
                // Moodle may redirect to other pages first
                if request.url() == "/" { redirect("/launch") } else { redirect(&location) }
            });
            assert_eq!(cookie_to_token(&server.url(), "session-cookie").await, WANT_TOKEN);
            assert_eq!(server.requests(), 2);
        }
    }

    #[tokio::test]
    async fn endless_redirects_are_stopped() {
        let server = FakeServer::start(|_, _| redirect("/login"));
        assert_eq!(cookie_to_token(&server.url(), "expired-cookie").await, "");
        assert_eq!(server.requests(), MAX_REDIRECTS);
    }

    #[test]
    fn cookie_is_only_sent_to_the_same_site() {
        let url = |url| Url::parse(url).unwrap();
        let first = url("https://aulaglobal.uc3m.es/a");
        assert!(is_same_site(&first, &url("https://aulaglobal.uc3m.es/b")));
        assert!(is_same_site(&first, &url("https://x.aulaglobal.uc3m.es/")));
        assert!(!is_same_site(&first, &url("https://login.uc3m.es/")));
        assert!(!is_same_site(&first, &url("https://evilaulaglobal.uc3m.es/")));
    }
}
