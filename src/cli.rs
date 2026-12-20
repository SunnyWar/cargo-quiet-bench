use crate::ColorMode;
use std::ffi::OsString;
use std::path::PathBuf;

pub const HELP: &str = "\
Usage: cargo quiet-bench [WRAPPER OPTIONS] [CARGO BENCH OPTIONS] [-- HARNESS OPTIONS]

Default: compact, hide skipped, automatic color, final summary and benchmark table.
    --verbose, --raw             Disable filtering (retain original chatter)
    --compact, --no-compact      Enable/disable compact filtering
    --hide-skipped, --show-skipped
    --color <auto|always|never>  Wrapper and Cargo color policy
    --summary-only              Only final aggregate on stdout; diagnostics on stderr
    --no-live, --quiet-stream    No streaming stdout; retain final table/summary
    --json                      One JSON object on stdout; live output on stderr
    --table, --no-table          Enable/disable final table (not in summary-only/JSON)
    --baseline <path>           Compare against a versioned JSON baseline
    --save-baseline <path>      Save timings after a successful run
    --baseline-cache            Load target/quiet-bench-baseline.json
    --save-baseline-cache       Save to that cache (never enabled implicitly)
    --anomalies-only            Report failures, threshold regressions and outliers
    --regression-threshold <pct>  Nonnegative percentage, default 5.0
    --fail-on-regression        Return 1 for threshold regressions if Cargo succeeded
    --help, -h                  Show wrapper help

Unknown arguments and -- itself are forwarded unchanged to cargo bench.
Use cargo bench --help for Cargo options. Unknown harness lines are retained.";

#[derive(Default)]
pub struct Environment {
    pub hide_skipped: Option<OsString>,
    pub no_compact: Option<OsString>,
    pub raw: Option<OsString>,
}

impl Environment {
    pub fn read() -> Self {
        Self {
            hide_skipped: std::env::var_os("CARGO_QUIET_BENCH_HIDE_SKIPPED"),
            no_compact: std::env::var_os("CARGO_QUIET_BENCH_NO_COMPACT"),
            raw: std::env::var_os("CARGO_QUIET_BENCH_RAW"),
        }
    }
}

#[derive(Debug)]
pub struct Options {
    pub hide_skipped: bool,
    pub compact: bool,
    pub raw: bool,
    pub summary_only: bool,
    pub no_live: bool,
    pub json: bool,
    pub table: bool,
    pub color: ColorMode,
    pub baseline: Option<PathBuf>,
    pub save_baseline: Option<PathBuf>,
    pub anomalies_only: bool,
    pub regression_threshold: f64,
    pub fail_on_regression: bool,
    pub help: bool,
    pub forwarded: Vec<OsString>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            hide_skipped: true,
            compact: true,
            raw: false,
            summary_only: false,
            no_live: false,
            json: false,
            table: true,
            color: ColorMode::Auto,
            baseline: None,
            save_baseline: None,
            anomalies_only: false,
            regression_threshold: 5.0,
            fail_on_regression: false,
            help: false,
            forwarded: Vec::new(),
        }
    }
}

fn env_bool(value: &Option<OsString>, name: &str) -> Result<Option<bool>, String> {
    match value.as_deref().and_then(|value| value.to_str()) {
        Some("1" | "true") => Ok(Some(true)),
        Some("0" | "false") => Ok(Some(false)),
        None if value.is_none() => Ok(None),
        _ => Err(format!("{name} must be 1/true or 0/false")),
    }
}

