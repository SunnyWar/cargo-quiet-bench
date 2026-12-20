use crate::{BenchmarkRecord, Harness, Status};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::Path;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    schema_version: u32,
    benchmarks: Vec<BaselineRecord>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BaselineRecord {
    target: String,
    name: String,
    harness: Harness,
    current_ns: f64,
}

impl Default for Baseline {
    fn default() -> Self {
        Self {
            schema_version: 1,
            benchmarks: Vec::new(),
        }
    }
}

impl Baseline {
    pub fn load(path: &Path) -> io::Result<Self> {
        let result = (|| {
            let baseline: Self = serde_json::from_reader(std::fs::File::open(path)?)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            baseline.validate()?;
            Ok(baseline)
        })();
        result.map_err(|error: io::Error| {
            io::Error::new(
                error.kind(),
                format!("cannot load baseline {}: {error}", path.display()),
            )
        })
    }

    fn validate(&self) -> io::Result<()> {
        if self.schema_version != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported baseline schema_version (expected 1)",
            ));
        }
        let mut keys = std::collections::HashSet::new();
        for record in &self.benchmarks {
            if record.target.is_empty()
                || record.name.is_empty()
                || !record.current_ns.is_finite()
                || record.current_ns <= 0.0
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "baseline records require target, name, and finite positive current_ns",
                ));
            }
            if !keys.insert((&record.target, &record.name, record.harness)) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "duplicate baseline benchmark key",
                ));
            }
        }
        Ok(())
    }

    pub fn from_records(records: &[BenchmarkRecord]) -> Self {
        Self {
            schema_version: 1,
            benchmarks: records
                .iter()
                .filter(|record| record.status != Status::Failed)
                .filter_map(|record| {
                    record
                        .current_ns
                        .filter(|time| time.is_finite() && *time > 0.0)
                        .map(|current_ns| BaselineRecord {
                            target: record.target.clone(),
                            name: record.name.clone(),
                            harness: record.harness,
                            current_ns,
                        })
                })
                .collect(),
        }
    }

    pub fn find(&self, record: &BenchmarkRecord) -> Option<f64> {
        self.benchmarks
            .iter()
            .find(|previous| {
                previous.target == record.target
                    && previous.name == record.name
                    && previous.harness == record.harness
            })
            .map(|previous| previous.current_ns)
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        self.validate()?;
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)?;
        }
        let mut temporary = path.as_os_str().to_os_string();
        temporary.push(format!(".{}.tmp", std::process::id()));
        let temporary = std::path::PathBuf::from(temporary);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let result = (|| {
            serde_json::to_writer_pretty(&mut file, self).map_err(io::Error::other)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temporary, path)
        })();
        if result.is_err() {
            if let Err(error) = std::fs::remove_file(&temporary) {
                eprintln!("cargo-quiet-bench: cannot remove baseline temporary file: {error}");
            }
        }
        result.map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("cannot save baseline {}: {error}", path.display()),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BenchmarkParser, Flag};

    #[test]
    fn compares_by_target_name_and_harness_and_handles_zero_baselines() {
        let mut parser = BenchmarkParser::default();
        parser.line("t", "test slow ... bench: 100 ns/iter");
        parser.line("t", "test fast ... bench: 100 ns/iter");
        let baseline = Baseline::from_records(&parser.records);
        let mut current = BenchmarkParser::default();
        current.line("t", "test slow ... bench: 110 ns/iter");
        current.line("t", "test fast ... bench: 80 ns/iter");
        current.line("other", "test slow ... bench: 1000 ns/iter");
        current.analyze(&baseline).unwrap();
        assert!((current.records[0].delta_pct.unwrap() - 10.0).abs() < 0.0001);
        assert!(current.records[0].flags.contains(&Flag::Regression));
        assert!(current.records[1].flags.contains(&Flag::Improvement));
        assert_eq!(current.records[2].delta_pct, None);
        let mut boundary = BenchmarkParser::default();
        boundary.line("t", "test slow ... bench: 105 ns/iter");
        boundary.analyze(&baseline).unwrap();
        assert_eq!(boundary.records[0].delta_pct, Some(5.0));
        assert!(!boundary.records[0].regression(5.0));
        assert!(boundary.records[0].regression(4.99));
        for data in [
            r#"{"schema_version":2,"benchmarks":[]}"#,
            r#"{"schema_version":1,"benchmarks":[{"target":"t","name":"b","harness":"libtest","current_ns":0}]}"#,
            r#"{"schema_version":1,"benchmarks":[{"target":"t","name":"b","harness":"libtest","current_ns":1},{"target":"t","name":"b","harness":"libtest","current_ns":2}]}"#,
        ] {
            assert!(
                serde_json::from_str::<Baseline>(data)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
    }
}
