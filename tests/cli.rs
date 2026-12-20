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
        "bench\n-p\ndemo\n--features\nfast\n--\nfilter\n--compact"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("test skipped"));
    assert!(!stdout.contains("skip reason"));
    assert!(stdout.contains("test success ... ok"));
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
    assert!(String::from_utf8_lossy(&output.stderr).contains("Compiling dependency1999"));

    let output = fixture.run("success", &["--summary-only", "--json"]);
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1);
    assert!(stdout.starts_with("{\"total\":3,\"passed\":1,\"failed\":0,\"skipped\":1,\"measured\":2,\"filtered_out\":3,\"elapsed_ms\":"));
    assert!(stdout.ends_with(",\"exit_code\":0}\n"));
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
    assert!(stdout.starts_with("{\"total\":3,\"passed\":1"));
    assert!(stdout.ends_with(",\"exit_code\":37}\n"));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("test success ... ok"));
    assert!(stderr.contains("test skipped"));
    assert!(stderr.contains("skip reason"));
    assert!(stderr.contains("Compiling dependency1999"));
    assert!(stderr.contains("error: benchmark process crashed"));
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
