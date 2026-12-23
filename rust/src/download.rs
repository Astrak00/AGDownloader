use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, IsTerminal, Write, stdout};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use crossterm::event::{self, Event, KeyCode};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::api::{Api, MAX_CONNECTIONS, moodle_error};
use crate::error::Error;
use crate::errorlog::ErrorLogger;
use crate::files::FileStore;
use crate::tui::{self, Color, Screen, is_ctrl, paint, println_color};

const MAX_RETRIES: u32 = 3;
/// Time before the first retry. It is doubled on each of the following ones
const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
/// One of each of these workers starts with the smallest files
const SMALL_FILES_SHARE: usize = 4;
const REFRESH_INTERVAL: Duration = Duration::from_millis(50);
const BAR_WIDTH: usize = 30;
const MIN_TIME_TO_ESTIMATE: Duration = Duration::from_secs(3);
const MAX_SHOWN_ERRORS: usize = 5;
const BYTES_PER_MB: f64 = 1e6;
const BYTES_PER_GB: f64 = 1e9;
/// Extension of the files that are being downloaded
const PARTIAL_SUFFIX: &str = ".part";
/// Moodle errors are small, there is no need to parse bigger files
const MAX_ERROR_SIZE: usize = 64 * 1024;

/// Result of a file
type Message = (FileStore, Result<(), Error>);

struct Progress<'a> {
    total_files: usize,
    completed_files: usize,
    total_bytes: u64,
    downloaded_bytes: Arc<AtomicU64>, // Updated by the downloads
    start_time: Instant,
    current_file: String,
    errors: Vec<String>,
    finished: bool,
    logger: Option<&'a ErrorLogger>,
    counter_mb: bool,
}

impl Progress<'_> {
    fn update(&mut self, (file, result): Message) {
        let Err(err) = result else {
            self.completed_files += 1;
            self.current_file = file.name.clone();
            return;
        };
        self.errors.push(format!("Error downloading {}: {err}", file.name));
        if let Some(logger) = self.logger {
            // The token is the last parameter, and must not be saved in the logs
            let url = file.url.split("&token=").next().unwrap_or_default();
            let details = [("file", file.name.as_str()), ("file_url", url), ("file_path", &file.path)];
            logger.log("DOWNLOAD", &format!("Failed to download file: {}", file.name), &err, &details);
        }
    }

    /// Returns the downloaded fraction, between 0 and 1
    fn fraction(&self) -> f64 {
        if self.completed_files == self.total_files {
            return 1.0;
        }
        if !self.counter_mb || self.total_bytes == 0 {
            return self.completed_files as f64 / self.total_files as f64;
        }
        // The sizes given by AulaGlobal may not be exact, so don't show 100% until all the files are completed
        (self.downloaded_bytes.load(Ordering::Relaxed) as f64 / self.total_bytes as f64).min(0.999)
    }

    fn view(&self) -> Vec<String> {
        let filled = (self.fraction() * BAR_WIDTH as f64) as usize;
        let downloaded = self.downloaded_bytes.load(Ordering::Relaxed);
        let elapsed = self.start_time.elapsed();
        let speed = downloaded as f64 / BYTES_PER_MB / elapsed.as_secs_f64().max(0.001);
        let time_left = if self.finished { String::new() } else { remaining_time(elapsed, downloaded, self.total_bytes) };

        let data = match self.counter_mb {
            true => format_data(downloaded, self.total_bytes) + ", ",
            false => String::new(),
        };

        let mut lines = vec![
            paint(0xFFFFFF, "Downloading files..."),
            format!("{}{} {:.1}%", paint(0x7D56F4, &"█".repeat(filled)), " ".repeat(BAR_WIDTH - filled), self.fraction() * 100.0),
            paint(
                0xFFFFFF,
                &format!("Completed: {}/{} ({data}{speed:.1} MB/s{time_left})", self.completed_files, self.total_files),
            ),
        ];
        if !self.current_file.is_empty() && !self.finished {
            lines.extend([String::new(), paint(0xFF8C00, &format!("Current file: {}", self.current_file))]);
        }
        if !self.errors.is_empty() {
            lines.extend([String::new(), paint(0xFF3333, "Errors:")]);
            // Showing too many errors would push the progress out of the terminal
            let hidden = self.errors.len().saturating_sub(MAX_SHOWN_ERRORS);
            if hidden > 0 {
                lines.push(format!("- ({hidden} previous errors)"));
            }
            lines.extend(self.errors[hidden..].iter().map(|err| format!("- {err}")));
        }
        if !self.finished {
            lines.extend([String::new(), "Press 'q' to quit.".into()]);
        }
        lines
    }

    /// Shows the progress until all the files are finished. Returns false if the user cancelled
    fn run(&mut self, messages: &mpsc::Receiver<Message>) -> io::Result<bool> {
        // Without a terminal, like in a scheduled task, only the result is shown
        let mut screen = match stdout().is_terminal() {
            true => Some(Screen::open()?),
            false => None,
        };
        let completed = 'running: loop {
            loop {
                match messages.try_recv() {
                    Ok(message) => self.update(message),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => break 'running true,
                }
            }
            let Some(screen) = &mut screen else {
                std::thread::sleep(REFRESH_INTERVAL);
                continue;
            };
            screen.draw(&self.view())?;
            if event::poll(REFRESH_INTERVAL)?
                && let Event::Key(key) = tui::read_event()?
                && (matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) || is_ctrl(&key, 'c'))
            {
                break false;
            }
        };
        self.finished = true;
        match screen {
            Some(screen) => screen.close(&self.view())?,
            None => self.view().iter().for_each(|line| println!("{line}")),
        }
        Ok(completed)
    }
}

