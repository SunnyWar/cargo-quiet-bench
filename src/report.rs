use crate::{Baseline, Options, Palette};
use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Harness {
    Libtest,
    Criterion,
    Divan,
    Iai,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Passed,
    Failed,
    Skipped,
    Measured,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    Failure,
    Regression,
    Improvement,
    Outlier,
}

#[derive(Clone, Debug, Serialize)]
pub struct BenchmarkRecord {
    pub target: String,
    pub name: String,
    pub harness: Harness,
    pub status: Status,
    pub current_ns: Option<f64>,
    pub baseline_ns: Option<f64>,
    pub delta_pct: Option<f64>,
    pub flags: Vec<Flag>,
    #[serde(skip)]
    samples: Vec<f64>,
}

impl BenchmarkRecord {
    fn new(target: &str, name: &str, harness: Harness, status: Status, time: Option<f64>) -> Self {
        Self {
            target: target.into(),
            name: name.into(),
            harness,
            status,
            current_ns: time,
            baseline_ns: None,
            delta_pct: None,
            flags: if status == Status::Failed {
                vec![Flag::Failure]
            } else {
                Vec::new()
            },
            samples: time.into_iter().collect(),
        }
    }

    fn flag(&mut self, flag: Flag) {
        if !self.flags.contains(&flag) {
            self.flags.push(flag);
        }
    }

    pub fn regression(&self, threshold: f64) -> bool {
        self.flags.contains(&Flag::Regression)
            && self.delta_pct.is_some_and(|delta| delta > threshold)
    }

    pub fn anomaly(&self, threshold: f64) -> bool {
        self.flags.contains(&Flag::Failure)
            || self.flags.contains(&Flag::Outlier)
            || self.regression(threshold)
    }

    fn compare(&mut self, baseline: &Baseline) -> Result<(), String> {
        if let Some(previous) = baseline.find(self) {
            self.baseline_ns = Some(previous);
            if let Some(current) = self.current_ns {
                let delta = ((current - previous) / previous) * 100.0;
                if !delta.is_finite() {
                    return Err(format!(
                        "baseline delta overflow for {} / {}",
                        self.target, self.name
                    ));
                }
                self.delta_pct = Some(delta);
                self.flags
                    .retain(|flag| !matches!(flag, Flag::Regression | Flag::Improvement));
                if delta > 0.0 {
                    self.flag(Flag::Regression);
                }
                if delta < 0.0 {
                    self.flag(Flag::Improvement);
                }
            }
        }
        if has_outlier(&self.samples) {
            self.flag(Flag::Outlier);
        }
        Ok(())
    }

    fn palette(&self) -> Palette {
        if self.status == Status::Failed || self.flags.contains(&Flag::Regression) {
            Palette::Failure
        } else if self.status == Status::Skipped || self.flags.contains(&Flag::Outlier) {
            Palette::Warning
        } else {
            Palette::Success
        }
    }

    fn status_text(&self, threshold: f64) -> String {
        let mut labels = Vec::new();
        if self.status == Status::Failed {
            labels.push("FAIL");
        }
        if self.regression(threshold) {
            labels.push("REGRESSION");
        } else if self.flags.contains(&Flag::Regression) {
            labels.push("slower");
        }
        if self.flags.contains(&Flag::Improvement) {
            labels.push("improved");
        }
        if self.flags.contains(&Flag::Outlier) {
            labels.push("OUTLIER");
        }
        if labels.is_empty() {
            labels.push(match self.status {
                Status::Passed | Status::Measured => "ok",
                Status::Failed => "FAIL",
                Status::Skipped => "skipped",
            });
        }
        labels.join(", ")
    }
}

fn median(samples: &[f64]) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    Some(if sorted.len() % 2 == 0 {
        sorted[mid - 1] / 2.0 + sorted[mid] / 2.0
    } else {
        sorted[mid]
    })
}

pub fn has_outlier(samples: &[f64]) -> bool {
    if samples.len() < 5
        || samples
            .iter()
            .any(|sample| !sample.is_finite() || *sample < 0.0)
    {
        return false;
    }
    let center = median(samples).expect("nonempty samples");
    let deviations: Vec<_> = samples
        .iter()
        .map(|sample| (sample - center).abs())
        .collect();
    let mad = median(&deviations).expect("nonempty deviations");
    if mad == 0.0 {
        return deviations.iter().any(|deviation| *deviation > 0.0);
    }
    deviations
        .iter()
        .any(|deviation| 0.6745 * (deviation / mad) > 3.5)
}

