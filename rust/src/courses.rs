use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Deserializer};

use crate::api::Api;
use crate::args::Language;
use crate::error::Error;
use crate::tui::{Color, println_color};

/// Length of the shortest word used to search courses
const MIN_WORD_LENGTH: usize = 4;

const SEMESTERS: [&str; 4] = ["-1C", "-2C", "-1S", "-2S"];

#[derive(Clone, Debug, PartialEq)]
pub struct Course {
    pub name: String,
    pub id: String,
}

/// Moodle uses null for some of the empty values
pub fn null_as_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(deserializer: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

/// Obtains the courses of the user, using the timeline API (current, past, and future courses) or the standard one
pub async fn fetch(api: &Api, timeline: bool, language: Language) -> Result<Vec<Course>, Error> {
    if timeline {
        fetch_by_timeline(api, language).await
    } else {
        // The standard API needs the user ID
        let user = api.user_info_with_retries().await?;
        fetch_enrolled(api, &user.user_id, language).await
    }
}

async fn fetch_enrolled(api: &Api, user_id: &str, language: Language) -> Result<Vec<Course>, Error> {
    #[derive(Deserialize)]
    struct WebCourse {
        id: i64,
        #[serde(default, deserialize_with = "null_as_default")]
        fullname: String,
    }

    println!("Fetching courses from AulaGlobal...");
    let json = api.get_json("core_enrol_get_users_courses", &format!("&userid={user_id}")).await?;
    let courses: Vec<WebCourse> = parse(&json)?;
    Ok(prepare(courses.into_iter().map(|c| (c.id, name_by_language(&c.fullname, language).to_string()))))
}

async fn fetch_by_timeline(api: &Api, language: Language) -> Result<Vec<Course>, Error> {
    #[derive(Deserialize)]
    struct WebCourse {
        id: i64,
        #[serde(default, deserialize_with = "null_as_default")]
        fullnamedisplay: String,
    }
    #[derive(Default, Deserialize)]
    struct Timeline {
        #[serde(default, deserialize_with = "null_as_default")]
        courses: Vec<WebCourse>,
    }

    println!("Fetching all courses (current, past, and future) from AulaGlobal...");
    let json = api.get_json("core_course_get_enrolled_courses_by_timeline_classification", "&classification=all").await?;
    let timeline: Timeline = parse(&json)?;
    Ok(prepare(timeline.courses.into_iter().map(|c| (c.id, name_from_full_display(&c.fullnamedisplay, language).to_string()))))
}

fn parse<'a, T: Default + Deserialize<'a>>(json: &'a [u8]) -> Result<T, Error> {
    let parsed: Option<T> = serde_json::from_slice(json).map_err(|e| Error::new(e.to_string()))?;
    Ok(parsed.unwrap_or_default())
}

/// Leaves the courses ready to be shown and selected
fn prepare(courses: impl Iterator<Item = (i64, String)>) -> Vec<Course> {
    let mut courses: Vec<Course> =
        courses.filter(|(_, name)| !contains_invalid_names(name)).map(|(id, name)| Course { name, id: id.to_string() }).collect();
    make_names_unique(&mut courses);
    courses.sort_by(|a, b| a.name.cmp(&b.name));
    println_color(Color::Green, &format!("Number of courses found: {}", courses.len()));
    courses
}

/// Adds the ID to the courses that share their name (e.g. the same subject in different years), as the name
/// identifies the course when selecting it and is the folder where its files are saved
fn make_names_unique(courses: &mut [Course]) {
    let mut repetitions: HashMap<String, usize> = HashMap::new();
    for course in courses.iter() {
        *repetitions.entry(course.name.clone()).or_default() += 1;
    }
    for course in courses {
        if repetitions[&course.name] > 1 {
            course.name = format!("{} ({})", course.name, course.id);
        }
    }
}

/// Checks if the name is one of the courses that should not be downloaded
fn contains_invalid_names(name: &str) -> bool {
    ["Convenio", "Delegación", "Secretaría", "Student Room", "Sala de Estudiantes", "Bachelor"]
        .iter()
        .any(|invalid| name.contains(invalid))
}

/// The names include both languages. Returns only one of them
fn name_by_language(name: &str, language: Language) -> &str {
    for separator in SEMESTERS {
        if let Some(index) = name.find(separator).filter(|index| *index > 0) {
            let end = index + separator.len();
            return if language == Language::Spanish { &name[..end] } else { &name[end..] };
        }
    }
    for separator in ["Bachelor", "Student", "Convenio-Bilateral s"] {
        if let Some(index) = name.find(separator) {
            return if language == Language::Spanish { &name[..index] } else { &name[index..] };
        }
    }
    name
}

/// Returns the name without the year and semester. The format is "Spanish Name YY/YY-#C English Name YY/YY-S#",
/// e.g. "Tecnología de Computadores 21/22-2C Computer Technology 21/22-S2"
fn name_from_full_display(full: &str, language: Language) -> &str {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(" 2[0-9]").unwrap());
    let before_year = |text: &'static Regex, name| -> Option<usize> { text.find(name).map(|found| found.start()) };

    let Some(spanish_end) = before_year(&YEAR, full) else { return full };
    let english_start =
        SEMESTERS.iter().find_map(|sep| full.find(sep).map(|index| index + sep.len()).filter(|start| *start < full.len()));
    match english_start {
        Some(start) if language == Language::English => {
            let english = &full[start..];
            english[..before_year(&YEAR, english).unwrap_or(english.len())].trim()
        }
        _ => full[..spanish_end].trim(),
    }
}

