use std::ffi::OsString;

pub const HELP: &str = "\
Usage: cargo quiet-bench [WRAPPER OPTIONS] [CARGO BENCH OPTIONS] [-- HARNESS OPTIONS]

Wrapper options (before --):
    --hide-skipped   Hide ignored tests and their indented skip reasons
    --compact        Hide successful test/progress lines; keep target summaries
    --summary-only   Hide known harness progress and per-target summaries
    --json           Write one JSON summary to stdout; route live output to stderr
    --help           Show this help (use cargo bench --help for Cargo options)

All other arguments, including -- itself, are forwarded unchanged to cargo bench.
CARGO_QUIET_BENCH_HIDE_SKIPPED accepts 1/true or 0/false.
Unknown harness output and diagnostics are always retained.";

#[derive(Debug, Default)]
pub struct Options {
    pub hide_skipped: bool,
    pub compact: bool,
    pub summary_only: bool,
    pub json: bool,
    pub help: bool,
    pub forwarded: Vec<OsString>,
}

impl Options {
    pub fn parse(
        args: impl IntoIterator<Item = OsString>,
        hide_skipped_env: Option<OsString>,
    ) -> Result<Self, String> {
        let mut options = Self::default();
        if let Some(value) = hide_skipped_env {
            options.hide_skipped = match value.to_str() {
                Some("1" | "true") => true,
                Some("0" | "false") => false,
                _ => return Err("CARGO_QUIET_BENCH_HIDE_SKIPPED must be 1/true or 0/false".into()),
            };
        }
        let mut args = args.into_iter().peekable();
        // Cargo includes the subcommand name when invoking cargo-quiet-bench.
        if args.peek().is_some_and(|arg| arg == "quiet-bench") {
            args.next();
        }
        let mut passthrough = false;
        let mut cargo_value = false;
        for arg in args {
            if passthrough || cargo_value {
                options.forwarded.push(arg);
                cargo_value = false;
                continue;
            }
            match arg.to_str() {
                Some("--") => {
                    passthrough = true;
                    options.forwarded.push(arg);
                }
                Some("--hide-skipped") => options.hide_skipped = true,
                Some("--compact") => options.compact = true,
                Some("--summary-only") => options.summary_only = true,
                Some("--json") => options.json = true,
                Some("--help" | "-h") => options.help = true,
                _ => {
                    // Do not interpret Cargo option values as wrapper flags.
                    cargo_value = matches!(
                        arg.to_str(),
                        Some(
                            "-p" | "--package"
                                | "--exclude"
                                | "--manifest-path"
                                | "--features"
                                | "-F"
                                | "--target"
                                | "--target-dir"
                                | "--profile"
                                | "--bench"
                                | "--bin"
                                | "--example"
                                | "--test"
                                | "--jobs"
                                | "-j"
                                | "--color"
                                | "--config"
                                | "--message-format"
                                | "--lockfile-path"
                                | "--artifact-dir"
                                | "-Z"
                        )
                    );
                    options.forwarded.push(arg);
                }
            }
        }
        Ok(options)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub passed: u64,
    pub failed: u64,
    pub skipped: u64,
    pub measured: u64,
    pub filtered_out: u64,
}

impl Counts {
    pub fn total(self) -> u64 {
        self.passed + self.failed + self.measured
    }

    fn add(&mut self, other: Self) {
        self.passed += other.passed;
        self.failed += other.failed;
        self.skipped += other.skipped;
        self.measured += other.measured;
        self.filtered_out += other.filtered_out;
    }

