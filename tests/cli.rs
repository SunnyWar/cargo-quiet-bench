use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct Fixture {
    directory: PathBuf,
    path: OsString,
}

impl Fixture {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "cargo-quiet-bench-test-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).unwrap();
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("fake_cargo.rs");
        let executable = directory.join(format!("cargo{}", std::env::consts::EXE_SUFFIX));
        let compile = Command::new("rustc")
            .arg(source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "fake cargo compilation failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let mut paths = vec![directory.clone()];
        paths.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        Self {
            directory,
            path: std::env::join_paths(paths).unwrap(),
        }
    }

    fn run(&self, mode: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_cargo-quiet-bench"))
            .args(args)
            .env("PATH", &self.path)
            .env("FAKE_CARGO_MODE", mode)
            .env("FAKE_CARGO_ARGS", self.directory.join("args.txt"))
            .env_remove("CARGO_QUIET_BENCH_HIDE_SKIPPED")
            .env_remove("CARGO_QUIET_BENCH_RAW")
            .env_remove("CARGO_QUIET_BENCH_NO_COMPACT")
            .env_remove("CLICOLOR_FORCE")
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.directory).unwrap();
    }
}

#[test]
fn streams_filters_forwards_and_propagates_exit_codes() {
    let fixture = Fixture::new();
    let output = fixture.run(
        "success",
        &[
            "quiet-bench",
            "--hide-skipped",
            "-p",
            "demo",
            "--features",
            "fast",
            "--",
            "filter",
            "--compact",
        ],
    );
    assert!(output.status.success());
    assert_eq!(
        std::fs::read_to_string(fixture.directory.join("args.txt")).unwrap(),
        "bench\n--color\nnever\n-p\ndemo\n--features\nfast\n--\nfilter\n--compact"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("test skipped"));
    assert!(!stdout.contains("skip reason"));
    assert!(!stdout.contains("test success ... ok"));
    assert!(stdout.contains("Benchmark") && stdout.contains("timing_one"));
    assert!(stdout.contains("10.000 ns"));
    assert!(
        stdout
            .contains("Summary: 3 ran, 1 passed, 0 failed, 1 skipped, 2 measured, 3 filtered out")
    );
    assert!(
        output
            .stdout
            .windows(13)
            .any(|bytes| bytes == b"custom tail \xff")
    );
    assert!(
        output
            .stdout
            .windows(9)
            .any(|bytes| bytes == b"\xff\nSummary")
    );
    assert!(!String::from_utf8_lossy(&output.stderr).contains("Compiling dependency1999"));

    let output = fixture.run("success", &["--summary-only", "--json"]);
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1);
    let summary: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(summary["total"], 3);
    assert_eq!(summary["skipped"], 1);
    assert_eq!(summary["exit_code"], 0);
    assert!(summary.get("benchmarks").is_none());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("Compiling"));
    assert!(!stderr.contains("test result:"));
    assert!(!stderr.contains("test success"));
    assert!(stderr.contains("warning: retain this diagnostic"));
    assert!(stderr.contains("Criterion custom output remains visible"));

    let output = fixture.run("failure", &["--compact"]);
    assert_eq!(output.status.code(), Some(37));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("test success ... ok"));
    assert!(stdout.contains("test before_failure ... ok"));
    assert!(stdout.contains("test broken ... FAILED"));
    assert!(stdout.contains("assertion failed: important details"));
    assert!(
        stdout
            .contains("Summary: 5 ran, 2 passed, 1 failed, 1 skipped, 2 measured, 3 filtered out")
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("error: bench failed"));

    let output = fixture.run("unfinished", &["--summary-only", "--json"]);
    assert_eq!(output.status.code(), Some(37));
    let stdout = String::from_utf8(output.stdout).unwrap();
    let summary: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(summary["total"], 3);
    assert_eq!(summary["cargo_exit_code"], 37);
    assert_eq!(summary["exit_code"], 37);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("test success ... ok"));
    assert!(stderr.contains("test skipped"));
    assert!(stderr.contains("skip reason"));
    assert!(stderr.contains("Compiling dependency1999"));
    assert!(stderr.contains("error: benchmark process crashed"));

    let output = fixture.run("success", &["--raw", "--no-table"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("test success ... ok"));
    assert!(stdout.contains("test skipped"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Compiling dependency1999"));

    let output = fixture.run("success", &["--no-live"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("Criterion custom output"));
    assert!(stdout.contains("Benchmark") && stdout.contains("timing_one"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Criterion custom output"));

    let output = fixture.run("success", &["--summary-only", "--table"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim().lines().count(), 1);
    assert!(!stdout.contains("timing_one"));
    assert!(!stdout.contains("Benchmark"));

    let output = fixture.run("after-result", &["--summary-only"]);
    assert_eq!(output.status.code(), Some(37));
    assert!(String::from_utf8_lossy(&output.stderr).contains("test timing_one"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("test timing_one"));
}

#[test]
fn baselines_anomalies_and_colors_work_end_to_end() {
    let fixture = Fixture::new();
    let saved = fixture.directory.join("baseline.json");
    let output = fixture.run(
        "success",
        &[
            "--save-baseline",
            saved.to_str().unwrap(),
            "--anomalies-only",
            "--json",
        ],
    );
    assert!(output.status.success());
    let baseline: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(baseline["schema_version"], 1);
    assert_eq!(baseline["benchmarks"].as_array().unwrap().len(), 2);
    let mut altered = baseline.clone();
    altered["benchmarks"][0]["current_ns"] = serde_json::json!(5.0);
    altered["benchmarks"][1]["current_ns"] = serde_json::json!(40.0);
    std::fs::write(&saved, serde_json::to_vec(&altered).unwrap()).unwrap();
    let output = fixture.run(
        "success",
        &[
            "--baseline",
            saved.to_str().unwrap(),
            "--anomalies-only",
            "--fail-on-regression",
            "--json",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    let summary: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["regressions"], 1);
    assert_eq!(summary["improvements"], 1);
    assert_eq!(summary["cargo_exit_code"], 0);
    let rows = summary["benchmarks"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "timing_one");
    assert_eq!(rows[0]["delta_pct"], 100.0);
    assert_eq!(rows[0]["baseline_ns"], 5.0);
    assert_eq!(rows[0]["flags"][0], "regression");

    let output = fixture.run("failure", &["--save-baseline", saved.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(37));
    let retained: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(retained, altered);
    assert!(String::from_utf8_lossy(&output.stderr).contains("baseline not saved"));
    let output = fixture.run("success", &["--save-baseline", saved.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let replaced: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(replaced, baseline);

    let output = fixture.run(
        "custom",
        &["--json", "--anomalies-only", "--fail-on-regression"],
    );
    assert_eq!(output.status.code(), Some(1));
    let summary: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["custom_benchmarks"], 4);
    assert_eq!(summary["regressions"], 1);
    assert_eq!(summary["improvements"], 1);
    assert_eq!(summary["outliers"], 1);
    assert_eq!(summary["benchmarks"].as_array().unwrap().len(), 1);
    assert!(
        !summary["uncounted_custom_targets"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("custom unparsed block"));
    let output = fixture.run("samples", &["--json", "--anomalies-only"]);
    let summary: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["outliers"], 1);
    assert_eq!(summary["benchmarks"][0]["current_ns"], 10.0);

    let output = fixture.run("custom", &["--color=always"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("\x1b[1;31m"));
    assert!(stdout.contains("\x1b[32m"));
    let output = fixture.run("custom", &["--color=never", "--no-table"]);
    assert!(!output.stdout.contains(&0x1b));

    std::fs::write(&saved, br#"{"schema_version":99,"benchmarks":[]}"#).unwrap();
    let output = fixture.run("success", &["--baseline", saved.to_str().unwrap()]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("unsupported baseline schema_version")
    );
}

#[test]
fn reports_invalid_configuration_and_spawn_errors() {
    let binary = env!("CARGO_BIN_EXE_cargo-quiet-bench");
    let output = Command::new(binary)
        .arg("--compact")
        .env("CARGO_QUIET_BENCH_HIDE_SKIPPED", "invalid")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("CARGO_QUIET_BENCH_HIDE_SKIPPED must be")
    );
    let output = Command::new(binary)
        .env("PATH", "")
        .env_remove("CARGO_QUIET_BENCH_HIDE_SKIPPED")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("failed to invoke cargo bench"));
}