/// Returns the downloaded data and the total, in MB or GB depending on the size. The total is omitted if AulaGlobal does not know the sizes
fn format_data(downloaded: u64, total: u64) -> String {
    let (unit, bytes_per_unit, decimals) =
        if downloaded.max(total) as f64 >= BYTES_PER_GB { ("GB", BYTES_PER_GB, 2) } else { ("MB", BYTES_PER_MB, 1) };
    let format = |bytes: u64| format!("{:.decimals$}", bytes as f64 / bytes_per_unit);
    if total == 0 {
        format!("{} {unit}", format(downloaded))
    } else {
        format!("{} of {} {unit}", format(downloaded), format(total))
    }
}

/// Estimates the time left from the average speed. It is empty until there is enough data to estimate it
fn remaining_time(elapsed: Duration, downloaded: u64, total: u64) -> String {
    if elapsed < MIN_TIME_TO_ESTIMATE || downloaded == 0 || downloaded >= total {
        return String::new();
    }
    let left = (elapsed.as_secs_f64() * (total - downloaded) as f64 / downloaded as f64).round() as u64;
    let (hours, minutes, seconds) = (left / 3600, left / 60 % 60, left % 60);
    match (hours, minutes) {
        (0, 0) => format!(", {seconds}s left"),
        (0, _) => format!(", {minutes}m{seconds}s left"),
        _ => format!(", {hours}h{minutes}m{seconds}s left"),
    }
}

