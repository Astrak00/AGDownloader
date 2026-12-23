use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::Local;

use crate::error::Error;

const DATE_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const SEPARATOR: &str = "=======================================================";
const ENTRY_SEPARATOR: &str = "-------------------------------------------------------";

/// Saves all the errors that happen while listing and downloading the files
pub struct ErrorLogger {
    path: PathBuf,
    state: Mutex<(File, usize)>,
}

impl ErrorLogger {
    /// Creates a log file with the current time in its name
    pub fn new(dir: &str) -> Result<Self, Error> {
        let logs_dir = Path::new(dir).join("error_logs");
        fs::create_dir_all(&logs_dir).map_err(|e| Error::new(format!("failed to create error log directory: {e}")))?;
        let now = Local::now();
        let path = logs_dir.join(format!("download_errors_{}.log", now.format("%Y-%m-%d_%H-%M-%S")));
        let create = || -> io::Result<File> {
            let mut file = File::create(&path)?;
            write!(file, "{SEPARATOR}\nAGDownloader Error Log\nStarted: {}\n{SEPARATOR}\n\n", now.format(DATE_FORMAT))?;
            Ok(file)
        };
        let file = create().map_err(|e| Error::new(format!("failed to create error log file: {e}")))?;
        Ok(Self { path, state: Mutex::new((file, 0)) })
    }

    pub fn log(&self, error_type: &str, context: &str, err: &Error, details: &[(&str, &str)]) {
        let mut entry = format!("[{}] [{error_type}] {context}\nError: {err}\nDetails:\n", Local::now().format(DATE_FORMAT));
        for (key, value) in details {
            entry += &format!("  {key}: {value}\n");
        }
        entry += &format!("{ENTRY_SEPARATOR}\n\n");

        let mut state = self.state.lock().unwrap();
        state.1 += 1;
        let _ = state.0.write_all(entry.as_bytes());
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn count(&self) -> usize {
        self.state.lock().unwrap().1
    }

    /// Writes the summary. If there were no errors, the log is removed
    pub fn close(self) {
        let (mut file, count) = self.state.into_inner().unwrap();
        if count == 0 {
            drop(file);
            let _ = fs::remove_file(&self.path);
            // Only succeeds if there are no other logs
            let _ = fs::remove_dir(self.path.parent().unwrap());
            return;
        }
        let _ = write!(
            file,
            "\n{SEPARATOR}\nSummary\nTotal errors logged: {count}\nCompleted: {}\n{SEPARATOR}\n",
            Local::now().format(DATE_FORMAT)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_is_only_kept_if_there_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        let dir_path = dir.path().to_str().unwrap();
        ErrorLogger::new(dir_path).unwrap().close();
        assert!(!dir.path().join("error_logs").exists());

        let logger = ErrorLogger::new(dir_path).unwrap();
        let path = logger.path().to_owned();
        logger.log("DOWNLOAD", "Failed", &Error::new("reason"), &[("file", "a.pdf")]);
        assert_eq!(logger.count(), 1);
        logger.close();
        let content = fs::read_to_string(path).unwrap();
        for want in ["[DOWNLOAD] Failed\nError: reason\n", "  file: a.pdf\n", "Total errors logged: 1\n"] {
            assert!(content.contains(want), "{content}");
        }
    }
}
