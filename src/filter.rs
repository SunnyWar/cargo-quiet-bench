use crate::{BenchmarkParser, Counts, Options, strip_ansi};
use std::collections::BTreeSet;

pub struct OutputLine {
    pub stderr: bool,
    pub bytes: Vec<u8>,
}

impl OutputLine {
    pub fn display(&self, color: bool) -> Vec<u8> {
        if let Ok(text) = std::str::from_utf8(&self.bytes) {
            if let Some(palette) = crate::color::diagnostic_palette(&strip_ansi(text)) {
                return palette.paint(text, color).into_bytes();
            }
        }
        self.bytes.clone()
    }
}

pub struct Filter {
    pub counts: Counts,
    pub parser: BenchmarkParser,
    observed: Counts,
    hidden: Vec<OutputLine>,
    target: usize,
    target_names: Vec<(String, String)>,
    unknown_targets: BTreeSet<usize>,
    result_seen: bool,
    target_failed: bool,
    libtest: bool,
    content: bool,
    skip_reason: Option<bool>,
    compact: bool,
    hide_skipped: bool,
    suppress_live: bool,
}

impl Filter {
    pub fn new(options: &Options) -> Self {
        Self {
            counts: Counts::default(),
            parser: BenchmarkParser::default(),
            observed: Counts::default(),
            hidden: Vec::new(),
            target: 1,
            target_names: Vec::new(),
            unknown_targets: BTreeSet::new(),
            result_seen: false,
            target_failed: false,
            libtest: false,
            content: false,
            skip_reason: None,
            compact: options.compact,
            hide_skipped: options.hide_skipped,
            suppress_live: options.summary_only || options.no_live,
        }
    }

    fn next_target(&mut self) -> Vec<OutputLine> {
        self.counts.add(self.observed);
        self.observed = Counts::default();
        let replay = if self.target_failed {
            std::mem::take(&mut self.hidden)
        } else {
            self.hidden.clear();
            Vec::new()
        };
        self.target += 1;
        self.result_seen = false;
        self.target_failed = false;
        self.libtest = false;
        self.content = false;
        self.skip_reason = None;
        self.parser.reset_target();
        replay
    }

    pub fn line(&mut self, stderr: bool, bytes: Vec<u8>) -> Vec<OutputLine> {
        let text = strip_ansi(&String::from_utf8_lossy(&bytes));
        let line = text.trim_end();
        let original = OutputLine { stderr, bytes };
        let mut output = Vec::new();
        if stderr {
            if let Some(name) = cargo_target(line) {
                self.target_names.push(name);
                if self.target_names.len() > 1 && !self.libtest && self.content {
                    output.extend(self.next_target());
                }
            }
            if cargo_progress(line) && (self.compact || self.suppress_live) {
                self.hidden.push(original);
                return output;
            }
        }
        if running(line) {
            let custom_target = !self.libtest
                && self.parser.records.iter().any(|record| {
                    record.target == format!("target-{}", self.target)
                        && matches!(
                            record.harness,
                            crate::Harness::Criterion | crate::Harness::Divan | crate::Harness::Iai
                        )
                });
            if self.result_seen || custom_target {
                output.extend(self.next_target());
            }
            self.libtest = true;
            self.content = true;
        }
        if self.result_seen && !self.target_failed && BenchmarkParser::custom_start(line) {
            output.extend(self.next_target());
        }
        if let Some(counts) = result_counts(line) {
            self.counts.add(counts);
            self.observed = Counts::default();
            self.result_seen = true;
            self.libtest = true;
            self.target_failed |= counts.failed > 0;
            self.skip_reason = None;
            if self.target_failed {
                output.append(&mut self.hidden);
                output.push(original);
            } else if self.compact || self.suppress_live {
                self.hidden.push(original);
            } else {
                output.push(original);
            }
            return output;
        }
        let target = format!("target-{}", self.target);
        let parsed = self.parser.line(&target, line);
        let test_status = line
            .strip_prefix("test ")
            .and_then(|rest| rest.rsplit_once(" ... "))
            .map(|(_, status)| status);
        if parsed {
            self.content = true;
            if let Some(status) = test_status {
                self.libtest = true;
                if status == "ok" {
                    self.observed.passed += 1;
                } else if status == "FAILED" {
                    self.observed.failed += 1;
                } else if status.starts_with("ignored") {
                    self.observed.skipped += 1;
                } else if status.starts_with("bench:") {
                    self.observed.measured += 1;
                }
            }
        }
        let failure = failure_line(line);
        // stderr can be read ahead of stdout. Libtest's stdout result identifies
        // the failed target reliably; do not replay a prior successful target here.
        if failure && (!stderr || (!self.libtest && self.content)) {
            self.target_failed = true;
            if test_status != Some("FAILED") {
                self.parser.fail_target(&target);
            }
            output.append(&mut self.hidden);
        }
        let diagnostic = failure || warning_line(line);
        let reason = self.skip_reason == Some(stderr)
            && line.starts_with(char::is_whitespace)
            && !line.trim().is_empty()
            && !diagnostic;
        if self.skip_reason == Some(stderr) {
            self.skip_reason = None;
        }
        let skipped = parsed && test_status.is_some_and(|status| status.starts_with("ignored"));
        let suppress = !diagnostic
            && (reason
                || (skipped && (self.hide_skipped || self.suppress_live))
                || (parsed && !skipped && (self.compact || self.suppress_live))
                || ((self.compact || self.suppress_live)
                    && (running(line) || line.trim().is_empty())));
        if (skipped && suppress) || reason {
            self.skip_reason = Some(stderr);
        }
        if !parsed
            && !diagnostic
            && !line.trim().is_empty()
            && !running(line)
            && !self.libtest
            && !cargo_progress(line)
        {
            self.unknown_targets.insert(self.target);
            self.content = true;
        }
        if suppress {
            self.hidden.push(original);
        } else {
            output.push(original);
        }
        output
    }

