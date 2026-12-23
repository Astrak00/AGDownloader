use std::collections::HashSet;

use futures_util::{StreamExt, stream};
use reqwest::Url;
use serde::Deserialize;

use crate::api::Api;
use crate::courses::{Course, null_as_default};
use crate::error::Error;
use crate::errorlog::ErrorLogger;
use crate::paths;

/// Maximum length in bytes of the name of a section. File systems usually allow 255
const MAX_SECTION_NAME_LENGTH: usize = 200;

/// Limits the courses listed at the same time
const MAX_LISTING_REQUESTS: usize = 16;

const LINKS_FILE_NAME: &str = "links.html";

/// File to be saved
#[derive(Clone, Debug, Default)]
pub struct FileStore {
    pub name: String,
    pub url: String,
    pub path: String,
    /// Name of the resource that contains the file
    pub module: String,
    /// Size in bytes, 0 if AulaGlobal does not know it
    pub size: u64,
    /// Unix time of the last modification in AulaGlobal
    pub time_modified: i64,
    /// Content of the files created by the program, that are not downloaded
    pub content: Option<Vec<u8>>,
}

/// Resource of a course that points to another web page
struct Link {
    section: String,
    name: String,
    url: String,
}

#[derive(Deserialize)]
struct WebSection {
    #[serde(default, deserialize_with = "null_as_default")]
    name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    summary: String,
    #[serde(default, deserialize_with = "null_as_default")]
    modules: Vec<WebModule>,
}

#[derive(Deserialize)]
struct WebModule {
    #[serde(default, deserialize_with = "null_as_default")]
    name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    contents: Vec<WebContent>,
}

#[derive(Deserialize)]
struct WebContent {
    #[serde(default, rename = "type", deserialize_with = "null_as_default")]
    kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    filename: String,
    #[serde(default, deserialize_with = "null_as_default")]
    fileurl: String,
    #[serde(default, deserialize_with = "null_as_default")]
    filesize: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    timemodified: i64,
}

/// Extensions to include or exclude
#[derive(Default)]
pub struct Filters {
    include: HashSet<String>,
    exclude: HashSet<String>,
}

impl Filters {
    pub fn new(include: &[String], exclude: &[String]) -> Self {
        Self { include: extension_set(include), exclude: extension_set(exclude) }
    }

    /// If there are included extensions, the excluded ones are ignored
    fn accept(&self, file_name: &str) -> bool {
        let extension = paths::extension(file_name).to_lowercase();
        let extension = extension.strip_prefix('.').unwrap_or_default();
        if self.include.is_empty() { !self.exclude.contains(extension) } else { self.include.contains(extension) }
    }
}

/// Accepts extensions like "pdf", ".PDF" or "*.pdf"
fn extension_set(extensions: &[String]) -> HashSet<String> {
    extensions
        .iter()
        .map(|extension| extension.trim().to_lowercase().trim_start_matches(['*', '.']).to_string())
        .filter(|extension| !extension.is_empty())
        .collect()
}

/// Returns all the files to download, and the errors of the courses that could not be listed
pub async fn list(
    api: &Api,
    courses: &[Course],
    dir: &str,
    filters: &Filters,
    logger: Option<&ErrorLogger>,
) -> (Vec<FileStore>, Vec<Error>) {
    let mut results: Vec<_> = stream::iter(courses.iter().enumerate())
        .map(|(i, course)| async move { (i, course, list_course(api, course, dir, filters).await) })
        .buffer_unordered(MAX_LISTING_REQUESTS) // The next courses don't have to wait for a slow one
        .collect()
        .await;
    results.sort_by_key(|(i, ..)| *i);

    let (mut files, mut errors) = (Vec::new(), Vec::new());
    for (_, course, result) in results {
        match result {
            Ok(course_files) => files.extend(course_files),
            Err(err) => {
                if let Some(logger) = logger {
                    let details = [("course_id", course.id.as_str()), ("course_name", &course.name)];
                    logger.log("COURSE_CONTENT", &format!("Failed to get content for course: {}", course.name), &err, &details);
                }
                errors.push(err.context(format_args!("error getting content of course {}", course.name)));
            }
        }
    }
    make_paths_unique(&mut files);
    (files, errors)
}

