mod api;
mod args;
mod browser;
mod cdp;
mod cookies;
mod courses;
mod download;
mod error;
mod errorlog;
mod files;
mod paths;
mod selector;
#[cfg(test)]
mod test_util;
mod token;
mod tui;
mod web;

use std::process::ExitCode;

use api::Api;
use args::ProgramArgs;
use error::Error;
use errorlog::ErrorLogger;
use token::TokenStore;
use tui::{Color, println_color};

#[tokio::main]
async fn main() -> ExitCode {
    tokio::spawn(async {
        wait_for_interrupt().await;
        tui::restore();
        println!("\nReceived interrupt signal, exiting...");
        std::process::exit(0);
    });

    match run().await {
        Ok(code) => code,
        Err(err) => {
            log!("{err}");
            ExitCode::FAILURE
        }
    }
}

async fn wait_for_interrupt() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Returns the exit code of the program. It is successful if the user cancels
async fn run() -> Result<ExitCode, Error> {
    let mut args = args::parse()?;
    println_color(Color::Cyan, "Program created by Astrak00 to download files from Aula Global at UC3M");

    // If the token is not in the arguments, try to obtain it from a file or ask the user for it
    let store = TokenStore::new();
    let mut is_saved_token = false;
    if args.token.is_empty() {
        if let Some(token) = store.load() {
            args.token = token;
            is_saved_token = true;
        } else {
            match store.request().await? {
                Some(token) if token.is_empty() => return Err(Error::new("Could not obtain the token from the cookie")),
                Some(token) => args.token = token,
                None => return Ok(ExitCode::SUCCESS),
            }
        }
    }

    if args.are_missing() && !args.prompt_missing()? {
        return Ok(ExitCode::SUCCESS);
    }

    let save_path = std::path::absolute(&args.dir).map_or(args.dir.clone(), |path| paths::join(&[&path.to_string_lossy()]));
    println_color(Color::Green, &format!("Saving files to: {save_path}"));

    let logger = match ErrorLogger::new(&args.dir) {
        Ok(logger) => Some(logger),
        Err(err) => {
            log!("Warning: Failed to initialize error logger: {err}");
            log!("Continuing without error logging...");
            None
        }
    };
    let result = download_courses(args, is_saved_token.then_some(&store), logger.as_ref()).await;
    if let Some(logger) = logger {
        if logger.count() > 0 {
            println_color(Color::Yellow, &format!("\nTotal errors logged: {}", logger.count()));
            println_color(Color::Yellow, &format!("Error log saved to: {}", logger.path().display()));
        }
        logger.close();
    }
    result
}

/// The token store is only needed if the token comes from it, to replace the token if it has expired.
/// The exit code is 1 if any course or file could not be found or downloaded
async fn download_courses(
    args: ProgramArgs,
    saved_token: Option<&TokenStore>,
    logger: Option<&ErrorLogger>,
) -> Result<ExitCode, Error> {
    let mut api = Api::new(args.token)?;

    // Obtain the courses the user is enrolled in
    let mut courses = courses::fetch(&api, args.timeline, args.language).await;
    if let (Err(err), Some(store)) = (&courses, saved_token)
        && err.is_invalid_token()
    {
        println_color(Color::Yellow, "The saved token is no longer valid, a new one is needed");
        match store.request().await? {
            Some(token) if token.is_empty() => return Err(Error::new("Could not obtain a new token from the cookie")),
            Some(token) => api.token = token,
            None => return Ok(ExitCode::SUCCESS),
        }
        courses = courses::fetch(&api, args.timeline, args.language).await;
    }
    let courses = courses.map_err(|err| err.context("Error getting courses"))?;

    // Let the user select the courses to download, unless they are in the arguments
    let selected = if args.web {
        web::select(&courses)?
    } else if args.courses.is_empty() {
        let names: Vec<&str> = courses.iter().map(|course| course.name.as_str()).collect();
        let selected = selector::select("Select the courses you want to download", &names)
            .map_err(|err| Error::new(format!("Error showing the courses: {err}")))?;
        match selected {
            Some(selected) => courses::filter(&courses, &selected),
            None => return Ok(ExitCode::SUCCESS),
        }
    } else {
        courses::find(&args.courses, &courses)
    };
    if selected.is_empty() {
        println_color(Color::Yellow, "No courses selected");
        // It is an error if the courses in the arguments were not found
        return Ok(if args.courses.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE });
    }

    println!("Looking for files in the selected courses...");
    let filters = files::Filters::new(&args.include, &args.exclude);
    let (files, list_errors) = files::list(&api, &selected, &args.dir, &filters, logger).await;
    for err in &list_errors {
        println!("Error: {err}");
    }

    let failed_files = download::download(&api, files, args.connections, args.force, args.counter_mb, logger).await?;
    Ok(if failed_files > 0 || !list_errors.is_empty() { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}