    pub fn finish(&mut self, failed: bool) -> Vec<OutputLine> {
        self.counts.add(self.observed);
        self.observed = Counts::default();
        if failed
            && !self
                .parser
                .records
                .iter()
                .any(|record| record.status == crate::Status::Failed)
        {
            self.parser.fail_target(&format!("target-{}", self.target));
        }
        let labels: Vec<_> = (1..=self.target_names.len())
            .map(|index| self.target_label(index))
            .collect();
        for record in &mut self.parser.records {
            if let Some(index) = record
                .target
                .strip_prefix("target-")
                .and_then(|number| number.parse::<usize>().ok())
            {
                if let Some(name) = labels.get(index - 1) {
                    record.target.clone_from(name);
                }
            }
        }
        if failed || self.target_failed {
            std::mem::take(&mut self.hidden)
        } else {
            self.hidden.clear();
            Vec::new()
        }
    }

    pub fn uncounted_targets(&self) -> Vec<String> {
        self.unknown_targets
            .iter()
            .map(|index| self.target_label(*index))
            .collect()
    }

    fn target_label(&self, index: usize) -> String {
        match self.target_names.get(index - 1) {
            Some((label, executable))
                if self
                    .target_names
                    .iter()
                    .filter(|(other, _)| other == label)
                    .count()
                    > 1 =>
            {
                format!("{label} [{executable}]")
            }
            Some((label, _)) => label.clone(),
            None => format!("target-{index}"),
        }
    }
}

fn running(line: &str) -> bool {
    line.strip_prefix("running ")
        .and_then(|rest| rest.strip_suffix(" tests").or(rest.strip_suffix(" test")))
        .is_some_and(|number| number.parse::<u64>().is_ok())
}

