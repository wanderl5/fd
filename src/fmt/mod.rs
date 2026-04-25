mod input;

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::fmt::{self, Display, Formatter};
use std::fs::FileType;
use std::path::{Component, Path, Prefix};
use std::sync::OnceLock;

#[cfg(any(unix, target_os = "redox"))]
use std::os::unix::fs::FileTypeExt;

#[cfg(any(unix, target_os = "redox"))]
extern crate libc;

use aho_corasick::AhoCorasick;

use self::input::{basename, dirname, remove_extension};

/// Designates what should be written to a buffer
///
/// Each `Token` contains either text, or a placeholder variant, which will be used to generate
/// commands after all tokens for a given command template have been collected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Placeholder,
    Basename,
    Parent,
    NoExt,
    BasenameNoExt,
    Size,
    Type,
    Mtime,
    Text(String),
}

impl Display for Token {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match *self {
            Token::Placeholder => f.write_str("{}")?,
            Token::Basename => f.write_str("{/}")?,
            Token::Parent => f.write_str("{//}")?,
            Token::NoExt => f.write_str("{.}")?,
            Token::BasenameNoExt => f.write_str("{/.}")?,
            Token::Size => f.write_str("{size}")?,
            Token::Type => f.write_str("{type}")?,
            Token::Mtime => f.write_str("{mtime}")?,
            Token::Text(ref string) => f.write_str(string)?,
        }
        Ok(())
    }
}

/// A parsed format string
///
/// This is either a collection of `Token`s including at least one placeholder variant,
/// or a fixed text.
#[derive(Clone, Debug, PartialEq)]
pub enum FormatTemplate {
    Tokens(Vec<Token>),
    Text(String),
}

static PLACEHOLDERS: OnceLock<AhoCorasick> = OnceLock::new();

impl FormatTemplate {
    pub fn has_tokens(&self) -> bool {
        matches!(self, FormatTemplate::Tokens(_))
    }

    pub fn parse(fmt: &str) -> Self {
        // NOTE: we assume that { and } have the same length
        const BRACE_LEN: usize = '{'.len_utf8();
        let mut tokens = Vec::new();
        let mut remaining = fmt;
        let mut buf = String::new();
        let placeholders = PLACEHOLDERS.get_or_init(|| {
            AhoCorasick::new(["{{", "}}", "{}", "{/}", "{//}", "{.}", "{/.}", "{size}", "{type}", "{mtime}"]).unwrap()
        });
        while let Some(m) = placeholders.find(remaining) {
            match m.pattern().as_u32() {
                0 | 1 => {
                    // we found an escaped {{ or }}, so add
                    // everything up to the first char to the buffer
                    // then skip the second one.
                    buf += &remaining[..m.start() + BRACE_LEN];
                    remaining = &remaining[m.end()..];
                }
                id if !remaining[m.end()..].starts_with('}') => {
                    buf += &remaining[..m.start()];
                    if !buf.is_empty() {
                        tokens.push(Token::Text(std::mem::take(&mut buf)));
                    }
                    tokens.push(token_from_pattern_id(id));
                    remaining = &remaining[m.end()..];
                }
                _ => {
                    // We got a normal pattern, but the final "}"
                    // is escaped, so add up to that to the buffer, then
                    // skip the final }
                    buf += &remaining[..m.end()];
                    remaining = &remaining[m.end() + BRACE_LEN..];
                }
            }
        }
        // Add the rest of the string to the buffer, and add the final buffer to the tokens
        if !remaining.is_empty() {
            buf += remaining;
        }
        if tokens.is_empty() {
            // No placeholders were found, so just return the text
            return FormatTemplate::Text(buf);
        }
        // Add final text segment
        if !buf.is_empty() {
            tokens.push(Token::Text(buf));
        }
        debug_assert!(!tokens.is_empty());
        FormatTemplate::Tokens(tokens)
    }

    /// Generate a result string from this template. If path_separator is Some, then it will replace
    /// the path separator in all placeholder tokens. Fixed text and tokens are not affected by
    /// path separator substitution.
    pub fn generate(&self, path: impl AsRef<Path>, path_separator: Option<&str>) -> OsString {
        use Token::*;
        let path = path.as_ref();

        match *self {
            Self::Tokens(ref tokens) => {
                let mut s = OsString::new();
                for token in tokens {
                    match token {
                        Basename => s.push(Self::replace_separator(basename(path), path_separator)),
                        BasenameNoExt => s.push(Self::replace_separator(
                            &remove_extension(basename(path).as_ref()),
                            path_separator,
                        )),
                        NoExt => s.push(Self::replace_separator(
                            &remove_extension(path),
                            path_separator,
                        )),
                        Parent => s.push(Self::replace_separator(&dirname(path), path_separator)),
                        Placeholder => {
                            s.push(Self::replace_separator(path.as_ref(), path_separator))
                        }
                        Size => s.push(Self::get_file_size(path)),
                        Type => s.push(Self::get_file_type(path)),
                        Mtime => s.push(Self::get_file_mtime(path)),
                        Text(string) => s.push(string),
                    }
                }
                s
            }
            Self::Text(ref text) => OsString::from(text),
        }
    }

