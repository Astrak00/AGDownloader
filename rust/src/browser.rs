//! Obtains the session cookie by letting the user log in with Chrome

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use reqwest::Url;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval_at, timeout};

use crate::api::DOMAIN;
use crate::cdp::{Cdp, Event};

const COOKIE_NAME: &str = "MoodleSessionag";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const START_TIMEOUT: Duration = Duration::from_secs(20);
const COOKIES_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// The same options used by the Go version (the defaults of chromedp), with a visible window
const CHROME_FLAGS: &[&str] = &[
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-networking",
    "--enable-features=NetworkService,NetworkServiceInProcess",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-breakpad",
    "--disable-client-side-phishing-detection",
    "--disable-default-apps",
    "--disable-dev-shm-usage",
    "--disable-extensions",
    "--disable-features=site-per-process,Translate,BlinkGenPropertyTrees",
    "--disable-hang-monitor",
    "--disable-ipc-flooding-protection",
    "--disable-popup-blocking",
    "--disable-prompt-on-repost",
    "--disable-renderer-backgrounding",
    "--disable-sync",
    "--force-color-profile=srgb",
    "--metrics-recording-only",
    "--safebrowsing-disable-auto-update",
    "--enable-automation",
    "--password-store=basic",
    "--use-mock-keychain",
    "--disable-gpu",
    "--window-size=1200,800",
    "--remote-debugging-port=0",
];

/// Attempts to obtain the MoodleSessionag cookie automatically using Chrome.
/// If it is not possible, opens the default browser so the user can obtain it
pub async fn ask_for_cookie() -> Option<String> {
    let result = match find_chrome().await {
        Some(chrome) => {
            println!("Please log in with your UC3M credentials. The cookie will be captured automatically.");
            get_cookie(&chrome, &format!("https://{DOMAIN}"), &[]).await
        }
        None => Err("Chrome or Chromium not found".into()),
    };
    match result {
        Ok(cookie) => return Some(cookie),
        Err(err) => println!("Chrome automation not available: {err}"),
    }
    println!("Falling back to manual cookie extraction...");
    open(&format!("https://{DOMAIN}"));
    None
}

async fn get_cookie(chrome: &Path, url: &str, extra_flags: &[&str]) -> Result<String, String> {
    // Dropped after the browser, which uses it
    let profile = tempfile::Builder::new().prefix("agdownloader-chrome").tempdir().map_err(|e| e.to_string())?;
    let mut browser = start_chrome(chrome, profile.path(), extra_flags)?;
    let result = match timeout(LOGIN_TIMEOUT, capture_cookie(&mut browser, url)).await {
        Ok(result) => result,
        Err(_) => Err("timeout waiting for login".into()),
    };
    let _ = browser.kill().await;
    // Its other processes may still be writing in the profile
    tokio::time::sleep(Duration::from_millis(100)).await;
    result
}

fn start_chrome(chrome: &Path, profile: &Path, extra_flags: &[&str]) -> Result<Child, String> {
    let mut command = Command::new(chrome);
    command.args(CHROME_FLAGS).args(extra_flags);
    let mut profile_flag = std::ffi::OsString::from("--user-data-dir=");
    profile_flag.push(profile);
    command.arg(profile_flag);
    #[cfg(unix)]
    {
        // Chrome does not start as root with the sandbox. The profile belongs to the current user
        use std::os::unix::fs::MetadataExt;
        if std::fs::metadata(profile).is_ok_and(|metadata| metadata.uid() == 0) {
            command.arg("--no-sandbox");
        }
    }
    command.arg("about:blank").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    command.spawn().map_err(|e| format!("failed to start Chrome: {e}"))
}

/// Chrome writes the address used to control it when it starts
async fn read_debugger_url(output: impl AsyncRead + Unpin + Send + 'static) -> Result<String, String> {
    let mut lines = BufReader::new(output).lines();
    let mut previous = String::new();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(url) = line.strip_prefix("DevTools listening on") {
            // Keep reading, or Chrome could block or fail when writing
            tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
            return Ok(url.trim().to_string());
        }
        previous += &line;
        previous.push('\n');
    }
    Err(format!("chrome failed to start:\n{previous}"))
}