async fn list_course(api: &Api, course: &Course, dir: &str, filters: &Filters) -> Result<Vec<FileStore>, Error> {
    let json = api.get_json("core_course_get_contents", &format!("&courseid={}", course.id)).await?;
    let sections: Option<Vec<WebSection>> =
        serde_json::from_slice(&json).map_err(|e| Error::new(format!("error parsing the course content: {e}")))?;

    // Replace the "/" in the course name to avoid creating subdirectories
    let course_dir = paths::join(&[dir, &course.name.replace('/', "-")]);
    let (mut files, mut links) = (Vec::new(), Vec::new());
    for section in sections.unwrap_or_default() {
        let folder = section_folder(&section);
        for module in section.modules {
            for content in module.contents {
                match content.kind.as_str() {
                    "file" => {
                        let name = paths::join(&[&folder, &paths::sanitize(&content.filename)]);
                        if filters.accept(&name) {
                            files.push(FileStore {
                                url: format!("{}&token={}", content.fileurl, api.token),
                                path: paths::join(&[&course_dir, &name]),
                                name,
                                module: module.name.clone(),
                                size: content.filesize.max(0) as u64,
                                time_modified: content.timemodified,
                                content: None,
                            });
                        }
                    }
                    "url" => links.push(Link { section: section.name.clone(), name: module.name.clone(), url: content.fileurl }),
                    _ => {}
                }
            }
        }
    }
    if !links.is_empty() && filters.accept(LINKS_FILE_NAME) {
        // It is the last one, so a course file with the same name keeps its path
        files.push(links_file(&course.name, &links, &course_dir));
    }
    Ok(files)
}

/// Returns the name of the folder for the files of the section, or an empty string to use the one of the course
fn section_folder(section: &WebSection) -> String {
    let mut name = section.name.clone();
    if name == "General" {
        name.clear();
    }
    if name.starts_with("Topic ") || name.starts_with("Tema ") {
        // The section has a generic name, so use the summary. Keep the generic one if there is no summary,
        // or it is a text too long to be the name of a folder
        let summary = remove_tags(&section.summary);
        if !summary.is_empty() && summary.len() <= MAX_SECTION_NAME_LENGTH {
            name = summary;
        }
    }
    paths::sanitize(&name)
}

fn remove_tags(html: &str) -> String {
    let mut result = String::new();
    let mut in_tag = false;
    for c in html.replace("&nbsp;", " ").chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            '\n' | '\t' | '\r' => {}
            _ if !in_tag => result.push(c),
            _ => {}
        }
    }
    result.trim_matches(' ').to_string()
}

/// Avoids that files with the same name in the same section overwrite each other.
/// The first one keeps its path and the others are saved in a folder with the name of their resource
fn make_paths_unique(files: &mut [FileStore]) {
    // The default file systems of macOS and Windows do not distinguish between upper and lower case
    let original: HashSet<String> = files.iter().map(|file| file.path.to_lowercase()).collect();
    let mut used = HashSet::with_capacity(files.len());

    for file in files {
        if used.insert(file.path.to_lowercase()) {
            continue;
        }
        let name_start = file.path.rfind(std::path::is_separator).map_or(0, |i| i + 1);
        let (mut folder, name) = (file.path[..name_start].to_string(), &file.path[name_start..]);
        let module = file.module.replace('/', "-").split_whitespace().collect::<Vec<_>>().join(" ");
        let module_folder = paths::join(&[&folder, &paths::sanitize(&module)]);
        // The resource usually has the name of its file, and a folder can't have the same path as a file
        if !original.contains(&module_folder.to_lowercase()) && module != "." && module != ".." {
            folder = module_folder;
        }

        let extension = paths::extension(name);
        let stem = name.strip_suffix(extension).unwrap_or(name);
        let mut path = paths::join(&[&folder, name]);
        let mut number = 2;
        while !used.insert(path.to_lowercase()) {
            path = paths::join(&[&folder, &format!("{stem} ({number}){extension}")]);
            number += 1;
        }
        file.path = path;
    }
}

/// Creates a web page with the links of the course, grouped by section
fn links_file(course_name: &str, links: &[Link], course_dir: &str) -> FileStore {
    let title = escape_html(course_name);
    let mut page = format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n</head>\n<body>\n<h1>{title}</h1>\n"
    );
    for section in links.chunk_by(|a, b| a.section == b.section) {
        page += &format!("<h2>{}</h2>\n<ul>\n", escape_html(&section[0].section));
        for link in section {
            let (name, url) = (escape_html(&link.name), escape_html(&link.url));
            page += &if is_web_url(&link.url) {
                format!("<li><a href=\"{url}\">{name}</a></li>\n")
            } else {
                format!("<li>{name}: {url}</li>\n")
            };
        }
        page += "</ul>\n";
    }
    page += "</body>\n</html>\n";

    let content = page.into_bytes();
    FileStore {
        name: LINKS_FILE_NAME.into(),
        path: paths::join(&[course_dir, LINKS_FILE_NAME]),
        module: "links".into(),
        size: content.len() as u64,
        content: Some(content),
        ..Default::default()
    }
}