fn number(text: &str) -> Option<f64> {
    text.replace(',', "")
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value >= 0.0)
}

fn duration(number_text: &str, unit: &str) -> Option<f64> {
    let multiplier = match unit.trim_end_matches([',', ']']) {
        "ps" => 0.001,
        "ns" | "ns/iter" => 1.0,
        "us" | "µs" | "μs" => 1_000.0,
        "ms" => 1_000_000.0,
        "s" => 1_000_000_000.0,
        _ => return None,
    };
    let value = number(number_text.trim_start_matches('['))? * multiplier;
    value.is_finite().then_some(value)
}

fn durations(text: &str) -> Vec<f64> {
    let words: Vec<_> = text.split_whitespace().collect();
    words
        .windows(2)
        .filter_map(|pair| duration(pair[0], pair[1]))
        .collect()
}

#[derive(Default)]
pub struct BenchmarkParser {
    pub records: Vec<BenchmarkRecord>,
    active: Option<usize>,
    pending_name: Option<String>,
    iai_candidate: Option<String>,
    divan: bool,
}

impl BenchmarkParser {
    pub(crate) fn custom_start(line: &str) -> bool {
        line.starts_with("Benchmarking ")
            || line.split_once("time:").is_some_and(|(_, times)| {
                times.trim_start().starts_with('[') && durations(times).len() == 3
            })
            || (line.contains("fastest")
                && line.contains("slowest")
                && line.contains("median")
                && line.contains("samples"))
    }

    pub fn reset_target(&mut self) {
        self.active = None;
        self.pending_name = None;
        self.iai_candidate = None;
        self.divan = false;
    }

    pub fn fail_target(&mut self, target: &str) {
        if let Some(index) = self.active.filter(|index| {
            self.records[*index].target == target
                && self.records[*index].harness != Harness::Libtest
        }) {
            self.records[index].status = Status::Failed;
            self.records[index].flag(Flag::Failure);
            return;
        }
        if !self
            .records
            .iter()
            .any(|record| record.target == target && record.status == Status::Failed)
        {
            self.insert(BenchmarkRecord::new(
                target,
                "(target failure)",
                Harness::Unknown,
                Status::Failed,
                None,
            ));
        }
    }

    fn insert(&mut self, record: BenchmarkRecord) {
        if let Some(index) = self.records.iter().position(|existing| {
            existing.target == record.target
                && existing.name == record.name
                && existing.harness == record.harness
        }) {
            let existing = &mut self.records[index];
            existing.samples.extend(record.samples);
            if !existing.samples.is_empty() {
                existing.current_ns = median(&existing.samples);
            }
            if record.status == Status::Failed {
                existing.status = Status::Failed;
                existing.flag(Flag::Failure);
            }
            self.active = Some(index);
        } else {
            self.active = Some(self.records.len());
            self.records.push(record);
        }
    }