async fn capture_cookie(browser: &mut Child, url: &str) -> Result<String, String> {
    let output = browser.stderr.take().ok_or("chrome has no output")?;
    let debugger_url = timeout(START_TIMEOUT, read_debugger_url(output)).await.map_err(|_| "websocket url timeout reached")??;
    let (cdp, mut events) = Cdp::connect(&debugger_url).await?;
    let session = attach_to_page(&cdp, &mut events).await?;
    let page = Page { cdp, session };
    page.call("Page.enable", json!({})).await?;
    page.call("Network.enable", json!({})).await?;

    let (cookie_sender, cookies) = mpsc::channel(1);
    let (loaded_sender, loaded) = mpsc::channel(1);
    tokio::select! {
        result = page.wait_for_login(url, cookies, loaded) => result,
        // This only finishes if the browser or the page are closed
        _ = page.listen(events, cookie_sender, loaded_sender) => Err("the browser was closed".into()),
    }
}

/// Waits for the first tab and returns the session to control it
async fn attach_to_page(cdp: &Cdp, events: &mut mpsc::UnboundedReceiver<Event>) -> Result<String, String> {
    cdp.call("", "Target.setDiscoverTargets", json!({"discover": true})).await?;
    while let Some(event) = events.recv().await {
        let target = &event.params["targetInfo"];
        if matches!(event.method.as_str(), "Target.targetCreated" | "Target.targetInfoChanged") && target["type"] == "page" {
            let params = json!({"targetId": target["targetId"], "flatten": true});
            let result = cdp.call("", "Target.attachToTarget", params).await?;
            return result["sessionId"].as_str().map(String::from).ok_or("could not control the page".into());
        }
    }
    Err("the browser was closed".into())
}

#[derive(Clone)]
struct Page {
    cdp: Cdp,
    session: String,
}

impl Page {
    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.cdp.call(&self.session, method, params).await
    }

    /// Returns the value of the session cookie for the current page, or for a URL. It can be empty
    async fn session_cookie(&self, params: Value) -> Result<Option<String>, String> {
        let result = self.call("Network.getCookies", params).await?;
        let cookies = result["cookies"].as_array().map(Vec::as_slice).unwrap_or_default();
        Ok(cookies.iter().find(|c| c["name"] == COOKIE_NAME).and_then(|c| c["value"].as_str()).map(String::from))
    }

    async fn location(&self) -> Result<String, String> {
        let params = json!({"expression": "document.location.toString()", "returnByValue": true});
        let result = self.call("Runtime.evaluate", params).await?;
        result["result"]["value"].as_str().map(String::from).ok_or("the page has no address".into())
    }

    /// Checks the cookies after each response of AulaGlobal, until the page is closed
    async fn listen(&self, mut events: mpsc::UnboundedReceiver<Event>, cookies: mpsc::Sender<String>, loaded: mpsc::Sender<()>) {
        while let Some(event) = events.recv().await {
            if event.method == "Target.detachedFromTarget" && event.params["sessionId"] == self.session.as_str() {
                return;
            }
            if event.session != self.session {
                continue;
            }
            match event.method.as_str() {
                "Page.loadEventFired" => {
                    let _ = loaded.try_send(());
                }
                "Network.responseReceived" => {
                    if !event.params["response"]["url"].as_str().is_some_and(|url| url.contains(DOMAIN)) {
                        continue;
                    }
                    let (page, cookies) = (self.clone(), cookies.clone());
                    tokio::spawn(async move {
                        if let Ok(Ok(Some(cookie))) = timeout(COOKIES_TIMEOUT, page.session_cookie(json!({}))).await {
                            let _ = cookies.try_send(cookie); // Discarded if the previous one has not been checked yet
                        }
                    });
                }
                _ => {}
            }
        }
    }

    /// AulaGlobal also uses the cookie before logging in, so it is only valid once the page is not a login one
    async fn wait_for_login(
        &self,
        url: &str,
        mut cookies: mpsc::Receiver<String>,
        mut loaded: mpsc::Receiver<()>,
    ) -> Result<String, String> {
        let result = self.call("Page.navigate", json!({"url": url})).await.map_err(|e| format!("failed to start Chrome: {e}"))?;
        if let Some(err) = result["errorText"].as_str().filter(|err| !err.is_empty()) {
            return Err(format!("failed to start Chrome: page load error {err}"));
        }
        loaded.recv().await;

        let mut ticker = interval_at(Instant::now() + POLL_INTERVAL, POLL_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                Some(cookie) = cookies.recv() => {
                    if let Ok(address) = self.location().await
                        && address.contains(DOMAIN)
                        && !address.contains("/login/")
                        && !address.contains("sso.uc3m.es")
                        && !cookie.is_empty()
                    {
                        println!("Cookie captured successfully!");
                        return Ok(cookie);
                    }
                }
                // Periodically check the cookies directly
                _ = ticker.tick() => {
                    let Ok(cookie) = self.session_cookie(json!({"urls": [url]})).await else { continue };
                    let address = match self.location().await {
                        Ok(address) => address,
                        Err(err) => {
                            println!("Error retrieving current URL: {err}");
                            continue;
                        }
                    };
                    if let Some(cookie) = cookie.filter(|c| !c.is_empty()) && is_logged_in_page(&address) {
                        println!("Cookie captured successfully!");
                        return Ok(cookie);
                    }
                }
            }
        }
    }
}

