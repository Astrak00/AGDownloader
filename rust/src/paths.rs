//! Lexical path operations. `Path::join` can't be used with the names given by AulaGlobal, as it discards
//! the base directory if the name starts with a slash.

use std::path::{Component, Path, PathBuf};

/// Joins the parts, ignoring the empty ones and resolving "." and ".."
pub fn join(parts: &[&str]) -> String {
    let mut parts = parts.iter().filter(|part| !part.is_empty());
    let Some(first) = parts.next() else { return String::new() };
    let mut path = PathBuf::new();
    push(&mut path, first, true);
    for part in parts {
        push(&mut path, part, false);
    }
    if path.as_os_str().is_empty() {
        return ".".into();
    }
    path.to_string_lossy().into_owned()
}

fn push(path: &mut PathBuf, part: &str, is_base: bool) {
    for component in Path::new(part).components() {
        match component {
            Component::Normal(name) => path.push(name),
            Component::CurDir => {}
            Component::ParentDir => match path.components().next_back() {
                Some(Component::Normal(_)) => {
                    path.pop();
                }
                Some(Component::RootDir) => {}
                _ => path.push(".."),
            },
            Component::Prefix(_) | Component::RootDir => {
                if is_base {
                    path.push(component);
                }
            }
        }
    }
}

/// Returns the extension of the file, including the dot, or an empty string if it has none
pub fn extension(path: &str) -> &str {
    let name = &path[path.rfind(std::path::is_separator).map_or(0, |i| i + 1)..];
    name.rfind('.').map_or("", |i| &name[i..])
}

/// Replaces the characters that Windows does not allow. The other systems allow all of them
pub fn sanitize(path: &str) -> String {
    if cfg!(windows) { sanitize_for_windows(path) } else { path.to_string() }
}

fn sanitize_for_windows(path: &str) -> String {
    let path = path.replace(['<', '>', ':', '"', '\\', '|', '?', '*'], "_");
    let path = regex::Regex::new(r"\s*_\s*").unwrap().replace_all(&path, "_");
    let path = regex::Regex::new(r"\s+").unwrap().replace_all(&path, "_");
    path.trim().trim_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn join_cleans_the_path() {
        for (parts, want) in [
            (&["dir", "course", "file"][..], "dir/course/file"),
            (&["dir", "/section//part/", "file"], "dir/section/part/file"),
            (&["", "", "file"], "file"),
            (&["/", "..", "a"], "/a"),
            (&[".", "a"], "a"),
            (&["a", ".."], "."),
            (&["../a", "../..", "b"], "../../b"),
        ] {
            assert_eq!(join(parts), want, "{parts:?}");
        }
    }

    #[test]
    fn extension_uses_only_the_name() {
        for (path, want) in [("a/b.tar.gz", ".gz"), ("a.b/c", ""), (".hidden", ".hidden"), ("a.", ".")] {
            assert_eq!(extension(path), want);
        }
    }

    #[test]
    fn windows_names() {
        assert_eq!(sanitize_for_windows("Tema 1: What? * a."), "Tema_1_What__a");
    }
}
