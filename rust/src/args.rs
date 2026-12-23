use clap::{ArgAction, Parser};
use regex::Regex;

use crate::api::{DEFAULT_CONNECTIONS, MAX_CONNECTIONS};
use crate::error::Error;
use crate::log;
use crate::tui::{self, TextInput};

const LABEL_COLOR: u32 = 0xFF06B7;
const HINT_COLOR: u32 = 0x767676;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Language {
    Spanish,
    English,
}

#[derive(Parser)]
#[command(name = "AGDownloader", about = "Downloads the files of the courses in Aula Global (UC3M)", args_override_self = true)]
struct Flags {
    /// Language of the course names: ES (Español) or EN (English)
    #[arg(long = "l", value_name = "LANGUAGE", default_value = "ES", allow_hyphen_values = true)]
    language: String,

    /// Aula Global user security token 'aulaglobalmovil'
    #[arg(long, default_value = "", hide_default_value = true, allow_hyphen_values = true)]
    token: String,

    /// Directory where you want to save the files
    #[arg(long, default_value = "", hide_default_value = true, allow_hyphen_values = true)]
    dir: String,

    #[arg(long = "p", value_name = "NUMBER", default_value_t = 0, hide_default_value = true, allow_hyphen_values = true,
        help = format!("Number of simultaneous downloads, up to {MAX_CONNECTIONS} (default {DEFAULT_CONNECTIONS})"))]
    connections: i64,

    /// Use as many simultaneous downloads as possible
    #[arg(long, action = ArgAction::Set, num_args = 0..=1, require_equals = true, default_value_t = false,
        default_missing_value = "true", hide_default_value = true, hide_possible_values = true, value_name = "BOOL")]
    fast: bool,

    /// Select the courses using the web interface
    #[arg(long, action = ArgAction::Set, num_args = 0..=1, require_equals = true, default_value_t = false,
        default_missing_value = "true", hide_default_value = true, hide_possible_values = true, value_name = "BOOL")]
    web: bool,

    /// Fetch all courses (current, past, and future) using timeline classification API
    #[arg(long, action = ArgAction::Set, num_args = 0..=1, require_equals = true, default_value_t = false,
        default_missing_value = "true", hide_default_value = true, hide_possible_values = true, value_name = "BOOL")]
    timeline: bool,

    /// Download again the files that are already in the directory
    #[arg(long, action = ArgAction::Set, num_args = 0..=1, require_equals = true, default_value_t = false,
        default_missing_value = "true", hide_default_value = true, hide_possible_values = true, value_name = "BOOL")]
    force: bool,

    /// Show the progress by the amount of data, in MB or GB, instead of by the number of files
    #[arg(long = "counterMB", action = ArgAction::Set, num_args = 0..=1, require_equals = true, default_value_t = false,
        default_missing_value = "true", hide_default_value = true, hide_possible_values = true, value_name = "BOOL")]
    counter_mb: bool,

    /// Only download files with these extensions (e.g., pdf,pptx). Separate the extensions with commas
    #[arg(long, value_name = "EXTENSIONS", action = ArgAction::Append, allow_hyphen_values = true)]
    include: Vec<String>,

    /// Do not download files with these extensions (e.g., mkv,mp4). Separate the extensions with commas
    #[arg(long, value_name = "EXTENSIONS", action = ArgAction::Append, allow_hyphen_values = true)]
    exclude: Vec<String>,

    /// Ids or names of the courses to be downloaded, enclosed in ", separated by spaces. "all" downloads all courses
    #[arg(long, action = ArgAction::Append, allow_hyphen_values = true)]
    courses: Vec<String>,

    /// Other arguments are ignored
    #[arg(hide = true)]
    ignored: Vec<String>,
}

#[derive(Debug)]
pub struct ProgramArgs {
    pub language: Language,
    pub token: String,
    pub dir: String,
    pub connections: i64,
    pub courses: Vec<String>,
    pub web: bool,
    pub timeline: bool,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub force: bool,
    pub counter_mb: bool,
}

pub fn parse() -> Result<ProgramArgs, Error> {
    from_flags(Flags::parse())
}

fn from_flags(flags: Flags) -> Result<ProgramArgs, Error> {
    let language = match flags.language.to_uppercase().as_str() {
        "ES" => Language::Spanish,
        "EN" => Language::English,
        _ => {
            log!("Unknown language {:?}, using English. The options are ES and EN", flags.language);
            Language::English
        }
    };

    if !flags.token.is_empty() && !is_valid_token(&flags.token) {
        return Err(Error::new("Error getting courses: token is invalid"));
    }

    let connections = if flags.fast {
        -1
    } else if flags.connections == 0 && !flags.dir.is_empty() {
        // With the directory there is nothing important left to ask
        DEFAULT_CONNECTIONS
    } else {
        flags.connections
    };

    let split_all = |values: Vec<String>| values.iter().flat_map(|value| split_list(value)).collect();
    Ok(ProgramArgs {
        language,
        token: flags.token,
        dir: flags.dir,
        connections,
        courses: split_all(flags.courses),
        web: flags.web,
        timeline: flags.timeline,
        include: split_all(flags.include),
        exclude: split_all(flags.exclude),
        force: flags.force,
        counter_mb: flags.counter_mb,
    })
}