/// Downloads the files showing the progress. The files that are already in the directory are skipped,
/// unless force is set. Returns the number of files that could not be downloaded
pub async fn download(
    api: &Api,
    files: Vec<FileStore>,
    connections: i64,
    force: bool,
    counter_mb: bool,
    logger: Option<&ErrorLogger>,
) -> Result<usize, Error> {
    if files.is_empty() {
        println_color(Color::Red, "No files to download");
        return Ok(0);
    }

    let total = files.len();
    let mut pending = files;
    if !force {
        pending.retain(|file| !is_downloaded(file));
        if pending.len() < total {
            println_color(Color::Green, &format!("Files already downloaded: {}", total - pending.len()));
        }
        if pending.is_empty() {
            println_color(Color::Green, "Everything is up to date");
            return Ok(0);
        }
    }

    // Start with the biggest files, so the last ones to finish are not a few big ones using a single connection each.
    // Some of the workers start with the smallest ones, or no file would be completed for a long time
    pending.sort_by_key(|file| std::cmp::Reverse(file.size));

    let mut progress = Progress {
        total_files: pending.len(),
        completed_files: 0,
        total_bytes: pending.iter().map(|file| file.size).sum(),
        downloaded_bytes: Arc::default(),
        start_time: Instant::now(),
        current_file: String::new(),
        errors: Vec::new(),
        finished: false,
        logger,
        counter_mb,
    };

    let cancel = CancellationToken::new();
    let (sender, messages) = mpsc::channel();
    let workers = num_workers(connections, pending.len());
    let downloads = download_all(api, pending, workers, &progress.downloaded_bytes, sender, &cancel);

    let result = progress.run(&messages);
    // Wait for the interrupted downloads to remove their partial files
    cancel.cancel();
    downloads.join_all().await;

    if !result.map_err(|e| Error::new(format!("Error: {e}")))? {
        println_color(Color::Yellow, "Download cancelled. Run the program again to continue");
    } else if !progress.errors.is_empty() {
        let message = format!("Download finished, but {} of {} files failed", progress.errors.len(), progress.total_files);
        println_color(Color::Yellow, &message);
    } else {
        println_color(Color::Green, "Download completed successfully");
    }
    Ok(progress.errors.len())
}

/// Returns the simultaneous downloads to use. Values lower than 1 mean as many as possible
fn num_workers(requested: i64, files: usize) -> usize {
    let requested = usize::try_from(requested).unwrap_or(0);
    let workers = if (1..=MAX_CONNECTIONS).contains(&requested) { requested } else { MAX_CONNECTIONS };
    workers.min(files)
}

/// Starts the given number of workers. Most of them take the first files, and the others the last ones.
/// They send the result of each file, and the channel is closed when they finish
fn download_all(
    api: &Api,
    files: Vec<FileStore>,
    workers: usize,
    downloaded: &Arc<AtomicU64>,
    sender: mpsc::Sender<Message>,
    cancel: &CancellationToken,
) -> JoinSet<()> {
    let queue = Arc::new(Mutex::new(VecDeque::from(files)));
    let mut tasks = JoinSet::new();
    for worker in 0..workers {
        let from_end = worker < workers / SMALL_FILES_SHARE;
        let (api, queue) = (api.clone(), queue.clone());
        let (downloaded, sender, cancel) = (downloaded.clone(), sender.clone(), cancel.clone());
        tasks.spawn(async move {
            loop {
                let next = {
                    let mut queue = queue.lock().unwrap();
                    if from_end { queue.pop_back() } else { queue.pop_front() }
                };
                let Some(file) = next else { return };
                let download = download_with_retry(&api, &file, &downloaded, INITIAL_BACKOFF);
                let Some(result) = cancel.run_until_cancelled(download).await else { return };
                if sender.send((file, result)).is_err() {
                    return;
                }
            }
        });
    }
    tasks
}

/// Checks that the file is in the directory, and has not changed in AulaGlobal
fn is_downloaded(file: &FileStore) -> bool {
    if let Some(content) = &file.content {
        return fs::read(&file.path).is_ok_and(|saved| saved == *content);
    }
    // Without a known size, it is not possible to know if the file is complete
    fs::metadata(&file.path).is_ok_and(|metadata| {
        let modified = metadata.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        metadata.is_file()
            && file.size > 0
            && metadata.len() == file.size
            && modified.map_or(0, |time| time.as_secs() as i64) >= file.time_modified
    })
}

async fn download_with_retry(api: &Api, file: &FileStore, downloaded: &AtomicU64, mut backoff: Duration) -> Result<(), Error> {
    let mut attempt = 0;
    loop {
        match download_file(api, file, downloaded).await {
            Err(err) if attempt < MAX_RETRIES && !err.is_permanent() => {}
            result => return result,
        }
        tokio::time::sleep(backoff).await;
        backoff *= 2;
        attempt += 1;
    }
}