fn result_counts(line: &str) -> Option<Counts> {
    let rest = line.strip_prefix("test result: ")?;
    let (_, counts) = rest.split_once(". ")?;
    let mut result = Counts::default();
    let mut seen = std::collections::HashSet::new();
    for field in counts.split(';') {
        let Some((number, label)) = field.trim().split_once(' ') else {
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
        if !seen.insert(label) {
            return None;
        }
        *destination = number.parse().ok()?;
    }
    (seen.len() == 5).then_some(result)
}

fn cargo_progress(line: &str) -> bool {
    line.starts_with(char::is_whitespace)
        && [
            "Compiling ",
            "Checking ",
            "Fresh ",
            "Finished ",
            "Running ",
            "Benching ",
        ]
        .iter()
        .any(|prefix| line.trim_start().starts_with(prefix))
        && !failure_line(line)
        && !warning_line(line)
}

fn cargo_target(line: &str) -> Option<(String, String)> {
    if !line.starts_with(char::is_whitespace) {
        return None;
    }
    let text = line
        .trim_start()
        .strip_prefix("Running ")
        .or_else(|| line.trim_start().strip_prefix("Benching "))?;
    let (label, path) = text.rsplit_once(" (")?;
    let path = path.strip_suffix(')')?;
    let executable = path.rsplit(['\\', '/']).next()?;
    Some((label.to_owned(), executable.to_owned()))
}

fn failure_line(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("error:")
        || lower.contains("error[")
        || lower.contains("panicked")
        || lower.contains("panic:")
        || lower.contains("assertion")
        || lower.contains("... failed")
        || lower.contains("failures:")
        || lower.contains("process didn't exit successfully")
}

fn warning_line(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("warning:") || lower.contains("warning[")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(filter: &mut Filter, stderr: bool, text: &str) -> Vec<Vec<u8>> {
        filter
            .line(stderr, text.as_bytes().to_vec())
            .into_iter()
            .map(|line| line.bytes)
            .collect()
    }

    #[test]
    fn minimal_default_hides_known_noise_and_keeps_ansi_unknown_and_diagnostics() {
        let mut filter = Filter::new(&Options::default());
        for text in [
            "running 3 tests\n",
            "\x1b[33mtest skip ... ignored\x1b[0m\n",
            "    first reason\n",
            "    second reason\n",
            "test fast ... bench: 12 ns/iter\n",
        ] {
            assert!(feed(&mut filter, false, text).is_empty());
        }
        for text in ["\x1b[35mcustom output\x1b[0m\n", "warning: important\n"] {
            assert_eq!(feed(&mut filter, false, text), vec![text.as_bytes()]);
        }
        filter.finish(false);
        assert_eq!(filter.counts.skipped, 1);
        assert_eq!(filter.parser.records[1].current_ns, Some(12.0));
    }

    #[test]
    fn raw_replays_all_chatter_but_summary_mode_has_priority() {
        let options = Options {
            compact: false,
            hide_skipped: false,
            raw: true,
            ..Options::default()
        };
        let mut filter = Filter::new(&options);
        for text in [
            "running 1 test\n",
            "test skip ... ignored\n",
            "    reason\n",
        ] {
            assert_eq!(feed(&mut filter, false, text), vec![text.as_bytes()]);
        }
        let mut filter = Filter::new(&Options {
            summary_only: true,
            ..options
        });
        assert!(feed(&mut filter, false, "test fast ... bench: 12 ns/iter\n").is_empty());
    }

    #[test]
    fn failure_replays_only_current_target_and_never_hides_indented_panics() {
        let mut filter = Filter::new(&Options {
            summary_only: true,
            ..Options::default()
        });
        feed(&mut filter, false, "running 1 test\n");
        feed(&mut filter, false, "test previous ... ok\n");
        feed(
            &mut filter,
            false,
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0s\n",
        );
        feed(&mut filter, false, "running 2 tests\n");
        feed(&mut filter, false, "test skip ... ignored\n");
        let replay = feed(&mut filter, false, "    thread 'bench' panicked: fatal\n").concat();
        assert!(!String::from_utf8_lossy(&replay).contains("previous"));
        assert!(String::from_utf8_lossy(&replay).contains("test skip"));
        assert!(String::from_utf8_lossy(&replay).contains("panicked"));
        feed(
            &mut filter,
            false,
            "test result: FAILED. 0 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0s\n",
        );
        filter.finish(true);
        assert_eq!(filter.counts.passed, 1);
        assert_eq!(filter.counts.failed, 1);
        assert_eq!(filter.counts.skipped, 1);
    }

    #[test]
    fn nonzero_exit_after_success_result_replays_pending_target() {
        let mut filter = Filter::new(&Options::default());
        feed(&mut filter, false, "test fast ... bench: 10 ns/iter\n");
        feed(
            &mut filter,
            false,
            "test result: ok. 0 passed; 0 failed; 0 ignored; 1 measured; 0 filtered out; finished in 0s\n",
        );
        assert!(!filter.finish(true).is_empty());
        assert_eq!(filter.counts.measured, 1);
    }

    #[test]
    fn skip_reason_state_cannot_swallow_another_streams_diagnostics_or_context() {
        let mut filter = Filter::new(&Options::default());
        assert!(feed(&mut filter, false, "test skipped ... ignored\n").is_empty());
        for line in [
            "error[E0001]: compiler failure\n",
            "    --> src/main.rs:1:1\n",
        ] {
            assert_eq!(feed(&mut filter, true, line), vec![line.as_bytes()]);
        }
        assert!(feed(&mut filter, false, "    skip reason\n").is_empty());
        assert_eq!(
            feed(&mut filter, false, "    warning: important\n"),
            vec![b"    warning: important\n".as_slice()]
        );
    }

    #[test]
    fn custom_target_failures_replay_only_the_active_target() {
        let mut filter = Filter::new(&Options::default());
        feed(&mut filter, true, "     Running benches/a.rs (a.exe)\n");
        feed(&mut filter, false, "first time: [1 ns 2 ns 3 ns]\n");
        feed(&mut filter, true, "     Running benches/b.rs (b.exe)\n");
        feed(&mut filter, false, "second time: [4 ns 5 ns 6 ns]\n");
        let replay = feed(&mut filter, true, "thread 'main' panicked: failure\n").concat();
        assert!(!String::from_utf8_lossy(&replay).contains("first time:"));
        assert!(String::from_utf8_lossy(&replay).contains("second time:"));
        filter.finish(true);
        assert_eq!(filter.parser.records[1].target, "benches/b.rs");
        assert_eq!(filter.parser.records[1].status, crate::Status::Failed);
    }

    #[test]
    fn resolves_late_target_labels_without_moving_libtest_rows_between_targets() {
        let mut filter = Filter::new(&Options::default());
        feed(&mut filter, false, "running 1 test\n");
        feed(&mut filter, false, "test a ... bench: 1 ns/iter\n");
        feed(
            &mut filter,
            false,
            "test result: ok. 0 passed; 0 failed; 0 ignored; 1 measured; 0 filtered out; finished in 0s\n",
        );
        feed(&mut filter, false, "running 1 test\n");
        feed(&mut filter, false, "test b ... bench: 2 ns/iter\n");
        feed(
            &mut filter,
            true,
            "     Running benches/a.rs (target/a.exe)\n",
        );
        feed(
            &mut filter,
            true,
            "     Running benches/b.rs (target/b.exe)\n",
        );
        filter.finish(false);
        assert_eq!(filter.parser.records[0].target, "benches/a.rs");
        assert_eq!(filter.parser.records[1].target, "benches/b.rs");
        assert_eq!(filter.counts.measured, 2);
    }

    #[test]
    fn duplicate_workspace_source_labels_cannot_collide_in_baselines() {
        let mut filter = Filter::new(&Options::default());
        for executable in ["run-aaaa.exe", "run-bbbb.exe"] {
            feed(
                &mut filter,
                true,
                &format!("     Running benches/run.rs (target\\release\\deps\\{executable})\n"),
            );
            feed(&mut filter, false, "running 1 test\n");
            feed(&mut filter, false, "test same_name ... bench: 10 ns/iter\n");
            feed(
                &mut filter,
                false,
                "test result: ok. 0 passed; 0 failed; 0 ignored; 1 measured; 0 filtered out; finished in 0s\n",
            );
        }
        filter.finish(false);
        assert_eq!(
            filter.parser.records[0].target,
            "benches/run.rs [run-aaaa.exe]"
        );
        assert_eq!(
            filter.parser.records[1].target,
            "benches/run.rs [run-bbbb.exe]"
        );
    }

    #[test]
    fn custom_target_after_libtest_gets_its_own_records_and_failure_buffer() {
        let mut filter = Filter::new(&Options::default());
        feed(&mut filter, true, "     Running benches/lib.rs (lib.exe)\n");
        feed(&mut filter, false, "running 1 test\n");
        feed(&mut filter, false, "test lib ... bench: 10 ns/iter\n");
        feed(
            &mut filter,
            false,
            "test result: ok. 0 passed; 0 failed; 0 ignored; 1 measured; 0 filtered out; finished in 0s\n",
        );
        feed(
            &mut filter,
            true,
            "     Running benches/custom.rs (custom.exe)\n",
        );
        feed(&mut filter, false, "custom time: [10 ns 20 ns 30 ns]\n");
        let replay = filter
            .finish(true)
            .into_iter()
            .flat_map(|line| line.bytes)
            .collect::<Vec<_>>();
        assert!(!String::from_utf8_lossy(&replay).contains("test lib"));
        assert!(String::from_utf8_lossy(&replay).contains("custom time:"));
        assert_eq!(filter.parser.records[0].target, "benches/lib.rs");
        assert_eq!(filter.parser.records[1].target, "benches/custom.rs");
    }

    #[test]
    fn libtest_after_custom_uses_stdout_boundary_when_metadata_is_late() {
        let mut filter = Filter::new(&Options::default());
        feed(&mut filter, false, "custom time: [10 ns 20 ns 30 ns]\n");
        feed(&mut filter, false, "running 1 test\n");
        feed(&mut filter, false, "test lib ... bench: 10 ns/iter\n");
        feed(
            &mut filter,
            true,
            "     Running benches/custom.rs (custom.exe)\n",
        );
        feed(&mut filter, true, "     Running benches/lib.rs (lib.exe)\n");
        filter.finish(false);
        assert_eq!(filter.parser.records[0].target, "benches/custom.rs");
        assert_eq!(filter.parser.records[1].target, "benches/lib.rs");
    }
}