/// Checks if the page is one that AulaGlobal only shows after logging in.
/// Without a session, every page redirects to /login/, and /auth/ is used while the login is in progress
fn is_logged_in_page(address: &str) -> bool {
    Url::parse(address).is_ok_and(|url| {
        url.host_str() == Some(DOMAIN) && !url.path().starts_with("/login/") && !url.path().starts_with("/auth/")
    })
}

/// Returns the path of Chrome, Chromium or, on Windows, Edge
async fn find_chrome() -> Option<PathBuf> {
    if cfg!(windows) {
        return find_windows_browser().or_else(|| find_program("chrome.exe"));
    }
    if cfg!(target_os = "macos") {
        for path in
            ["/Applications/Chromium.app/Contents/MacOS/Chromium", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"]
        {
            if Path::new(path).exists() {
                return Some(path.into());
            }
        }
    }
    let names = ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable"];
    if let Some(path) = names.into_iter().find_map(find_program) {
        return Some(path);
    }
    if cfg!(target_os = "macos") {
        // It can be installed in other folders
        let output = Command::new("mdfind").arg("kMDItemCFBundleIdentifier == 'com.google.Chrome'").output().await.ok()?;
        return String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|app| Path::new(app).join("Contents/MacOS/Google Chrome"))
            .find(|path| path.exists());
    }
    None
}

fn find_program(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(name)).find(|path| path.is_file())
}

/// The browsers are not in the PATH on Windows
fn find_windows_browser() -> Option<PathBuf> {
    for browser in
        [r"Google\Chrome\Application\chrome.exe", r"Chromium\Application\chrome.exe", r"Microsoft\Edge\Application\msedge.exe"]
    {
        for variable in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            if let Some(folder) = std::env::var_os(variable).filter(|folder| !folder.is_empty()) {
                let path = Path::new(&folder).join(browser);
                if path.exists() {
                    return Some(path);
                }
            }
        }
    }
    None
}