async fn download_file(api: &Api, file: &FileStore, downloaded: &AtomicU64) -> Result<(), Error> {
    if let Some(content) = &file.content {
        let mut partial = PartialFile::create(&file.path, downloaded)?;
        partial.write(content)?;
        return partial.complete(&file.path);
    }

    let context = |err: Error| err.context("error downloading the file");
    if reqwest::Url::parse(&file.url).is_err() {
        return Err(context(Error::permanent("invalid URL")));
    }
    let mut response = api.get(&file.url).await.map_err(context)?;
    check_status(response.status().as_u16()).map_err(context)?;
    let start = check_moodle_error(&mut response).await.map_err(context)?;

    let mut partial = PartialFile::create(&file.path, downloaded)?;
    partial.write(&start)?;
    while let Some(chunk) = response.chunk().await.map_err(|e| Error::from(e).context("error saving the file"))? {
        partial.write(&chunk)?;
    }
    partial.complete(&file.path)
}

/// Returns an error if the response is not successful
fn check_status(status: u16) -> Result<(), Error> {
    let message = format!("unexpected HTTP status {status}");
    match status {
        200..=299 => Ok(()),
        408 | 429 => Err(Error::new(message)),
        // Client errors, like a file that does not exist, are not fixed by trying again
        400..=499 => Err(Error::permanent(message)),
        _ => Err(Error::new(message)),
    }
}

/// Detects the errors that Moodle sends as JSON with status 200 instead of the file.
/// Returns the start of the body, as a JSON response can also be a legitimate course file
async fn check_moodle_error(response: &mut reqwest::Response) -> Result<Vec<u8>, Error> {
    let content_type = response.headers().get(reqwest::header::CONTENT_TYPE);
    if !content_type.is_some_and(|value| value.as_bytes().starts_with(b"application/json")) {
        return Ok(Vec::new());
    }
    let mut start = Vec::new();
    while start.len() < MAX_ERROR_SIZE {
        let Some(chunk) = response.chunk().await? else { break };
        start.extend_from_slice(&chunk);
    }
    match moodle_error(&start[..start.len().min(MAX_ERROR_SIZE)]) {
        Some(err) => Err(err),
        None => Ok(start),
    }
}

/// File saved with a temporary name until it is complete, so an interrupted download never leaves
/// an incomplete file that looks correct. It is removed if it is dropped before completing it
struct PartialFile<'a> {
    file: Option<File>,
    path: PathBuf,
    written: u64,
    downloaded: &'a AtomicU64,
}

impl<'a> PartialFile<'a> {
    fn create(final_path: &str, downloaded: &'a AtomicU64) -> Result<Self, Error> {
        if let Some(dir) = Path::new(final_path).parent() {
            fs::create_dir_all(dir).map_err(|e| Error::permanent(format!("error creating the directory: {e}")))?;
        }
        let path = PathBuf::from(format!("{final_path}{PARTIAL_SUFFIX}"));
        let file = File::create(&path).map_err(|e| Error::permanent(format!("error creating the file: {e}")))?;
        Ok(Self { file: Some(file), path, written: 0, downloaded })
    }

    fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        let file = self.file.as_mut().expect("the file is open until it is completed");
        file.write_all(data).map_err(saving_error)?;
        self.written += data.len() as u64;
        self.downloaded.fetch_add(data.len() as u64, Ordering::Relaxed);
        Ok(())
    }

    fn complete(mut self, final_path: &str) -> Result<(), Error> {
        // On Windows it can't be renamed while it is open
        let file = self.file.take();
        drop(file);
        if let Err(err) = fs::rename(&self.path, final_path) {
            self.discard();
            return Err(saving_error(err));
        }
        Ok(())
    }

    fn discard(&self) {
        let _ = fs::remove_file(&self.path);
        self.downloaded.fetch_sub(self.written, Ordering::Relaxed); // It will be downloaded again from the start
    }
}

impl Drop for PartialFile<'_> {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            drop(file);
            self.discard();
        }
    }
}

