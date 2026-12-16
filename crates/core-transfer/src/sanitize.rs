use crate::TransferError;
use std::path::{Component, Path, PathBuf};

const WINDOWS_RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const FORBIDDEN_CHARS: &[char] = &['<', '>', ':', '"', '|', '?', '*'];

/// Strictly sanitizes an untrusted relative path received from a remote peer.
/// Blocks path traversal (`..`), absolute paths, drive prefixes, UNC paths, NUL bytes,
/// invalid Windows characters, and reserved Windows device names.
pub fn sanitize_relative_path(raw: &str) -> Result<PathBuf, TransferError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(TransferError::InvalidPath(raw.to_string()));
    }

    // Reject leading slashes or UNC paths or Windows drive prefixes like `C:...`
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(TransferError::InvalidPath(raw.to_string()));
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(TransferError::InvalidPath(raw.to_string()));
    }

    let normalized = raw.replace('\\', "/");
    let mut clean = PathBuf::new();

    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(TransferError::InvalidPath(raw.to_string()));
        }
        if segment.ends_with('.') || segment.ends_with(' ') {
            return Err(TransferError::InvalidPath(raw.to_string()));
        }
        if segment
            .chars()
            .any(|c| c.is_control() || FORBIDDEN_CHARS.contains(&c))
        {
            return Err(TransferError::InvalidPath(raw.to_string()));
        }

        let stem = segment.split('.').next().unwrap_or(segment);
        if WINDOWS_RESERVED
            .iter()
            .any(|r| r.eq_ignore_ascii_case(stem))
        {
            return Err(TransferError::InvalidPath(raw.to_string()));
        }

        clean.push(segment);
    }

    // Double-check using std::path::Path components
    if clean.as_os_str().is_empty()
        || clean
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(TransferError::InvalidPath(raw.to_string()));
    }

    Ok(clean)
}

/// Returns a non-colliding destination path under `base_dir` by appending ` (1)`, ` (2)`, etc.
pub fn unique_dest_path(base_dir: &Path, rel: &Path) -> PathBuf {
    let candidate = base_dir.join(rel);
    if !candidate.exists() {
        return candidate;
    }

    let parent = candidate.parent().unwrap_or(base_dir);
    let stem = candidate
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = candidate.extension().and_then(|s| s.to_str());

    for n in 1..10_000u32 {
        let filename = match ext {
            Some(e) => format!("{} ({}).{}", stem, n, e),
            None => format!("{} ({})", stem, n),
        };
        let next = parent.join(filename);
        if !next.exists() {
            return next;
        }
    }

    parent.join(format!("{}-{}", stem, uuid::Uuid::new_v4().simple()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_clean_nested_paths() {
        let p = sanitize_relative_path("photos/2026/vacation.jpg").unwrap();
        assert_eq!(p, PathBuf::from("photos").join("2026").join("vacation.jpg"));

        let p2 = sanitize_relative_path(r"docs\report.pdf").unwrap();
        assert_eq!(p2, PathBuf::from("docs").join("report.pdf"));
    }

    #[test]
    fn blocks_path_traversal_and_absolute_paths() {
        let malicious = [
            "../secret.txt",
            "folder/../../Windows/win.ini",
            r"..\evil.exe",
            r"C:\Windows\System32\cmd.exe",
            "D:drive-relative.txt",
            "/etc/passwd",
            r"\\server\share\file.txt",
            "dir//empty.txt",
            "dir/./file.txt",
            "CON.txt",
            "nested/nul.log",
            "bad:name.txt",
            "bad*name.txt",
            "trailing-dot.",
            "trailing-space ",
            "",
        ];
        for bad in malicious {
            assert!(
                sanitize_relative_path(bad).is_err(),
                "expected '{}' to be rejected",
                bad
            );
        }
    }
}
