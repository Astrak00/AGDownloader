use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::{args, browser, cookies, log};

const TOKEN_FILE: &str = "aulaglobal-token";

/// File where the token is saved between executions
pub struct TokenStore {
    path: PathBuf,
    /// Previous versions saved the token in the current directory
    old_path: PathBuf,
}

impl TokenStore {
    /// The token is saved in the same place wherever the program is executed
    pub fn new() -> Self {
        let path = match config_dir() {
            Some(dir) => dir.join("AGDownloader").join(TOKEN_FILE),
            None => TOKEN_FILE.into(),
        };
        Self { path, old_path: TOKEN_FILE.into() }
    }

    /// Returns the token saved by a previous execution, which may have expired
    pub fn load(&self) -> Option<String> {
        if let Some(token) = read_token(&self.path) {
            return Some(token);
        }
        let token = read_token(&self.old_path)?;
        if self.path != self.old_path {
            self.save(&token);
        }
        Some(token)
    }

    /// Asks the user to log in and saves the new token, replacing the saved one if there was any.
    /// Returns an empty string if the token could not be obtained, or None if the user cancelled
    pub async fn request(&self) -> Result<Option<String>, Error> {
        println!("Opening browser to obtain cookie...");
        let cookie = match browser::ask_for_cookie().await {
            Some(cookie) => cookie,
            None => match args::ask_for_cookie()? {
                Some(cookie) => cookie,
                None => return Ok(None),
            },
        };
        let token = cookies::cookie_to_token(cookies::TOKEN_URL, &cookie).await;
        if !token.is_empty() {
            self.save(&token);
        }
        Ok(Some(token))
    }

    fn save(&self, token: &str) {
        match write_private(&self.path, token) {
            Ok(()) => println!("Token saved to {}", self.path.display()),
            // The token can still be used in this execution
            Err(err) => log!("Error saving the token: {err}"),
        }
    }
}

/// Same directories as the Go version, to share the saved token
fn config_dir() -> Option<PathBuf> {
    let variable = |name| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        variable("AppData")
    } else if cfg!(target_os = "macos") {
        Some(variable("HOME")?.join("Library/Application Support"))
    } else {
        match variable("XDG_CONFIG_HOME") {
            Some(dir) => dir.is_absolute().then_some(dir),
            None => Some(variable("HOME")?.join(".config")),
        }
    }
}

fn read_token(path: &Path) -> Option<String> {
    match fs::read_to_string(path) {
        Ok(content) => Some(content.trim().to_string()).filter(|token| !token.is_empty()),
        Err(err) => {
            if err.kind() != io::ErrorKind::NotFound {
                log!("Error reading the saved token: {err}");
            }
            None
        }
    }
}

/// Writes a file that only the user can read
fn write_private(path: &Path, content: &str) -> io::Result<()> {
    let mut dir_builder = fs::DirBuilder::new();
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        dir_builder.mode(0o700);
        options.mode(0o600);
    }
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        dir_builder.recursive(true).create(dir)?;
    }
    options.write(true).create(true).truncate(true).open(path)?.write_all(content.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &Path) -> TokenStore {
        TokenStore { path: dir.join("config/AGDownloader").join(TOKEN_FILE), old_path: dir.join(TOKEN_FILE) }
    }

    #[test]
    fn saved_token_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        assert_eq!(store.load(), None);
        store.save("saved-token");
        assert_eq!(store.load().unwrap(), "saved-token");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&store.path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn token_from_current_directory_is_migrated() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        fs::write(&store.old_path, "old-token\n").unwrap();
        assert_eq!(store.load().unwrap(), "old-token");
        fs::remove_file(&store.old_path).unwrap();
        assert_eq!(store.load().unwrap(), "old-token");
    }

    #[test]
    fn renewed_token_replaces_the_one_in_the_current_directory() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        fs::write(&store.old_path, "expired-token").unwrap();
        store.save("new-token");
        assert_eq!(store.load().unwrap(), "new-token");
    }
}