    pub fn line(&mut self, target: &str, line: &str) -> bool {
        if let Some((name, text)) = line
            .strip_prefix("test ")
            .and_then(|rest| rest.rsplit_once(" ... "))
        {
            let (status, time) = if text == "ok" {
                (Status::Passed, None)
            } else if text == "FAILED" {
                (Status::Failed, None)
            } else if text == "ignored" || text.starts_with("ignored,") {
                (Status::Skipped, None)
            } else if let Some(text) = text.strip_prefix("bench:") {
                let Some(time) = durations(text).first().copied() else {
                    return false;
                };
                (Status::Measured, Some(time))
            } else {
                return false;
            };
            self.insert(BenchmarkRecord::new(
                target,
                name,
                Harness::Libtest,
                status,
                time,
            ));
            return true;
        }
        if let Some(name) = line.strip_prefix("Benchmarking ") {
            let name = [": Warming up", ": Collecting", ": Analyzing"]
                .iter()
                .filter_map(|suffix| name.find(suffix))
                .min()
                .map_or(name, |index| &name[..index]);
            self.pending_name = Some(name.to_owned());
            return true;
        }
        if let Some((name, times)) = line.split_once("time:") {
            let values = durations(times);
            if values.len() == 3 && times.trim_start().starts_with('[') {
                let name = if name.trim().is_empty() {
                    self.pending_name.as_deref()
                } else {
                    Some(name.trim())
                };
                if let Some(name) = name {
                    // Criterion's three estimates are a confidence interval, not samples.
                    let record = BenchmarkRecord::new(
                        target,
                        name,
                        Harness::Criterion,
                        Status::Measured,
                        Some(values[1]),
                    );
                    self.insert(record);
                    return true;
                }
            }
        }
        let trimmed = line.trim();
        if let Some(index) = self.active {
            let record = &mut self.records[index];
            if record.harness == Harness::Criterion {
                if let Some(change) = trimmed.strip_prefix("change:") {
                    let values: Vec<_> = change
                        .split_whitespace()
                        .filter_map(|word| word.trim_matches(['[', ']']).strip_suffix('%'))
                        .filter_map(|word| word.parse::<f64>().ok())
                        .filter(|value| value.is_finite())
                        .collect();
                    if values.len() == 3 {
                        record.delta_pct = Some(values[1]);
                        return true;
                    }
                }
                if trimmed.starts_with("Found ") && trimmed.contains(" outliers among ") {
                    if trimmed
                        .split_whitespace()
                        .nth(1)
                        .and_then(|value| value.parse::<u64>().ok())
                        .is_some_and(|count| count > 0)
                    {
                        record.flag(Flag::Outlier);
                    }
                    return true;
                }
                if trimmed == "Performance has regressed." {
                    record.flag(Flag::Regression);
                    return true;
                }
                if trimmed == "Performance has improved." {
                    record.flag(Flag::Improvement);
                    return true;
                }
                if trimmed == "No change in performance detected." {
                    return true;
                }
            }
            if let Some(samples) = trimmed.strip_prefix("samples:") {
                let samples = durations(samples);
                if !samples.is_empty() {
                    record.samples = samples;
                    record.current_ns = median(&record.samples);
                    return true;
                }
            }
        }
        if trimmed.contains("fastest")
            && trimmed.contains("slowest")
            && trimmed.contains("median")
            && trimmed.contains("samples")
        {
            self.divan = true;
            return true;
        }
        if self.divan && line.contains('│') {
            let fields: Vec<_> = line.split('│').map(str::trim).collect();
            if fields.len() >= 5 {
                let words: Vec<_> = fields[0].split_whitespace().collect();
                if words.len() >= 3
                    && duration(words[words.len() - 2], words[words.len() - 1]).is_some()
                {
                    let name = words[..words.len() - 2].join(" ");
                    let name = name.trim_start_matches(['├', '─', '└', '┬', ' ']);
                    if let Some(time) = durations(fields[2]).first().copied() {
                        self.insert(BenchmarkRecord::new(
                            target,
                            name,
                            Harness::Divan,
                            Status::Measured,
                            Some(time),
                        ));
                        return true;
                    }
                }
            }
        }
        if trimmed.starts_with("Instructions:") {
            if let Some(name) = self.iai_candidate.take() {
                if trimmed
                    .strip_prefix("Instructions:")
                    .and_then(|text| text.split_whitespace().next())
                    .and_then(number)
                    .is_some()
                {
                    self.insert(BenchmarkRecord::new(
                        target,
                        &name,
                        Harness::Iai,
                        Status::Measured,
                        None,
                    ));
                    // Instructions are not nanoseconds; retain the metric line for display.
                    return false;
                }
            }
        }
        if !line.starts_with(char::is_whitespace) && !trimmed.is_empty() {
            self.iai_candidate = Some(trimmed.into());
        }
        false
    }