    /// Get file size in bytes as string, empty if metadata not available
    fn get_file_size(path: &Path) -> OsString {
        match path.metadata() {
            Ok(metadata) => OsString::from(metadata.len().to_string()),
            Err(_) => OsString::new(),
        }
    }

    /// Get file type as string, unknown if type not determinable
    fn get_file_type(path: &Path) -> OsString {
        match path.symlink_metadata() {
            Ok(metadata) => {
                let file_type = metadata.file_type();
                if file_type.is_file() {
                    OsString::from("file")
                } else if file_type.is_dir() {
                    OsString::from("directory")
                } else if file_type.is_symlink() {
                    OsString::from("symlink")
                } else if Self::is_block_device(&file_type) {
                    OsString::from("block-device")
                } else if Self::is_char_device(&file_type) {
                    OsString::from("char-device")
                } else if Self::is_pipe(&file_type) {
                    OsString::from("pipe")
                } else if Self::is_socket(&file_type) {
                    OsString::from("socket")
                } else {
                    OsString::from("unknown")
                }
            }
            Err(_) => OsString::from("unknown"),
        }
    }

    /// Get file modification time as ISO 8601 string, empty if not available
    fn get_file_mtime(path: &Path) -> OsString {
        match path.metadata() {
            Ok(metadata) => match metadata.modified() {
                Ok(time) => {
                    // Use jiff to handle time formatting in local timezone
                    use jiff::{Timestamp, Zoned};
                    let zoned = Zoned::try_from(time).unwrap_or_default();
                    let timestamp: Timestamp = zoned.into();
                    let date_time_str = timestamp.to_string();
                    
                    // Extract just the date and time part (YYYY-MM-DDTHH:MM:SS)
                    // Handle different formats: with timezone offset or 'Z'
                    let local_format = date_time_str.split_once(|c| c == '+' || c == '-').unwrap_or((&date_time_str, "")).0;
                    let local_format = local_format.strip_suffix('Z').unwrap_or(local_format);
                    
                    // Ensure format is exactly YYYY-MM-DDTHH:MM:SS
                    let mut parts = local_format.split('.');
                    let main_part = parts.next().unwrap_or(local_format);
                    
                    OsString::from(main_part)
                }
                Err(_) => OsString::new(),
            },
            Err(_) => OsString::new(),
        }
    }

    #[cfg(any(unix, target_os = "redox"))]
    fn is_block_device(ft: &FileType) -> bool {
        ft.is_block_device()
    }

    #[cfg(windows)]
    fn is_block_device(_: &FileType) -> bool {
        false
    }

    #[cfg(any(unix, target_os = "redox"))]
    fn is_char_device(ft: &FileType) -> bool {
        ft.is_char_device()
    }

    #[cfg(windows)]
    fn is_char_device(_: &FileType) -> bool {
        false
    }

    #[cfg(any(unix, target_os = "redox"))]
    fn is_socket(ft: &FileType) -> bool {
        ft.is_socket()
    }

    #[cfg(windows)]
    fn is_socket(_: &FileType) -> bool {
        false
    }

    #[cfg(any(unix, target_os = "redox"))]
    fn is_pipe(ft: &FileType) -> bool {
        ft.is_fifo()
    }

    #[cfg(windows)]
    fn is_pipe(_: &FileType) -> bool {
        false
    }

    /// Replace the path separator in the input with the custom separator string. If path_separator
    /// is None, simply return a borrowed Cow<OsStr> of the input. Otherwise, the input is
    /// interpreted as a Path and its components are iterated through and re-joined into a new
    /// OsString.
    fn replace_separator<'a>(path: &'a OsStr, path_separator: Option<&str>) -> Cow<'a, OsStr> {
        // fast-path - no replacement necessary
        if path_separator.is_none() {
            return Cow::Borrowed(path);
        }

        let path_separator = path_separator.unwrap();
        let mut out = OsString::with_capacity(path.len());
        let mut components = Path::new(path).components().peekable();

        while let Some(comp) = components.next() {
            match comp {
                // Absolute paths on Windows are tricky.  A Prefix component is usually a drive
                // letter or UNC path, and is usually followed by RootDir. There are also
                // "verbatim" prefixes beginning with "\\?\" that skip normalization. We choose to
                // ignore verbatim path prefixes here because they're very rare, might be
                // impossible to reach here, and there's no good way to deal with them. If users
                // are doing something advanced involving verbatim windows paths, they can do their
                // own output filtering with a tool like sed.
                Component::Prefix(prefix) => {
                    if let Prefix::UNC(server, share) = prefix.kind() {
                        // Prefix::UNC is a parsed version of '\\server\share'
                        out.push(path_separator);
                        out.push(path_separator);
                        out.push(server);
                        out.push(path_separator);
                        out.push(share);
                    } else {
                        // All other Windows prefix types are rendered as-is. This results in e.g. "C:" for
                        // drive letters. DeviceNS and Verbatim* prefixes won't have backslashes converted,
                        // but they're not returned by directories fd can search anyway so we don't worry
                        // about them.
                        out.push(comp.as_os_str());
                    }
                }

                // Root directory is always replaced with the custom separator.
                Component::RootDir => out.push(path_separator),

                // Everything else is joined normally, with a trailing separator if we're not last
                _ => {
                    out.push(comp.as_os_str());
                    if components.peek().is_some() {
                        out.push(path_separator);
                    }
                }
            }
        }
        Cow::Owned(out)
    }
}

