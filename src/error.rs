//! Error types.
//!
//! Design goal (agent tooling): every error carries enough context to let a
//! caller recover or move on without re-running: the file/document/object
//! location when known, plus a machine-friendly wording.
//!
//! Library methods return [`Result`]. `main`-style code can convert into
//! [`anyhow::Error`] (printed by the CLI as `error: <msg>` on stderr).

use std::path::PathBuf;

/// Crate-wide result alias.
pub type Result<T> = std::result::Result<T, Error>;

/// Character offset over a full file (0-based byte offset).
pub type Offset = usize;

/// File the error object came from (codegen documentation handle).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub file: String,
    /// Unity document index (0-based within the file, only counting YAML
    /// documents, not the `%YAML` directives line).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<usize>,
    /// Anchor of the document when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<i64>,
    /// 1-based line number in the source file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

impl Location {
    pub fn for_file(file: impl Into<String>) -> Self {
        Location {
            file: file.into(),
            document: None,
            anchor: None,
            line: None,
        }
    }
}

/// Recoverable issue: parsing could continue past this point.
///
/// Surfaced via `Vec<ScanIssue>` (one per document) rather than `Err` so a
/// 5000-document scene with a single corrupt object block still yields the
/// remaining documents.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ScanIssue {
    /// The document header (`--- !u!<class> &<fileID>` line) was malformed.
    BadDocumentHeader {
        line: usize,
        raw: String,
        note: String,
    },
    /// The YAML parser rejected the document body (bad indentation, stray
    /// `stripped` marker position, YAML syntax error).
    MalformedDocument {
        line: usize,
        note: String,
        /// Byte span of the document within the source (best effort).
        span: Option<(Offset, Offset)>,
    },
}

/// Fatality of a parse operation. `Recoverable` issues never abort parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fatal {
    /// The file could not be read (IO error) or is not decodable text.
    Unreadable,
    /// The file extension is not one of the supported Unity asset types.
    UnsupportedExtension,
    /// The byte content does not look like a Unity YAML file.
    NotUnityYaml,
    /// File is a Unity YAML but every document failed to parse.
    AllDocumentsFailed,
    /// Input decoding failed (invalid UTF-8).
    InvalidUtf8,
}

#[derive(Debug)]
pub enum Error {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    InvalidUtf8 {
        path: PathBuf,
    },
    UnsupportedExtension {
        ext: String,
    },
    /// Unity YAML could not be parsed (line carries the 1-based source line).
    Parse {
        msg: String,
        line: usize,
    },
    /// File did not look like Unity YAML at all.
    NotUnityYaml {
        path: PathBuf,
    },
    BadDocumentHeader {
        line: usize,
        raw: String,
    },
    Json {
        note: String,
    },
    Db {
        note: String,
    },
    /// A recoverable issue list (never returned from parse; stored into
    /// output structures instead).
    Issues(Vec<ScanIssue>),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io { path, source } => write!(f, "{}: {}", path.display(), source),
            Error::InvalidUtf8 { path } => write!(f, "{}: invalid UTF-8", path.display()),
            Error::UnsupportedExtension { ext } => write!(
                f,
                "unsupported extension .{ext} (supported: {})",
                crate::class_names::KNOWN_EXTENSIONS.join(", .")
            ),
            Error::Parse { msg, line } => write!(f, "line {line}: {msg}"),
            Error::NotUnityYaml { path } => write!(f, "{}: not unity yaml", path.display()),
            Error::BadDocumentHeader { line, raw } => {
                write!(f, "line {line}: invalid document header `{raw}`")
            }
            Error::Json { note } => write!(f, "json error: {note}"),
            Error::Db { note } => write!(f, "db error: {note}"),
            Error::Issues(issues) => {
                write!(f, "{} issue(s)", issues.len())
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl Error {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }

    /// `UnsupportedExtension` variant from a filesystem path (uses the file
    /// extension, lowercase, or `<none>` when the file has no extension).
    pub fn unsupported_extension(path: &std::path::Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "<none>".to_string());
        Error::UnsupportedExtension { ext }
    }

    /// Helper for parse failures that carry a line number.
    pub fn parse(msg: String, line: usize) -> Self {
        Error::Parse { msg, line }
    }

    /// Helper for malformed `--- !u!<class> &<anchor>` headers.
    pub fn bad_header(line: usize, raw: String) -> Self {
        Error::BadDocumentHeader { line, raw }
    }

    /// Back-compat constructor used by earlier iterations of the parser.
    pub fn invalid_utf8(path: PathBuf) -> Self {
        Error::InvalidUtf8 { path }
    }

    /// Classify into a fatal-code for CLI JSON output.
    pub fn fatal(&self) -> Fatal {
        match self {
            Error::Io { .. } => Fatal::Unreadable,
            Error::InvalidUtf8 { .. } => Fatal::InvalidUtf8,
            Error::UnsupportedExtension { .. } => Fatal::UnsupportedExtension,
            Error::Parse { .. } | Error::BadDocumentHeader { .. } => Fatal::NotUnityYaml,
            Error::NotUnityYaml { .. } => Fatal::NotUnityYaml,
            _ => Fatal::Unreadable,
        }
    }
}

/// Explicit parse error used by lower layers where typed matching helps.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParseError {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
}

impl ParseError {
    pub fn without_location(message: impl Into<String>) -> Self {
        ParseError {
            message: message.into(),
            location: None,
        }
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.location {
            Some(loc) => write!(f, "{}: {}", loc.file, self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for ParseError {}