    pub fn summary(self, elapsed_ms: u128, exit_code: i32, json: bool) -> String {
        if json {
            format!(
                "{{\"total\":{},\"passed\":{},\"failed\":{},\"skipped\":{},\"measured\":{},\"filtered_out\":{},\"elapsed_ms\":{},\"exit_code\":{}}}\n",
                self.total(),
                self.passed,
                self.failed,
                self.skipped,
                self.measured,
                self.filtered_out,
                elapsed_ms,
                exit_code
            )
        } else {
            format!(
                "\nSummary: {} ran, {} passed, {} failed, {} skipped, {} measured, {} filtered out; {} ms; exit {}\n",
                self.total(),
                self.passed,
                self.failed,
                self.skipped,
                self.measured,
                self.filtered_out,
                elapsed_ms,
                exit_code
            )
        }
    }
}

// Strip CSI (including colors) and OSC (including hyperlinks) for matching only.
// The original bytes are retained for display.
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

fn result_counts(line: &str) -> Option<Counts> {
    let rest = line.strip_prefix("test result: ")?;
    let (_, counts) = rest.split_once(". ")?;
    let mut result = Counts::default();
    let mut seen = 0;
    for field in counts.split(';') {
        let field = field.trim();
        let Some((number, label)) = field.split_once(' ') else {
            continue;
        };
        let destination = match label {
            "passed" => &mut result.passed,
            "failed" => &mut result.failed,
            "ignored" => &mut result.skipped,
            "measured" => &mut result.measured,
            "filtered out" => &mut result.filtered_out,
            _ => continue,
        };
        *destination = number.parse().ok()?;
        seen += 1;
    }
    (seen == 5).then_some(result)
}

pub struct Filter {
    pub counts: Counts,
    observed: Counts,
    hidden: Vec<Vec<u8>>,
    skip_reason: bool,
    hide_skipped: bool,
    compact: bool,
    summary_only: bool,
}

impl Filter {
    pub fn new(options: &Options) -> Self {
        Self {
            counts: Counts::default(),
            observed: Counts::default(),
            hidden: Vec::new(),
            skip_reason: false,
            hide_skipped: options.hide_skipped,
            compact: options.compact,
            summary_only: options.summary_only,
        }
    }

    pub fn line(&mut self, original: Vec<u8>) -> Vec<Vec<u8>> {
        let text = strip_ansi(&String::from_utf8_lossy(&original));
        let line = text.trim_end();
        if let Some(counts) = result_counts(line) {
            self.counts.add(counts);
            self.observed = Counts::default();
            self.skip_reason = false;
            let mut output = if counts.failed > 0 {
                std::mem::take(&mut self.hidden)
            } else {
                self.hidden.clear();
                Vec::new()
            };
            if !self.summary_only || counts.failed > 0 {
                output.push(original);
            }
            return output;
        }
        let indented_reason =
            self.skip_reason && line.starts_with(char::is_whitespace) && !line.trim().is_empty();
        self.skip_reason = false;
        let mut suppress = indented_reason;
        if let Some((_, status)) = line
            .strip_prefix("test ")
            .and_then(|test| test.rsplit_once(" ... "))
        {
            let ignored = status == "ignored" || status.starts_with("ignored,");
            let success = status == "ok" || status.starts_with("bench:");
            if ignored {
                self.observed.skipped += 1;
            } else if status == "ok" {
                self.observed.passed += 1;
            } else if status.starts_with("bench:") {
                self.observed.measured += 1;
            } else if status == "FAILED" {
                self.observed.failed += 1;
            }
            suppress = (ignored && (self.hide_skipped || self.compact || self.summary_only))
                || (success && (self.compact || self.summary_only));
            self.skip_reason = ignored && suppress;
        } else if (self.compact || self.summary_only)
            && (line.trim().is_empty()
                || line
                    .strip_prefix("running ")
                    .and_then(|rest| rest.strip_suffix(" tests").or(rest.strip_suffix(" test")))
                    .is_some_and(|number| number.parse::<u64>().is_ok()))
        {
            suppress = true;
        } else if indented_reason {
            self.skip_reason = true;
        }
        if suppress {
            self.hidden.push(original);
            Vec::new()
        } else {
            vec![original]
        }
    }