impl Options {
    pub fn parse(
        args: impl IntoIterator<Item = OsString>,
        environment: &Environment,
    ) -> Result<Self, String> {
        let mut options = Self::default();
        if let Some(value) = env_bool(&environment.hide_skipped, "CARGO_QUIET_BENCH_HIDE_SKIPPED")?
        {
            options.hide_skipped = value;
        }
        if let Some(value) = env_bool(&environment.no_compact, "CARGO_QUIET_BENCH_NO_COMPACT")? {
            options.compact = !value;
        }
        options.raw = env_bool(&environment.raw, "CARGO_QUIET_BENCH_RAW")?.unwrap_or(false);
        let mut args = args.into_iter().peekable();
        if args.peek().is_some_and(|arg| arg == "quiet-bench") {
            args.next();
        }
        let mut passthrough = false;
        let mut cargo_value = false;
        let mut load_cache = false;
        let mut save_cache = false;
        while let Some(arg) = args.next() {
            if passthrough || cargo_value {
                options.forwarded.push(arg);
                cargo_value = false;
                continue;
            }
            let text = arg.to_str().unwrap_or("");
            let (flag, inline) = text.split_once('=').map_or((text, None), |(key, value)| {
                (key, Some(OsString::from(value)))
            });
            if matches!(
                flag,
                "--color" | "--baseline" | "--save-baseline" | "--regression-threshold"
            ) {
                let value = inline
                    .or_else(|| args.next())
                    .ok_or_else(|| format!("{flag} requires a value"))?;
                if value.is_empty() || value == "--" {
                    return Err(format!("{flag} requires a value"));
                }
                match flag {
                    "--color" => {
                        options.color = match value.to_str() {
                            Some("auto") => ColorMode::Auto,
                            Some("always") => ColorMode::Always,
                            Some("never") => ColorMode::Never,
                            _ => return Err("--color must be auto, always, or never".into()),
                        };
                    }
                    "--baseline" => {
                        options.baseline = Some(value.into());
                        load_cache = false;
                    }
                    "--save-baseline" => {
                        options.save_baseline = Some(value.into());
                        save_cache = false;
                    }
                    "--regression-threshold" => {
                        options.regression_threshold = value
                            .to_str()
                            .and_then(|text| text.parse::<f64>().ok())
                            .filter(|value| value.is_finite() && *value >= 0.0)
                            .ok_or(
                                "--regression-threshold must be a finite nonnegative percentage",
                            )?;
                    }
                    _ => unreachable!(),
                }
                continue;
            }
            match text {
                "--" => {
                    passthrough = true;
                    options.forwarded.push(arg);
                }
                "--verbose" | "--raw" => options.raw = true,
                "--compact" => options.compact = true,
                "--no-compact" => options.compact = false,
                "--hide-skipped" => options.hide_skipped = true,
                "--show-skipped" => options.hide_skipped = false,
                "--summary-only" => options.summary_only = true,
                "--no-live" | "--quiet-stream" => options.no_live = true,
                "--json" => options.json = true,
                "--table" => options.table = true,
                "--no-table" => options.table = false,
                "--baseline-cache" => load_cache = true,
                "--save-baseline-cache" => save_cache = true,
                "--anomalies-only" => options.anomalies_only = true,
                "--fail-on-regression" => options.fail_on_regression = true,
                "--help" | "-h" => options.help = true,
                _ => {
                    cargo_value = matches!(
                        text,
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
                            | "--config"
                            | "--message-format"
                            | "--lockfile-path"
                            | "--artifact-dir"
                            | "-Z"
                    );
                    options.forwarded.push(arg);
                }
            }
        }
        let cache = options.cargo_target_dir().join("quiet-bench-baseline.json");
        if load_cache {
            options.baseline = Some(cache.clone());
        }
        if save_cache {
            options.save_baseline = Some(cache);
        }
        if options.raw {
            options.compact = false;
            options.hide_skipped = false;
        }
        if options.summary_only || options.json {
            options.table = false;
        }
        Ok(options)
    }

    fn cargo_target_dir(&self) -> PathBuf {
        let mut directory = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target"));
        let mut args = self.forwarded.iter();
        while let Some(arg) = args.next() {
            if arg == "--" {
                break;
            }
            if arg == "--target-dir" {
                if let Some(value) = args.next() {
                    directory = value.into();
                }
            } else if let Some(value) = arg
                .to_str()
                .and_then(|arg| arg.strip_prefix("--target-dir="))
            {
                directory = value.into();
            }
        }
        directory
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        Options::parse(args.iter().map(OsString::from), &Environment::default())
    }

    #[test]
    fn defaults_and_forwarding_preserve_values_and_delimiter() {
        let options = parse(&[
            "quiet-bench",
            "-p",
            "--raw",
            "--features",
            "--json",
            "--color=never",
            "--",
            "--summary-only",
            "--baseline",
            "filter",
        ])
        .unwrap();
        assert!(options.compact && options.hide_skipped && options.table);
        assert!(!options.raw && !options.json && !options.summary_only);
        assert_eq!(
            options.forwarded,
            [
                "-p",
                "--raw",
                "--features",
                "--json",
                "--",
                "--summary-only",
                "--baseline",
                "filter"
            ]
            .map(OsString::from)
        );
        assert_eq!(options.color, ColorMode::Never);
    }

    #[test]
    fn validates_values_and_output_mode_precedence() {
        for args in [
            vec!["--baseline"],
            vec!["--color=invalid"],
            vec!["--regression-threshold=-1"],
            vec!["--regression-threshold=NaN"],
            vec!["--regression-threshold=inf"],
        ] {
            assert!(parse(&args).is_err());
        }
        let options = parse(&["--raw", "--summary-only", "--table"]).unwrap();
        assert!(!options.compact && !options.hide_skipped && !options.table);
        assert!(!parse(&["--json", "--table"]).unwrap().table);
        let options = parse(&[
            "--baseline-cache",
            "--save-baseline-cache",
            "--target-dir",
            "build",
        ])
        .unwrap();
        assert_eq!(
            options.baseline,
            Some(PathBuf::from("build").join("quiet-bench-baseline.json"))
        );
        assert_eq!(options.save_baseline, options.baseline);
    }

    #[test]
    fn environment_overrides_are_validated_and_cli_can_override() {
        let env = Environment {
            hide_skipped: Some("false".into()),
            no_compact: Some("1".into()),
            raw: None,
        };
        let options = Options::parse(["--compact".into()], &env).unwrap();
        assert!(options.compact);
        assert!(!options.hide_skipped);
        assert!(
            Options::parse(
                [],
                &Environment {
                    raw: Some("yes".into()),
                    ..Environment::default()
                }
            )
            .is_err()
        );
    }
}