/// Allows to search ignoring the case and the accents
pub fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            _ => c,
        })
        .collect()
}

/// Finds the courses by ID or name. Each text is first searched as a whole and, if no course has it,
/// as a list of IDs and words separated by spaces
pub fn find(searches: &[String], courses: &[Course]) -> Vec<Course> {
    let mut selected = vec![false; courses.len()];
    for text in searches.iter().map(|text| text.trim()).filter(|text| !text.is_empty()) {
        if text.eq_ignore_ascii_case("all") {
            return courses.to_vec();
        }
        if select_exact(text, courses, &mut selected) || select_containing(text, courses, &mut selected) {
            continue;
        }
        for word in text.split_whitespace() {
            // Words like "de" or "the" would select almost every course
            let is_long_enough = word.chars().count() >= MIN_WORD_LENGTH;
            if !select_exact(word, courses, &mut selected) && !(is_long_enough && select_containing(word, courses, &mut selected))
            {
                println_color(Color::Yellow, &format!("No course matches {word:?}"));
            }
        }
    }
    filter(courses, &selected)
}

pub fn filter(courses: &[Course], selected: &[bool]) -> Vec<Course> {
    courses.iter().zip(selected).filter(|(_, selected)| **selected).map(|(course, _)| course.clone()).collect()
}

/// An exact ID or name selects only that course, although other names contain it
fn select_exact(text: &str, courses: &[Course], selected: &mut [bool]) -> bool {
    match courses.iter().position(|c| c.id == text || c.name == text) {
        Some(index) => {
            selected[index] = true;
            true
        }
        None => false,
    }
}

/// Selects the courses with the text in their name and returns if there were any
fn select_containing(text: &str, courses: &[Course], selected: &mut [bool]) -> bool {
    let search = normalize(text);
    let mut found = false;
    for (course, selected) in courses.iter().zip(selected) {
        if normalize(&course.name).contains(&search) {
            *selected = true;
            found = true;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{ACCESS_ERROR_JSON, FakeServer, INVALID_TOKEN_JSON, SITE_INFO_XML};

    #[test]
    fn find_courses() {
        let courses: Vec<Course> = [
            ("Inteligencia Artificial", "1"),
            ("Redes de Computadores", "2"),
            ("Redes", "3"),
            ("Sistemas Distribuidos", "4"),
            ("Cálculo", "5"),
        ]
        .map(|(name, id)| Course { name: name.into(), id: id.into() })
        .into();
        for (searches, want) in [
            (&["all"][..], &["1", "2", "3", "4", "5"][..]),
            (&["Redes"], &["3"]),
            (&["redes de"], &["2"]),
            (&["4"], &["4"]),
            (&["inteligencia Distribuidos 3"], &["1", "3", "4"]),
            (&["4", " 1"], &["1", "4"]),
            (&["calculo"], &["5"]),
            // Short words don't match
            (&["Teoría de Juegos"], &[]),
            (&["Sistemas", "Distribuidos"], &["4"]),
            (&[""], &[]),
        ] {
            let searches: Vec<String> = searches.iter().map(|s| s.to_string()).collect();
            let found: Vec<String> = find(&searches, &courses).into_iter().map(|c| c.id).collect();
            assert_eq!(found, want, "{searches:?}");
        }
    }

    #[test]
    fn prepare_sorts_and_distinguishes_repeated_names() {
        let courses = [(2, "Redes"), (3, "Cálculo"), (4, "Delegación"), (1, "Redes")].map(|(id, name)| (id, name.to_string()));
        let names: Vec<String> = prepare(courses.into_iter()).into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["Cálculo", "Redes (1)", "Redes (2)"]);
    }

    #[test]
    fn names_by_language() {
        use Language::{English, Spanish};
        let full = "Tecnología de Computadores 21/22-2C Computer Technology 21/22-S2";
        assert_eq!(name_from_full_display(full, Spanish), "Tecnología de Computadores");
        assert_eq!(name_from_full_display(full, English), "Computer Technology");
        assert_eq!(name_from_full_display("Curso 23/24", English), "Curso");
        assert_eq!(name_from_full_display("Curso", Spanish), "Curso");
        assert_eq!(name_by_language("Redes 24/25-1CNetworks 24/25-S1", Spanish), "Redes 24/25-1C");
        assert_eq!(name_by_language("Redes 24/25-1CNetworks 24/25-S1", English), "Networks 24/25-S1");
        assert_eq!(name_by_language("Sala Student Room", English), "Student Room");
    }

    #[tokio::test]
    async fn invalid_token_is_reported_without_retrying() {
        for timeline in [false, true] {
            let server = FakeServer::start(|_, _| FakeServer::ok(INVALID_TOKEN_JSON));
            let err = fetch(&server.api("token"), timeline, Language::Spanish).await.unwrap_err();
            assert!(err.is_invalid_token(), "{err}");
            assert_eq!(server.requests(), 1);
        }
    }

    #[tokio::test]
    async fn course_errors_are_reported() {
        let server = FakeServer::start(|request, _| {
            FakeServer::ok(if request.url().contains("get_site_info") { SITE_INFO_XML } else { ACCESS_ERROR_JSON })
        });
        assert!(fetch(&server.api("token"), false, Language::Spanish).await.is_err());
    }
}