// Convert the id from an aho-corasick match to the
// appropriate token
fn token_from_pattern_id(id: u32) -> Token {
    use Token::*;
    match id {
        2 => Placeholder,
        3 => Basename,
        4 => Parent,
        5 => NoExt,
        6 => BasenameNoExt,
        7 => Size,
        8 => Type,
        9 => Mtime,
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod fmt_tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn parse_no_placeholders() {
        let templ = FormatTemplate::parse("This string has no placeholders");
        assert_eq!(
            templ,
            FormatTemplate::Text("This string has no placeholders".into())
        );
    }

    #[test]
    fn parse_only_brace_escapes() {
        let templ = FormatTemplate::parse("This string only has escapes like {{ and }}");
        assert_eq!(
            templ,
            FormatTemplate::Text("This string only has escapes like { and }".into())
        );
    }

    #[test]
    fn all_placeholders() {
        use Token::*;

        let templ = FormatTemplate::parse(
            "{{path={} \
            basename={/} \
            parent={//} \
            noExt={.} \
            basenameNoExt={/.} \
            size={size} \
            type={type} \
            mtime={mtime} \
            }}",
        );
        assert_eq!(
            templ,
            FormatTemplate::Tokens(vec![
                Text("{path=".into()),
                Placeholder,
                Text(" basename=".into()),
                Basename,
                Text(" parent=".into()),
                Parent,
                Text(" noExt=".into()),
                NoExt,
                Text(" basenameNoExt=".into()),
                BasenameNoExt,
                Text(" size=".into()),
                Size,
                Text(" type=".into()),
                Type,
                Text(" mtime=".into()),
                Mtime,
                Text(" }".into()),
            ])
        );

        let mut path = PathBuf::new();
        path.push("a");
        path.push("folder");
        path.push("file.txt");

        let expanded = templ.generate(&path, Some("/")).into_string().unwrap();
        // Check that the string contains the expected parts
        assert!(expanded.contains("path=a/folder/file.txt"));
        assert!(expanded.contains("basename=file.txt"));
        assert!(expanded.contains("parent=a/folder"));
        assert!(expanded.contains("noExt=a/folder/file"));
        assert!(expanded.contains("basenameNoExt=file"));
        assert!(expanded.contains("size="));
        // For non-existent paths, type will be "unknown"
        assert!(expanded.contains("type=unknown"));
        assert!(expanded.contains("mtime="));
    }

    #[test]
    fn test_metadata_placeholders() {

        // Test size placeholder
        let size_templ = FormatTemplate::parse("size={size}");
        let mut path = PathBuf::new();
        path.push("test_file.txt");
        // Create a test file
        std::fs::write(&path, "test content").unwrap();
        let size_result = size_templ.generate(&path, None).into_string().unwrap();
        assert!(size_result.starts_with("size="));
        assert!(!size_result.ends_with("size=")); // Should have a size value
        std::fs::remove_file(&path).unwrap();

        // Test type placeholder
        let type_templ = FormatTemplate::parse("type={type}");
        // Test file type
        std::fs::write(&path, "test content").unwrap();
        let file_type_result = type_templ.generate(&path, None).into_string().unwrap();
        assert_eq!(file_type_result, "type=file");
        std::fs::remove_file(&path).unwrap();

        // Test directory type
        let dir_path = PathBuf::from("test_dir");
        std::fs::create_dir(&dir_path).unwrap();
        let dir_type_result = type_templ.generate(&dir_path, None).into_string().unwrap();
        assert_eq!(dir_type_result, "type=directory");
        std::fs::remove_dir(&dir_path).unwrap();

        // Test mtime placeholder
        let mtime_templ = FormatTemplate::parse("mtime={mtime}");
        std::fs::write(&path, "test content").unwrap();
        let mtime_result = mtime_templ.generate(&path, None).into_string().unwrap();
        assert!(mtime_result.starts_with("mtime="));
        assert!(!mtime_result.ends_with("mtime=")); // Should have a time value
        std::fs::remove_file(&path).unwrap();
    }
}
