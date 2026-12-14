//! File names coming from a peer: only plain relative paths that stay
//! inside the destination folder on every OS.
//!
//! A path in an offer is `/`-separated. Every component must be an ordinary
//! file name: no `.`/`..`, no drive letters or roots, no backslashes, no
//! characters Windows forbids, no names Windows reserves (`CON`, `NUL.txt`,
//! `COM1`, ...), no trailing dot or space. When writing, no existing part of
//! the target path may be a symlink.

use std::path::{Path, PathBuf};

/// Longest component, in UTF-8 bytes (common file system limit).
pub const MAX_COMPONENT_BYTES: usize = 255;
/// Deepest folder nesting accepted.
pub const MAX_DEPTH: usize = 32;
/// Longest whole path, in UTF-8 bytes.
pub const MAX_PATH_BYTES: usize = 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PathError {
    #[error("empty file name")]
    Empty,
    #[error("absolute paths are not allowed: {0}")]
    Absolute(String),
    #[error("`.` and `..` are not allowed: {0}")]
    DotSegment(String),
    #[error("character not allowed in a file name: {0}")]
    BadChar(String),
    #[error("name reserved by Windows: {0}")]
    Reserved(String),
    #[error("name ends with a dot or a space: {0}")]
    TrailingDotOrSpace(String),
    #[error("file name or path is too long")]
    TooLong,
    #[error("the destination contains a symbolic link: {0}")]
    Symlink(PathBuf),
}

const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Check one path from a peer and split it into components.
pub fn validate_relative(path: &str) -> Result<Vec<String>, PathError> {
    if path.is_empty() {
        return Err(PathError::Empty);
    }
    if path.len() > MAX_PATH_BYTES {
        return Err(PathError::TooLong);
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(PathError::Absolute(path.into()));
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() > MAX_DEPTH {
        return Err(PathError::TooLong);
    }
    parts.into_iter().map(validate_component).collect()
}

fn validate_component(c: &str) -> Result<String, PathError> {
    if c.is_empty() {
        return Err(PathError::Empty);
    }
    if c == "." || c == ".." {
        return Err(PathError::DotSegment(c.into()));
    }
    if c.len() > MAX_COMPONENT_BYTES {
        return Err(PathError::TooLong);
    }
    // `:` also catches drive letters (`C:`) and NTFS streams (`a:b`).
    if c.chars()
        .any(|ch| ch.is_control() || matches!(ch, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err(PathError::BadChar(c.into()));
    }
    if c.ends_with('.') || c.ends_with(' ') {
        return Err(PathError::TrailingDotOrSpace(c.into()));
    }
    // Windows reserves these with any extension (`nul.txt`) and trailing
    // spaces before the dot (`CON .txt`).
    let stem = c.split('.').next().unwrap_or("").trim_end();
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        return Err(PathError::Reserved(c.into()));
    }
    Ok(c.to_owned())
}

/// Join validated components under `root`, refusing if any part of the
/// result that already exists (below `root`) is a symlink.
pub fn safe_join(root: &Path, parts: &[String]) -> Result<PathBuf, PathError> {
    let mut p = root.to_path_buf();
    for part in parts {
        p.push(part);
        if let Ok(meta) = std::fs::symlink_metadata(&p)
            && meta.file_type().is_symlink()
        {
            return Err(PathError::Symlink(p));
        }
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_paths_pass() {
        for ok in [
            "report.pdf",
            "รายงาน Q4.xlsx",
            "folder/sub/file.txt",
            ".hidden",
            "a..b",
            "con-call.txt",
            "COM10",
            "LPT0.log",
        ] {
            assert!(validate_relative(ok).is_ok(), "{ok}");
        }
        assert_eq!(validate_relative("a/b/c.txt").unwrap(), ["a", "b", "c.txt"]);
    }

    #[test]
    fn dangerous_names_are_refused() {
        type Expect = fn(&PathError) -> bool;
        let cases: &[(&str, Expect)] = &[
            ("../../startup/evil.exe", |e| {
                matches!(e, PathError::DotSegment(_))
            }),
            ("folder/../../x", |e| matches!(e, PathError::DotSegment(_))),
            ("./x", |e| matches!(e, PathError::DotSegment(_))),
            ("..", |e| matches!(e, PathError::DotSegment(_))),
            ("/etc/passwd", |e| matches!(e, PathError::Absolute(_))),
            ("\\\\server\\share\\x", |e| {
                matches!(e, PathError::Absolute(_))
            }),
            ("C:\\Windows\\evil.dll", |e| {
                matches!(e, PathError::BadChar(_))
            }),
            ("C:/Windows/evil.dll", |e| {
                matches!(e, PathError::BadChar(_))
            }),
            ("folder\\..\\..\\evil", |e| {
                matches!(e, PathError::BadChar(_))
            }),
            ("file.txt:hidden", |e| matches!(e, PathError::BadChar(_))),
            ("a\u{0}b", |e| matches!(e, PathError::BadChar(_))),
            ("new\nline", |e| matches!(e, PathError::BadChar(_))),
            ("what?.txt", |e| matches!(e, PathError::BadChar(_))),
            ("CON", |e| matches!(e, PathError::Reserved(_))),
            ("nul.txt", |e| matches!(e, PathError::Reserved(_))),
            ("folder/Com1.tar.gz", |e| {
                matches!(e, PathError::Reserved(_))
            }),
            ("LPT9", |e| matches!(e, PathError::Reserved(_))),
            ("aux .txt", |e| matches!(e, PathError::Reserved(_))),
            ("trailing.", |e| {
                matches!(e, PathError::TrailingDotOrSpace(_))
            }),
            ("trailing ", |e| {
                matches!(e, PathError::TrailingDotOrSpace(_))
            }),
            ("", |e| matches!(e, PathError::Empty)),
            ("a//b", |e| matches!(e, PathError::Empty)),
            ("a/", |e| matches!(e, PathError::Empty)),
        ];
        for (path, expect) in cases {
            let err = validate_relative(path).unwrap_err();
            assert!(expect(&err), "{path:?} gave {err:?}");
        }
        let long = "x".repeat(MAX_COMPONENT_BYTES + 1);
        assert_eq!(validate_relative(&long), Err(PathError::TooLong));
        let deep = vec!["d"; MAX_DEPTH + 1].join("/");
        assert_eq!(validate_relative(&deep), Err(PathError::TooLong));
    }

    #[test]
    fn symlinks_in_the_destination_are_refused() {
        let root = std::env::temp_dir().join(format!("mymsg-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("real")).unwrap();
        assert!(safe_join(&root, &["real".into(), "f.txt".into()]).is_ok());

        let target = std::env::temp_dir();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&target, root.join("link")).is_ok();
        // A symlink needs Developer Mode; a junction (which redirects just
        // the same) does not.
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(&target, root.join("link")).is_ok()
            || std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(root.join("link"))
                .arg(&target)
                .output()
                .is_ok_and(|o| o.status.success());
        if made {
            assert!(matches!(
                safe_join(&root, &["link".into(), "evil.exe".into()]),
                Err(PathError::Symlink(_))
            ));
        } else {
            // Windows without Developer Mode cannot create symlinks; the
            // check is still exercised on the CI's Linux and macOS runners.
            eprintln!("symlink not created on this machine; skipped");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
