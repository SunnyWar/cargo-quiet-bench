#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorMode {
    #[default]
    Auto,
    Always,
    Never,
}

impl ColorMode {
    pub fn enabled(self, terminal: bool, no_color: bool, force: bool) -> bool {
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Auto => !no_color && (force || terminal),
        }
    }
}

#[derive(Clone, Copy)]
pub enum Palette {
    Failure,
    Warning,
    Success,
    Metadata,
}

impl Palette {
    pub fn paint(self, text: &str, enabled: bool) -> String {
        if !enabled {
            return text.to_owned();
        }
        let code = match self {
            Self::Failure => "1;31",
            Self::Warning => "33",
            Self::Success => "32",
            Self::Metadata => "2;37",
        };
        format!("\x1b[{code}m{text}\x1b[0m")
    }
}

pub fn strip_ansi(line: &str) -> String {
    let mut chars = line.chars().peekable();
    let mut clean = String::new();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            clean.push(ch);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for ch in chars.by_ref() {
                    if ('@'..='~').contains(&ch) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(ch) = chars.next() {
                    if ch == '\u{7}' {
                        break;
                    }
                    if ch == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    clean
}

pub(crate) fn diagnostic_palette(line: &str) -> Option<Palette> {
    let lower = line.to_lowercase();
    if lower.contains("error:")
        || lower.contains("error[")
        || lower.contains("panicked")
        || lower.contains("panic:")
        || lower.contains("failed")
        || lower.contains("regressed")
        || lower.contains("assertion")
        || lower.contains("failures:")
    {
        Some(Palette::Failure)
    } else if lower.contains("warning:")
        || lower.contains("warning[")
        || lower.contains("outlier")
        || lower.contains("ignored")
        || lower.contains("skipped")
    {
        Some(Palette::Warning)
    } else if lower.contains("improved")
        || (line.starts_with("test ") && line.trim_end().ends_with(" ... ok"))
    {
        Some(Palette::Success)
    } else if line.contains("bench:")
        || line.contains("time:")
        || line.trim_start().starts_with("Compiling ")
        || line.trim_start().starts_with("Finished ")
    {
        Some(Palette::Metadata)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eligibility_is_per_stream_and_respects_overrides() {
        assert!(ColorMode::Auto.enabled(true, false, false));
        assert!(!ColorMode::Auto.enabled(false, false, false));
        assert!(!ColorMode::Auto.enabled(true, true, true));
        assert!(ColorMode::Auto.enabled(false, false, true));
        assert!(ColorMode::Always.enabled(false, true, false));
        assert!(!ColorMode::Never.enabled(true, false, true));
    }

    #[test]
    fn matching_strips_ansi_but_display_preserves_it() {
        let text = "\x1b[33mtest skip ... ignored\x1b[0m";
        assert_eq!(strip_ansi(text), "test skip ... ignored");
        assert_eq!(Palette::Warning.paint(text, false), text);
        assert!(Palette::Failure.paint(text, true).contains(text));
        assert_eq!(
            strip_ansi("\x1b]8;;https://example.org\x1b\\link\x1b]8;;\x07"),
            "link"
        );
    }
}