    pub fn analyze(&mut self, baseline: &Baseline) -> Result<(), String> {
        for record in &mut self.records {
            record.compare(baseline)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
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
    pub(crate) fn add(&mut self, other: Self) {
        self.passed += other.passed;
        self.failed += other.failed;
        self.skipped += other.skipped;
        self.measured += other.measured;
        self.filtered_out += other.filtered_out;
    }
}

#[derive(Serialize)]
pub struct RunSummary {
    pub schema_version: u32,
    pub total: u64,
    #[serde(flatten)]
    pub counts: Counts,
    pub elapsed_ms: u128,
    pub cargo_exit_code: i32,
    pub exit_code: i32,
    pub regressions: usize,
    pub improvements: usize,
    pub outliers: usize,
    pub custom_benchmarks: usize,
    pub uncounted_custom_targets: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub benchmarks: Option<Vec<BenchmarkRecord>>,
}

impl RunSummary {
    pub fn new(
        counts: Counts,
        records: &[BenchmarkRecord],
        uncounted: Vec<String>,
        elapsed_ms: u128,
        cargo_exit_code: i32,
        options: &Options,
    ) -> Self {
        let regressions = records
            .iter()
            .filter(|record| record.regression(options.regression_threshold))
            .count();
        Self {
            schema_version: 1,
            total: counts.total(),
            counts,
            elapsed_ms,
            cargo_exit_code,
            exit_code: if cargo_exit_code == 0 && options.fail_on_regression && regressions > 0 {
                1
            } else {
                cargo_exit_code
            },
            regressions,
            improvements: records
                .iter()
                .filter(|record| record.flags.contains(&Flag::Improvement))
                .count(),
            outliers: records
                .iter()
                .filter(|record| record.flags.contains(&Flag::Outlier))
                .count(),
            custom_benchmarks: records
                .iter()
                .filter(|record| {
                    matches!(
                        record.harness,
                        Harness::Criterion | Harness::Divan | Harness::Iai
                    )
                })
                .count(),
            uncounted_custom_targets: uncounted,
            benchmarks: (!options.summary_only).then(|| {
                records
                    .iter()
                    .filter(|record| {
                        !options.anomalies_only || record.anomaly(options.regression_threshold)
                    })
                    .filter(|record| !options.hide_skipped || record.status != Status::Skipped)
                    .cloned()
                    .collect()
            }),
        }
    }

    pub fn text(&self, color: bool) -> String {
        let text = format!(
            "Summary: {} ran, {} passed, {} failed, {} skipped, {} measured, {} filtered out; {} ms; exit {}; {} regressions, {} improvements, {} outliers; {} custom benchmarks parsed; {} targets with uncounted custom output",
            self.total,
            self.counts.passed,
            self.counts.failed,
            self.counts.skipped,
            self.counts.measured,
            self.counts.filtered_out,
            self.elapsed_ms,
            self.exit_code,
            self.regressions,
            self.improvements,
            self.outliers,
            self.custom_benchmarks,
            self.uncounted_custom_targets.len()
        );
        let palette = if self.exit_code != 0 || self.counts.failed > 0 || self.regressions > 0 {
            Palette::Failure
        } else if self.outliers > 0 || self.counts.skipped > 0 {
            Palette::Warning
        } else {
            Palette::Success
        };
        format!("\n{}\n", palette.paint(&text, color))
    }

    pub fn table(&self, threshold: f64, color: bool) -> String {
        let records = self.benchmarks.as_deref().unwrap_or_default();
        if records.is_empty() {
            return String::new();
        }
        let mut rows = vec![["Target", "Benchmark", "Time", "Delta", "Status"].map(String::from)];
        for record in records {
            rows.push([
                safe_cell(&record.target),
                safe_cell(&record.name),
                record.current_ns.map_or_else(|| "-".into(), format_time),
                record
                    .delta_pct
                    .map_or_else(|| "-".into(), |delta| format!("{delta:+.2}%")),
                record.status_text(threshold),
            ]);
        }
        let widths: Vec<_> = (0..5)
            .map(|column| {
                rows.iter()
                    .map(|row| row[column].width())
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let mut table = String::from("\n");
        for (index, row) in rows.iter().enumerate() {
            for (column, cell) in row.iter().enumerate() {
                let palette = if index == 0 || matches!(column, 0 | 2) {
                    Palette::Metadata
                } else {
                    records[index - 1].palette()
                };
                table.push_str(&palette.paint(cell, color));
                if column < 4 {
                    table.push_str(&" ".repeat(widths[column] - cell.width() + 2));
                }
            }
            table.push('\n');
        }
        table
    }
}

fn safe_cell(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

fn format_time(value: f64) -> String {
    if value >= 1_000_000_000.0 {
        format!("{:.3} s", value / 1_000_000_000.0)
    } else if value >= 1_000_000.0 {
        format!("{:.3} ms", value / 1_000_000.0)
    } else if value >= 1_000.0 {
        format!("{:.3} us", value / 1_000.0)
    } else {
        format!("{value:.3} ns")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_libtest_criterion_divan_and_iai_without_inventing_times() {
        let mut parser = BenchmarkParser::default();
        for line in [
            "test fast ... bench: 1,234 ns/iter (+/- 12)",
            "Benchmarking sort: Analyzing",
            "sort time: [1.0 us 2.0 us 3.0 us]",
            "change: [+5.0% +10.0% +15.0%] (p = 0.00 < 0.05)",
            "Performance has regressed.",
            "Found 2 outliers among 100 measurements (2.00%)",
            "timer fastest │ slowest │ median │ mean │ samples │ iters",
            "├─ divan_sort  10 ns │ 30 ns │ 20 ns │ 21 ns │ 100 │ 1",
        ] {
            assert!(parser.line("target", line), "{line}");
        }
        assert!(!parser.line("target", "iai_sort"));
        assert!(!parser.line("target", "  Instructions: 1234 (No change)"));
        assert_eq!(parser.records.len(), 4);
        assert_eq!(parser.records[0].current_ns, Some(1234.0));
        assert_eq!(parser.records[1].current_ns, Some(2000.0));
        assert_eq!(parser.records[1].delta_pct, Some(10.0));
        assert!(parser.records[1].flags.contains(&Flag::Regression));
        assert!(parser.records[1].flags.contains(&Flag::Outlier));
        assert_eq!(parser.records[2].current_ns, Some(20.0));
        assert_eq!(parser.records[3].harness, Harness::Iai);
        assert_eq!(parser.records[3].current_ns, None);
        assert!(!parser.line("target", "custom harness regression trace"));
    }

    #[test]
    fn outliers_use_real_samples_not_criterion_confidence_intervals() {
        assert!(has_outlier(&[10.0, 10.0, 10.0, 10.0, 100.0]));
        assert!(has_outlier(&[9.0, 10.0, 11.0, 12.0, 100.0]));
        assert!(!has_outlier(&[9.0, 10.0, 11.0, 12.0, 13.0]));
        assert!(!has_outlier(&[1.0, 2.0, 100.0]));
        assert!(!has_outlier(&[1.0, 2.0, 3.0, 4.0, f64::NAN]));
        let mut parser = BenchmarkParser::default();
        parser.line("t", "wide time: [1 ns 10 ns 1000 ns]");
        parser.analyze(&Baseline::default()).unwrap();
        assert!(!parser.records[0].flags.contains(&Flag::Outlier));
        parser.line("t", "samples: [10 ns 10 ns 10 ns 10 ns 100 ns]");
        parser.analyze(&Baseline::default()).unwrap();
        assert!(parser.records[0].flags.contains(&Flag::Outlier));
    }

    #[test]
    fn anomalies_filter_rows_not_aggregate_and_summary_only_omits_records() {
        let mut parser = BenchmarkParser::default();
        parser.line("t", "test clean ... bench: 10 ns/iter");
        parser.line("t", "test broken ... FAILED");
        parser.line("t", "slower time: [10 ns 12 ns 14 ns]");
        parser.line("t", "change: [+10% +20% +30%]");
        parser.line("t", "Performance has regressed.");
        let options = Options {
            anomalies_only: true,
            fail_on_regression: true,
            ..Options::default()
        };
        let summary = RunSummary::new(Counts::default(), &parser.records, vec![], 1, 0, &options);
        assert_eq!(summary.regressions, 1);
        assert_eq!(summary.exit_code, 1);
        assert_eq!(summary.benchmarks.as_ref().unwrap().len(), 2);
        let table = summary.table(5.0, true);
        assert!(table.contains("REGRESSION") && table.contains("FAIL"));
        assert!(!table.contains("clean"));
        let summary = RunSummary::new(Counts::default(), &parser.records, vec![], 1, 37, &options);
        assert_eq!(summary.exit_code, 37);
        let options = Options {
            summary_only: true,
            ..Options::default()
        };
        let summary = RunSummary::new(Counts::default(), &parser.records, vec![], 1, 0, &options);
        assert!(
            serde_json::to_value(&summary)
                .unwrap()
                .get("benchmarks")
                .is_none()
        );
        assert!(summary.table(5.0, false).is_empty());
    }

    #[test]
    fn table_alignment_uses_display_width_for_unicode_names() {
        let mut parser = BenchmarkParser::default();
        parser.line("target", "test 测试 ... bench: 11 ns/iter");
        parser.line("target", "test longer_ascii ... bench: 12 ns/iter");
        let summary = RunSummary::new(
            Counts::default(),
            &parser.records,
            vec![],
            1,
            0,
            &Options::default(),
        );
        let table = summary.table(5.0, false);
        let header = table
            .lines()
            .find(|line| line.starts_with("Target"))
            .unwrap();
        let row = table.lines().find(|line| line.contains("测试")).unwrap();
        assert_eq!(
            header.find("Time").unwrap(),
            row[..row.find("11.000 ns").unwrap()].width()
        );
    }
}