/// Opens a URL with the default browser
pub fn open(url: &str) {
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler", url])
    } else if cfg!(target_os = "macos") {
        ("open", &[url])
    } else {
        ("xdg-open", &[url])
    };
    let mut command = std::process::Command::new(program);
    if let Err(err) = command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        println!("Error opening browser: {err}");
        println!("Please open the following URL manually: {url}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{FakeResponse, FakeServer};

    #[test]
    fn logged_in_pages() {
        for (address, want) in [
            ("https://aulaglobal.uc3m.es/", true),
            ("https://aulaglobal.uc3m.es/my/", true),
            ("https://aulaglobal.uc3m.es/course/view.php?id=1", true),
            ("https://aulaglobal.uc3m.es/login/index.php", false),
            ("https://aulaglobal.uc3m.es/auth/saml2/login.php", false),
            ("https://login.uc3m.es/CAS/login?service=https://aulaglobal.uc3m.es", false),
            ("https://sso.uc3m.es/?target=aulaglobal.uc3m.es", false),
            ("about:blank", false),
        ] {
            assert_eq!(is_logged_in_page(address), want, "{address}");
        }
    }

    fn page(body: &str) -> FakeResponse {
        FakeServer::ok(body).with_header(FakeServer::header("Content-Type", "text/html"))
    }

    /// Uses the real Chrome, that loads the pages of AulaGlobal from the server
    async fn log_in(server: &FakeServer, path: &str) -> Result<String, String> {
        let chrome = find_chrome().await.expect("Chrome is not installed");
        let rules = format!("--host-resolver-rules=MAP {DOMAIN} {}", server.url().trim_start_matches("http://"));
        // Without this, Chrome blocks the server because it does not use HTTPS
        let allow_http = "--disable-features=HttpsUpgrades,HttpsFirstBalancedModeAutoEnable";
        get_cookie(&chrome, &format!("http://{DOMAIN}{path}"), &["--headless=new", &rules, allow_http]).await
    }

    /// The fake AulaGlobal logs in after a few seconds
    #[tokio::test]
    #[ignore = "needs Chrome"]
    async fn cookie_is_captured_only_after_logging_in() {
        let server = FakeServer::start(|request, _| match request.url() {
            "/" => FakeServer::status(303)
                .with_header(FakeServer::header("Location", "/login/index.php"))
                .with_header(FakeServer::header("Set-Cookie", "MoodleSessionag=anonymous; path=/")),
            "/login/index.php" => page("<script>setTimeout(() => location = '/logged', 2500)</script>"),
            "/logged" => FakeServer::status(303)
                .with_header(FakeServer::header("Location", "/my/"))
                .with_header(FakeServer::header("Set-Cookie", "MoodleSessionag=authenticated; path=/")),
            _ => page("Dashboard"),
        });
        let cookie = log_in(&server, "/").await;
        assert_eq!(cookie.unwrap(), "authenticated");
    }

    #[tokio::test]
    #[ignore = "needs Chrome"]
    async fn closing_the_page_is_an_error() {
        let chrome = find_chrome().await.expect("Chrome is not installed");
        let profile = tempfile::tempdir().unwrap();
        let mut browser = start_chrome(&chrome, profile.path(), &["--headless=new"]).unwrap();
        let close_page = async {
            loop {
                // Wait until Chrome has started and the page is open
                tokio::time::sleep(Duration::from_millis(200)).await;
                let Ok(address) = std::fs::read_to_string(profile.path().join("DevToolsActivePort")) else { continue };
                let Some((port, path)) = address.split_once('\n') else { continue };
                let Ok((cdp, _events)) = Cdp::connect(&format!("ws://127.0.0.1:{port}{path}")).await else { continue };
                let targets = cdp.call("", "Target.getTargets", json!({})).await.unwrap();
                let mut targets = targets["targetInfos"].as_array().unwrap().iter();
                if let Some(page) = targets.find(|target| target["url"].as_str().unwrap().starts_with("data:")) {
                    let _ = cdp.call("", "Target.closeTarget", json!({"targetId": page["targetId"]})).await;
                    return;
                }
            }
        };
        let capture = timeout(Duration::from_secs(30), capture_cookie(&mut browser, "data:text/html,Login"));
        let (result, ()) = tokio::join!(capture, close_page);
        assert_eq!(result.expect("the login did not stop").unwrap_err(), "the browser was closed");
        let _ = browser.kill().await;
    }
}