/// The token should be a text of more than 20 characters, that matches the regular expression
fn is_valid_token(token: &str) -> bool {
    token.len() > 20 && Regex::new("[a-zA-Z0-9]{20,}").unwrap().is_match(token)
}

/// Splits a list separated by commas. The values that include commas can be enclosed in quotes
fn split_list(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut values = vec![String::new()];
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let value = values.last_mut().unwrap();
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                value.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if value.is_empty() => quoted = true,
            ',' if !quoted => values.push(String::new()),
            _ => value.push(c),
        }
    }
    values
}

impl ProgramArgs {
    pub fn are_missing(&self) -> bool {
        self.dir.is_empty() || self.connections == 0
    }

    /// Asks the user for the directory and the number of simultaneous downloads. Returns false if it was cancelled
    pub fn prompt_missing(&mut self) -> Result<bool, Error> {
        let connections = if self.connections == 0 { DEFAULT_CONNECTIONS } else { self.connections };
        let focused = if self.dir.is_empty() { 0 } else { 1 };
        let mut inputs = [
            TextInput::new(&self.dir, "(current directory)", usize::MAX, 30),
            TextInput::new(&connections.to_string(), "Number of downloads", 3, 5),
        ];
        let accepted = tui::run_form(&mut inputs, focused, true, |fields| {
            vec![
                "Input the save directory and number of simultaneous downloads (-1 means the maximum):".into(),
                String::new(),
                format!(
                    " {}    {}",
                    tui::paint(LABEL_COLOR, &format!("{:<30}", "Directory")),
                    tui::paint(LABEL_COLOR, "Downloads")
                ),
                format!(" {}   {}", fields[0], fields[1]),
                String::new(),
                format!(" {}", tui::paint(HINT_COLOR, "Continue (enter)->")),
            ]
        })
        .map_err(|e| Error::new(e.to_string()))?;
        if !accepted {
            return Ok(false);
        }

        self.dir = inputs[0].value();
        if self.dir.is_empty() {
            self.dir = ".".into();
        }
        self.connections = inputs[1].value().parse().unwrap_or_else(|err| {
            log!("Invalid number of downloads: {err}. Using {DEFAULT_CONNECTIONS} instead");
            DEFAULT_CONNECTIONS
        });
        Ok(true)
    }
}

/// Asks for the cookie, showing how to obtain it. Returns None if it was cancelled
pub fn ask_for_cookie() -> Result<Option<String>, Error> {
    let mut inputs = [TextInput::new("", "AulaGlobal auth cookie", 32, 32)];
    let accepted = tui::run_form(&mut inputs, 0, false, |fields| {
        let mut lines: Vec<String> = "
Token file not found.

You must provide a cookie to obtain the token. To do this:
1. Log into Aula Global through your browser
2. Open the browser's developer tools (F12)
3. Go to the console tab, and run the following command:

   console.log(('; ' + document.cookie).split('; MoodleSessionag=').pop().split(';').shift())
"
        .lines()
        .map(String::from)
        .collect();
        lines.extend([
            String::new(),
            format!(" {}", tui::paint(LABEL_COLOR, "Cookie")),
            format!(" {}", fields[0]),
            String::new(),
            format!(" {}", tui::paint(HINT_COLOR, "Continue (enter)->")),
        ]);
        lines
    })
    .map_err(|e| Error::new(format!("Error starting app: {e}")))?;
    Ok(accepted.then(|| inputs[0].value()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<ProgramArgs, Error> {
        from_flags(Flags::try_parse_from([&["AGDownloader"], args].concat()).unwrap())
    }

    #[test]
    fn default_connections_are_used_with_the_directory() {
        let args = parse(&["--dir", "d"]).unwrap();
        assert_eq!((args.connections, args.are_missing()), (DEFAULT_CONNECTIONS, false));
        assert!(parse(&[]).unwrap().are_missing());
        assert!(parse(&["--p", "3"]).unwrap().are_missing());
        assert_eq!(parse(&["--p", "-1", "--dir=d"]).unwrap().connections, -1);
        assert_eq!(parse(&["--p", "3", "--fast"]).unwrap().connections, -1);
        assert_eq!(parse(&["--p", "3", "--fast=false"]).unwrap().connections, 3);
    }

    #[test]
    fn languages() {
        for (language, want) in
            [("ES", Language::Spanish), ("es", Language::Spanish), ("en", Language::English), ("fr", Language::English)]
        {
            assert_eq!(parse(&["--l", language]).unwrap().language, want);
        }
    }

    #[test]
    fn lists() {
        let args = parse(&[
            "--courses",
            "Redes 12,\"a, b\"",
            "--courses",
            "all",
            "--include",
            "pdf,.zip",
            "--exclude",
            "",
            "--timeline",
            "--counterMB",
        ])
        .unwrap();
        assert_eq!(args.courses, ["Redes 12", "a, b", "all"]);
        assert_eq!(args.include, ["pdf", ".zip"]);
        assert!(args.exclude.is_empty() && args.timeline && args.counter_mb && !args.web);
    }

    #[test]
    fn invalid_tokens_are_rejected() {
        assert!(parse(&["--token", "short"]).is_err());
        assert!(parse(&["--token", "aaaa1111bbbb2222cccc3333dddd4444"]).is_ok());
    }
}