fn saving_error(err: io::Error) -> Error {
    Error::new(format!("error saving the file: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::FakeServer;

    fn file(url: String, path: &Path) -> FileStore {
        FileStore { url, path: path.to_str().unwrap().into(), ..Default::default() }
    }

    fn progress(logger: Option<&ErrorLogger>) -> Progress<'_> {
        Progress {
            total_files: 1,
            completed_files: 0,
            total_bytes: 0,
            downloaded_bytes: Arc::default(),
            start_time: Instant::now(),
            current_file: String::new(),
            errors: Vec::new(),
            finished: false,
            logger,
            counter_mb: false,
        }
    }

    #[tokio::test]
    async fn successful_response_is_saved() {
        let server = FakeServer::start(|_, _| FakeServer::ok("course material"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("course/file.txt");
        let downloaded = AtomicU64::new(0);
        download_file(&server.api(""), &file(server.url(), &path), &downloaded).await.unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "course material");
        assert_eq!(downloaded.load(Ordering::Relaxed), 15);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn json_responses() {
        let large = format!(r#"{{"data":"{}"}}"#, "a".repeat(100 * 1024));
        for (body, is_error) in
            [(r#"{"error":"bad token","errorcode":"invalidtoken"}"#, true), (r#"{"exercise":1}"#, false), (large.as_str(), false)]
        {
            let answer = body.to_string();
            let server = FakeServer::start(move |_, _| {
                FakeServer::ok(&answer).with_header(FakeServer::header("Content-Type", "application/json; charset=utf-8"))
            });
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("file.json");
            let result = download_file(&server.api(""), &file(server.url(), &path), &AtomicU64::new(0)).await;
            if is_error {
                let err = result.unwrap_err();
                assert!(err.is_permanent() && err.to_string().contains("invalid or expired token"), "{err}");
                assert!(!path.exists());
            } else {
                result.unwrap();
                assert_eq!(fs::read_to_string(&path).unwrap(), body);
            }
        }
    }

    #[tokio::test]
    async fn only_temporary_errors_are_retried() {
        for (status, want) in [(404, 1), (429, MAX_RETRIES + 1), (500, MAX_RETRIES + 1)] {
            let server = FakeServer::start(move |_, _| FakeServer::status(status));
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("file");
            let file = file(server.url(), &path);
            let err =
                download_with_retry(&server.api(""), &file, &AtomicU64::new(0), Duration::from_millis(1)).await.unwrap_err();
            assert!(err.to_string().contains(&status.to_string()), "{err}");
            assert!(!path.exists());
            assert_eq!(server.requests(), want as usize, "status {status}");
        }
    }

    #[tokio::test]
    async fn interrupted_download_keeps_the_previous_file() {
        let server = FakeServer::start(|_, _| FakeServer::interrupted());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        fs::write(&path, "previous").unwrap();
        let downloaded = AtomicU64::new(0);
        assert!(download_file(&server.api(""), &file(server.url(), &path), &downloaded).await.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "previous");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "the partial file must be removed");
        assert_eq!(downloaded.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn only_complete_and_current_files_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        fs::write(&path, "12345").unwrap();
        let base = FileStore { size: 5, ..file(String::new(), &path) };
        assert!(is_downloaded(&base));
        assert!(!is_downloaded(&FileStore { path: format!("{}2", base.path), ..base.clone() }));
        assert!(!is_downloaded(&FileStore { size: 6, ..base.clone() }));
        assert!(!is_downloaded(&FileStore { size: 0, ..base.clone() }));
        assert!(!is_downloaded(&FileStore { time_modified: chrono::Local::now().timestamp() + 3600, ..base }));
    }

    #[tokio::test]
    async fn files_with_content_are_saved_only_when_they_change() {
        let dir = tempfile::tempdir().unwrap();
        let api = Api::new(String::new()).unwrap();
        let mut file =
            FileStore { content: Some(b"one".to_vec()), size: 3, ..file(String::new(), &dir.path().join("links.html")) };
        assert!(!is_downloaded(&file));
        download_file(&api, &file, &AtomicU64::new(0)).await.unwrap();
        assert!(is_downloaded(&file));
        file.content = Some(b"two".to_vec()); // Same size
        assert!(!is_downloaded(&file));
    }

    #[tokio::test]
    async fn downloads_stop_when_cancelled() {
        // The server accepts the connections but never answers
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let files = (0..20).map(|i| file(url.clone(), &dir.path().join(i.to_string()))).collect();
        let (sender, messages) = mpsc::channel();
        let cancel = CancellationToken::new();
        let tasks = download_all(&Api::new(String::new()).unwrap(), files, 3, &Arc::default(), sender, &cancel);
        tokio::time::sleep(Duration::from_millis(100)).await;
        cancel.cancel();
        tokio::time::timeout(Duration::from_secs(5), tasks.join_all()).await.expect("downloads did not stop");
        assert_eq!(messages.try_recv().err(), Some(TryRecvError::Disconnected));
    }

    #[tokio::test]
    async fn small_files_do_not_wait_for_the_big_ones() {
        // The big files never finish
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let big_url = format!("http://{}", listener.local_addr().unwrap());
        let server = FakeServer::start(|_, _| FakeServer::ok("small"));
        let dir = tempfile::tempdir().unwrap();
        let files =
            (0..20).map(|i| file(if i < 10 { big_url.clone() } else { server.url() }, &dir.path().join(i.to_string()))).collect();
        let (sender, messages) = mpsc::channel();
        let cancel = CancellationToken::new();
        let tasks = download_all(&server.api(""), files, SMALL_FILES_SHARE, &Arc::default(), sender, &cancel);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(messages.try_iter().filter(|(_, result)| result.is_ok()).count(), 10);
        cancel.cancel();
        tasks.join_all().await;
    }

    #[test]
    fn details_are_hidden_when_finished() {
        let mut progress = progress(None);
        progress.update((FileStore { name: "slides.pdf".into(), ..Default::default() }, Ok(())));
        progress.update((FileStore { name: "failed.pdf".into(), ..Default::default() }, Err(Error::new("reason"))));
        let view = progress.view().join("\n");
        assert!(view.contains("slides.pdf") && view.contains("to quit"), "{view}");
        progress.finished = true;
        let view = progress.view().join("\n");
        assert!(!view.contains("slides.pdf") && !view.contains("to quit") && view.contains("failed.pdf"), "{view}");
    }

    #[test]
    fn error_log_does_not_include_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let logger = ErrorLogger::new(dir.path().to_str().unwrap()).unwrap();
        let file = FileStore { url: "https://example.com/a.pdf?forcedownload=1&token=SECRET".into(), ..Default::default() };
        progress(Some(&logger)).update((file, Err(Error::new("failed"))));
        let content = fs::read_to_string(logger.path()).unwrap();
        assert!(content.contains("example.com/a.pdf") && !content.contains("SECRET"), "{content}");
    }

    #[test]
    fn workers() {
        for (requested, files, want) in
            [(10, 100, 10), (10, 3, 3), (-1, 1000, MAX_CONNECTIONS), (-5, 4, 4), (99, 1000, MAX_CONNECTIONS)]
        {
            assert_eq!(num_workers(requested, files), want);
        }
    }

    #[test]
    fn downloaded_data() {
        assert_eq!(format_data(46_600_000, 5_641_200_000), "0.05 of 5.64 GB");
        assert_eq!(format_data(46_600_000, 178_000_000), "46.6 of 178.0 MB");
        assert_eq!(format_data(46_600_000, 0), "46.6 MB");
    }

    #[test]
    fn progress_counter() {
        let mut progress = Progress { total_files: 4, completed_files: 1, total_bytes: 5_000_000_000, ..progress(None) };
        progress.downloaded_bytes.store(4_000_000_000, Ordering::Relaxed);
        let view = progress.view().join("\n");
        assert!(view.contains("25.0%") && view.contains("Completed: 1/4") && !view.contains("GB"), "{view}");
        progress.counter_mb = true;
        let view = progress.view().join("\n");
        assert!(view.contains("80.0%") && view.contains("4.00 of 5.00 GB"), "{view}");
    }

    #[test]
    fn time_left() {
        let seconds = Duration::from_secs;
        assert_eq!(remaining_time(seconds(10), 25, 100), ", 30s left");
        assert_eq!(remaining_time(seconds(10), 1, 10), ", 1m30s left");
        for (elapsed, downloaded) in [(1, 25), (10, 0), (10, 100)] {
            assert_eq!(remaining_time(seconds(elapsed), downloaded, 100), "");
        }
    }
}