/// Avoids creating links that execute code, like the ones starting with "javascript:"
fn is_web_url(address: &str) -> bool {
    Url::parse(address).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('\'', "&#39;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&#34;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{ACCESS_ERROR_JSON, FakeServer};

    fn filters(include: &[&str], exclude: &[&str]) -> Filters {
        let strings = |values: &[&str]| values.iter().map(|v| v.to_string()).collect::<Vec<_>>();
        Filters::new(&strings(include), &strings(exclude))
    }

    fn course(name: &str, id: &str) -> Course {
        Course { name: name.into(), id: id.into() }
    }

    #[test]
    fn extension_filters() {
        for (filters, name, want) in [
            (filters(&[], &["mp4"]), "lecture.mp4", false),
            (filters(&[], &["mp4"]), "slides.pdf", true),
            (filters(&["pdf"], &["pdf"]), "slides.pdf", true),
            (filters(&["pdf"], &["pdf"]), "video.mp4", false),
            (filters(&["pdf"], &[]), "SLIDES.PDF", true),
            (filters(&["pdf"], &[]), "Makefile", false),
        ] {
            assert_eq!(filters.accept(name), want, "{name}");
        }
        let set = filters(&["pdf", ".PPTX", " docx", "*.zip", "", " "], &[]).include;
        assert_eq!(set, ["pdf", "pptx", "docx", "zip"].map(String::from).into());
    }

    #[test]
    #[cfg(unix)]
    fn unique_paths() {
        let mut files: Vec<FileStore> = [
            ("course/section/index.html", "First"),
            ("course/section/index.html", "Second/part"),
            ("course/section/INDEX.html", "Second-part"),
            ("course/section/index.html", ".."),
            ("course/section/other.pdf", "Third"),
            ("course/section/other.pdf", "other.pdf"),
        ]
        .map(|(path, module)| FileStore { path: path.into(), module: module.into(), ..Default::default() })
        .into();
        make_paths_unique(&mut files);
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "course/section/index.html",
                "course/section/Second-part/index.html",
                "course/section/Second-part/INDEX (2).html",
                "course/section/index (2).html",
                "course/section/other.pdf",
                "course/section/other (2).pdf",
            ]
        );
    }

    #[tokio::test]
    async fn courses_with_errors_do_not_affect_the_others() {
        const FILES: usize = 250;
        let server = FakeServer::start(|request, _| {
            if request.url().contains("courseid=denied") {
                return FakeServer::ok(ACCESS_ERROR_JSON);
            }
            if request.url().contains("courseid=offline") {
                return FakeServer::interrupted();
            }
            let file = r#"{"type":"file","filename":"a.pdf","fileurl":"https://example.com/a.pdf?forcedownload=1"}"#;
            FakeServer::ok(&format!(r#"[{{"name":"Section","modules":[{{"contents":[{}]}}]}}]"#, vec![file; FILES].join(",")))
        });
        let courses = [course("Denied", "denied"), course("Good", "good"), course("Offline", "offline")];
        let (files, errors) = list(&server.api("SECRET"), &courses, "dir", &Filters::default(), None).await;
        let paths: HashSet<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!((files.len(), paths.len()), (FILES, FILES));
        assert_eq!(files[0].url, "https://example.com/a.pdf?forcedownload=1&token=SECRET");
        assert_eq!(errors.len(), 2);
        assert!(errors.iter().all(|err| !err.to_string().contains("SECRET")), "{errors:?}");
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn section_names() {
        let server = FakeServer::start(|_, _| {
            let long_text = "text ".repeat(100);
            let sections = [("General", ""), ("Tema 1", "<p>Intro</p>"), ("Tema 2", "<p>&nbsp;</p>"), ("Tema 3", &long_text), ("/A/B", "")]
                .map(|(name, summary)| {
                    format!(r#"{{"name":"{name}","summary":"{summary}","modules":[{{"name":"m","contents":[{{"type":"file","filename":"a.pdf","fileurl":"https://x/a?b=1","filesize":null}}]}}]}}"#)
                });
            FakeServer::ok(&format!("[{}]", sections.join(",")))
        });
        let (files, errors) = list(&server.api("token"), &[course("C", "1")], "", &Filters::default(), None).await;
        assert!(errors.is_empty(), "{errors:?}");
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["C/a.pdf", "C/Intro/a.pdf", "C/Tema 2/a.pdf", "C/Tema 3/a.pdf", "C/A/B/a.pdf"]);
    }

    #[test]
    fn links_page() {
        let link = |section: &str, name: &str, url: &str| Link { section: section.into(), name: name.into(), url: url.into() };
        let links = [
            link("Tema 1", "Web & más", "https://example.com/?a=1&b=2"),
            link("Tema 1", "Script", "javascript:alert(1)"),
            link("Tema 2", "Otra", "http://example.com"),
        ];
        let page = String::from_utf8(links_file("Redes <1>", &links, "dir").content.unwrap()).unwrap();
        for want in [
            "<h1>Redes &lt;1&gt;</h1>",
            r#"<a href="https://example.com/?a=1&amp;b=2">Web &amp; más</a>"#,
            r#"<a href="http://example.com">Otra</a>"#,
        ] {
            assert!(page.contains(want), "{page}");
        }
        assert!(!page.contains("href=\"javascript"));
        assert_eq!(page.matches("<h2>Tema 1</h2>").count(), 1);
        assert_eq!((page.matches("<ul>").count(), page.matches("</ul>").count()), (2, 2));
    }
}
