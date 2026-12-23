//! Requests to the webservice of AulaGlobal

use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;

use crate::error::Error;
use crate::log;
use crate::tui::{Color, println_color};

pub const DOMAIN: &str = "aulaglobal.uc3m.es";
const WEBSERVICE: &str = "/webservice/rest/server.php";

/// Maximum number of simultaneous downloads, to avoid overloading AulaGlobal
pub const MAX_CONNECTIONS: usize = 50;

/// Number of simultaneous downloads if the user does not choose one. It does not depend on the cores of the
/// computer, as the limit is the network, and using 16 only saved about a second when it was measured
pub const DEFAULT_CONNECTIONS: i64 = 8;

const MAX_USER_INFO_RETRIES: usize = 3;
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(60);

pub fn client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder().user_agent("AGDownloader").connect_timeout(Duration::from_secs(30))
}

/// The client is shared by all the requests, so the connections are reused
#[derive(Clone)]
pub struct Api {
    client: reqwest::Client,
    base_url: String,
    pub token: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct UserInfo {
    pub full_name: String,
    pub user_id: String,
}

impl Api {
    pub fn new(token: String) -> Result<Self, Error> {
        Self::with_url(format!("https://{DOMAIN}"), token)
    }

    pub fn with_url(base_url: String, token: String) -> Result<Self, Error> {
        Ok(Self { client: client_builder().build()?, base_url, token })
    }

    /// Requests a URL, limiting the time that the server can take to start answering
    pub async fn get(&self, url: &str) -> Result<reqwest::Response, Error> {
        match tokio::time::timeout(RESPONSE_TIMEOUT, self.client.get(url).send()).await {
            Ok(response) => Ok(response?),
            Err(_) => Err(Error::new("timeout awaiting the response")),
        }
    }

    fn url(&self, function: &str, parameters: &str) -> String {
        format!("{}{WEBSERVICE}?wstoken={}&wsfunction={function}{parameters}", self.base_url, self.token)
    }

    /// Returns the body of a webservice response, or an error if the request failed or Moodle answered with an exception
    pub async fn get_json(&self, function: &str, parameters: &str) -> Result<Vec<u8>, Error> {
        let url = self.url(function, &format!("&moodlewsrestformat=json{parameters}"));
        let response = self.get(&url).await.map_err(|e| e.context("error contacting AulaGlobal"))?;
        let body = response.bytes().await.map_err(|e| Error::from(e).context("error reading AulaGlobal response"))?;
        match moodle_error(&body) {
            Some(err) => Err(err),
            None => Ok(body.to_vec()),
        }
    }

    /// Gets the user ID necessary to get the courses
    async fn user_info(&self) -> Result<UserInfo, Error> {
        static FULL_NAME: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"<KEY name="fullname"><VALUE>([^<]+)</VALUE>"#).unwrap());
        static USER_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<KEY name="userid"><VALUE>([^<]+)</VALUE>"#).unwrap());

        let response = self.get(&self.url("core_webservice_get_site_info", "")).await?;
        let bytes = response.bytes().await?;
        let body = String::from_utf8_lossy(&bytes);
        if body.contains("invalidtoken") {
            return Err(Error::invalid_token());
        }

        let find = |pattern: &Regex, name: &str| match pattern.captures(&body) {
            Some(captures) => captures[1].to_string(),
            None => {
                println_color(Color::Red, &format!("{name} not found"));
                String::new()
            }
        };
        Ok(UserInfo { full_name: find(&FULL_NAME, "Fullname"), user_id: find(&USER_ID, "UserID") })
    }

    /// Retries temporary errors. A rejected token is not retried, as it will not become valid
    pub async fn user_info_with_retries(&self) -> Result<UserInfo, Error> {
        let mut attempt = 0;
        loop {
            match self.user_info().await {
                Err(err) if attempt < MAX_USER_INFO_RETRIES && !err.is_invalid_token() => {
                    attempt += 1;
                    log!("Error getting user info: {err}\nTrying again. Attempt {attempt}/{MAX_USER_INFO_RETRIES}");
                }
                result => return result,
            }
        }
    }
}

/// Returns the error described by a Moodle response, or None if it isn't one.
/// Moodle reports errors as a JSON object with an errorcode, using HTTP status 200
pub fn moodle_error(body: &[u8]) -> Option<Error> {
    #[derive(Deserialize)]
    struct Response {
        errorcode: Option<String>,
        message: Option<String>, // used by the webservices
        error: Option<String>,   // used by the file downloads
    }
    // A list would also be accepted as a struct
    if body.trim_ascii_start().first() != Some(&b'{') {
        return None;
    }
    let response: Response = serde_json::from_slice(body).ok()?;
    let code = response.errorcode.filter(|code| !code.is_empty())?;
    if code == "invalidtoken" {
        return Some(Error::invalid_token());
    }
    let (message, error) = (response.message.unwrap_or_default(), response.error.unwrap_or_default());
    Some(Error::permanent(format!("AulaGlobal error {code}: {message}{error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{FakeServer, SITE_INFO_XML};

    #[tokio::test]
    async fn user_info_succeeds_on_last_retry() {
        // An interrupted response is a temporary error
        let server = FakeServer::start(|request, count| {
            assert!(request.url().contains("wsfunction=core_webservice_get_site_info"));
            if count <= MAX_USER_INFO_RETRIES { FakeServer::interrupted() } else { FakeServer::ok(SITE_INFO_XML) }
        });
        let user = server.api("token").user_info_with_retries().await.unwrap();
        assert_eq!(user, UserInfo { full_name: "Name".into(), user_id: "1".into() });
        assert_eq!(server.requests(), MAX_USER_INFO_RETRIES + 1);
    }

    #[tokio::test]
    async fn network_errors_do_not_include_the_token() {
        let api = Api::with_url("http://127.0.0.1:1".into(), "SECRET".into()).unwrap();
        let err = api.get_json("function", "").await.unwrap_err();
        assert!(!err.to_string().contains("SECRET"), "{err}");
    }

    #[test]
    fn moodle_errors() {
        assert!(moodle_error(br#"{"errorcode":"invalidtoken","error":"bad"}"#).unwrap().is_invalid_token());
        assert_eq!(
            moodle_error(br#"{"errorcode":"nopermission","message":"no access"}"#).unwrap().to_string(),
            "AulaGlobal error nopermission: no access"
        );
        for body in ["[]", "{}", r#"{"errorcode":""}"#, r#"["a","b","c"]"#, "%PDF"] {
            assert_eq!(moodle_error(body.as_bytes()), None);
        }
    }
}