    pub fn finish(&mut self, failed: bool) -> Vec<Vec<u8>> {
        self.counts.add(self.observed);
        self.observed = Counts::default();
        if failed {
            std::mem::take(&mut self.hidden)
        } else {
            self.hidden.clear();
            Vec::new()
        }
    }
}

pub fn cargo_progress(line: &[u8]) -> bool {
    let clean = strip_ansi(&String::from_utf8_lossy(line));
    let trimmed = clean.trim_start();
    // Keep warnings, errors, and unknown harness output, even in summary-only mode.
    [
        "Compiling ",
        "Checking ",
        "Fresh ",
        "Finished ",
        "Running ",
        "Benching ",
    ]
    .iter()
    .any(|prefix| trimmed.starts_with(prefix))
        && clean.starts_with(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(args: &[&str]) -> Options {
        Options::parse(args.iter().map(OsString::from), None).unwrap()
    }

    #[test]
    fn forwards_cargo_and_harness_arguments_without_eating_values() {
        let parsed = options(&[
            "quiet-bench",
            "--compact",
            "-p",
            "demo",
            "--workspace",
            "--features",
            "--json",
            "--",
            "filter",
            "--hide-skipped",
        ]);
        assert!(parsed.compact);
        assert!(!parsed.json);
        assert!(!parsed.hide_skipped);
        assert_eq!(
            parsed.forwarded,
            [
                "-p",
                "demo",
                "--workspace",
                "--features",
                "--json",
                "--",
                "filter",
                "--hide-skipped"
            ]
            .map(OsString::from)
        );
        assert!(options(&["--json"]).json);
    }

    #[test]
    fn validates_environment_configuration() {
        assert!(Options::parse([], Some("1".into())).unwrap().hide_skipped);
        assert!(
            !Options::parse([], Some("false".into()))
                .unwrap()
                .hide_skipped
        );
        assert!(Options::parse([], Some("yes".into())).is_err());
    }

    #[test]
    fn hides_ansi_ignored_lines_and_multiline_reasons_but_not_unknown_output() {
        let mut filter = Filter::new(&options(&["--hide-skipped"]));
        for line in [
            "\x1b[33mtest slow ... ignored, unavailable\x1b[0m\n",
            "    first reason\n",
            "    second reason\n",
        ] {
            assert!(filter.line(line.as_bytes().to_vec()).is_empty());
        }
        let unknown = b"Criterion: regression detected!\n".to_vec();
        assert_eq!(filter.line(unknown.clone()), vec![unknown]);
        filter.finish(false);
        assert_eq!(filter.counts.skipped, 1);
        assert_eq!(
            strip_ansi("\x1b]8;;https://example.org\x1b\\link\x1b]8;;\x07"),
            "link"
        );
    }

    #[test]
    fn aggregates_authoritative_results_without_double_counting() {
        let mut filter = Filter::new(&options(&["--compact"]));
        assert!(filter.line(b"\n".to_vec()).is_empty());
        assert!(filter.line(b"running 3 tests\n".to_vec()).is_empty());
        assert!(
            filter
                .line(b"test fast ... bench: 12 ns/iter (+/- 1)\n".to_vec())
                .is_empty()
        );
        assert!(filter.line(b"test skip ... ignored\n".to_vec()).is_empty());
        for line in [
            "test result: ok. 1 passed; 0 failed; 1 ignored; 1 measured; 2 filtered out; finished in 0.01s\n",
            "test result: ok. 2 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
        ] {
            assert_eq!(filter.line(line.as_bytes().to_vec()).len(), 1);
        }
        filter.finish(false);
        assert_eq!(
            filter.counts,
            Counts {
                passed: 3,
                failed: 0,
                skipped: 4,
                measured: 1,
                filtered_out: 2,
            }
        );
        assert_eq!(filter.counts.total(), 4);
    }

    #[test]
    fn replays_suppressed_output_for_failures_and_unfinished_targets() {
        let mut filter = Filter::new(&options(&["--summary-only"]));
        let hidden = b"test good ... ok\n".to_vec();
        assert!(filter.line(hidden.clone()).is_empty());
        let failure = b"test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n".to_vec();
        assert_eq!(filter.line(failure.clone()), vec![hidden.clone(), failure]);
        assert!(filter.line(hidden.clone()).is_empty());
        assert_eq!(filter.finish(true), vec![hidden]);
        assert_eq!(filter.counts.passed, 2);
    }

    #[test]
    fn leaves_unrecognized_results_and_diagnostics_visible() {
        let mut filter = Filter::new(&options(&["--summary-only"]));
        for line in [
            "test result: a future harness format\n",
            "test custom ... regression\n",
            "warning: important\n",
            "    error: failed\n",
        ] {
            assert_eq!(filter.line(line.as_bytes().to_vec()), vec![line.as_bytes()]);
            assert!(!cargo_progress(line.as_bytes()));
        }
        assert!(cargo_progress(b"   Compiling example v0.1.0\n"));
    }
}
