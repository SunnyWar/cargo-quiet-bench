# cargo-quiet-bench

A Rust 2024 Cargo subcommand for quieter benchmark runs, color-coded anomalies,
historical timing comparisons, and a compact final table. Requires Rust 1.85+.

## Install and run

```sh
cargo install --path .
cargo quiet-bench --workspace
cargo quiet-bench -p my-crate --features fast -- bench_filter
cargo quiet-bench --save-baseline target/bench-baseline.json
cargo quiet-bench --baseline target/bench-baseline.json --anomalies-only --fail-on-regression
cargo quiet-bench --summary-only --json --workspace
```

Cargo discovers `cargo-quiet-bench` on `PATH`; direct invocation also works.

## Minimal defaults and output modes

By default, compact filtering and hiding ignored/skipped cases are enabled.
Known Cargo status, libtest progress/results, and parsed custom benchmark rows
are suppressed. A final aggregate summary and aligned table are printed:

```text
Summary: 2 ran, 0 passed, 0 failed, 3 skipped, 2 measured, 0 filtered out; 1234 ms; exit 0; 1 regressions, 0 improvements, 0 outliers; 0 custom benchmarks parsed; 0 targets with uncounted custom output

Target          Benchmark  Time       Delta    Status
benches/run.rs  sort       12.000 ns  +20.00%  REGRESSION
benches/run.rs  lookup     10.000 ns  -        ok
```

Warnings, compiler errors, panics, failure details, and **unknown harness lines
are never intentionally discarded**. They can still produce live output.

| Option | Behavior |
| --- | --- |
| `--verbose`, `--raw` | Disable filtering and retain full Cargo/harness chatter. |
| `--compact`, `--no-compact` | Enable/disable compact filtering. |
| `--hide-skipped`, `--show-skipped` | Control skipped lines/reasons and skipped table rows. |
| `--summary-only` | Only the final aggregate on stdout, no live benchmark rows or table. Retained unknown output, diagnostics, and failure replay go to stderr. |
| `--no-live`, `--quiet-stream` | No streaming stdout; the final summary/table remain. Unknown output and diagnostics stay visible on stderr. |
| `--json` | Exactly one JSON object on stdout; retained live output/replay goes to stderr. No text table. |
| `--table`, `--no-table` | Control the final aligned table (default on). |
| `--color auto\|always\|never` | Color policy for wrapper output and Cargo. Default `auto`. |
| `--baseline <path>` | Load an existing baseline; missing/invalid files are errors. |
| `--save-baseline <path>` | Save all valid timings, regardless of table filtering, after a successful run. |
| `--baseline-cache` | Explicitly load `target/quiet-bench-baseline.json`. |
| `--save-baseline-cache` | Explicitly save that cache. |
| `--anomalies-only` | Filter final table/JSON records to failures, threshold regressions, and outliers; aggregate counts still describe the full run. |
| `--regression-threshold <pct>` | Finite nonnegative percentage; default `5.0`. Regressions must be strictly above it to trigger the gate/filter. |
| `--fail-on-regression` | Return 1 for threshold regressions only if Cargo otherwise succeeded. |
| `--help`, `-h` | Wrapper help; use `cargo bench --help` for Cargo help. |

`--summary-only` and `--json` always disable tables, even with `--table`.
Summary/no-live controls take precedence over verbosity for known live rows;
unknown lines are routed to stderr rather than silently lost. `--raw` disables
compact/skipped filtering regardless of those flags.

Other arguments retain their order and are forwarded to `cargo bench`. The first
`--` is **retained** and ends wrapper parsing, so flags after it are harness
arguments. Cargo value-taking options such as `-p`, `--features`, and
`--manifest-path` retain their values even when they resemble wrapper flags.
Use `--option=value` for unrecognized Cargo options whose values could collide
with wrapper flags. Wrapper value options accept both `--flag value` and
`--flag=value`. `--color` before the delimiter belongs to the wrapper, which
also supplies Cargo's color setting.

## Color and environment

Failures/regressions are bold red, outliers/warnings/skipped yellow,
improvements/clean passes green, and metadata/timing dim gray. Automatic color
checks stdout and stderr terminals independently. `NO_COLOR` disables automatic
color, including when `CLICOLOR_FORCE` is nonzero; explicit `--color=always`
overrides it. `--color=never` disables generated color.

ANSI CSI colors and OSC hyperlinks are stripped **only for matching**. Original
output bytes, including harness-owned ANSI, are preserved for display/replay;
`--color=never` cannot remove escapes a custom harness independently emits.

Boolean environment overrides accept `1`/`true` and `0`/`false`:

- `CARGO_QUIET_BENCH_HIDE_SKIPPED`: override the default skipped filtering.
- `CARGO_QUIET_BENCH_NO_COMPACT`: disable compact filtering.
- `CARGO_QUIET_BENCH_RAW`: enable raw output.

CLI flags override the environment; invalid values are errors. Cache flags honor
`--target-dir` or `CARGO_TARGET_DIR`, falling back to `target/` relative to the
current directory. They do not discover Cargo configuration/workspace roots.
No baseline file is read or created without an explicit baseline/cache flag.

## Records, baselines, and anomalies

Each record contains `target`, `name`, `harness`, `status`, `current_ns`,
`baseline_ns`, `delta_pct`, and `flags`. Timings are normalized to nanoseconds.
Records are matched by **target + benchmark name + harness**, not name alone.

Recognized formats:

- **libtest:** `test name ... bench: N ns/iter`, passed/failed/ignored statuses,
  and complete result lines. Result counts replace observed line counts per
  target, avoiding double-counting.
- **Criterion:** `Benchmarking name`, `name time: [low estimate high]`,
  `change: [low% estimate% high%]`, performance regression/improvement markers,
  and `Found N outliers among ...`. The middle estimate is used.
- **Divan:** timing rows with `│` separators following a
  fastest/slowest/median/samples header; the median column is used.
- **Iai:** a benchmark heading followed by `Instructions: N ...` identifies a
  record, but instruction counts are **not** converted into wall-clock time.
  The raw metric remains visible.

Unknown or changed formats remain pass-through. Targets with unparsed custom
output are noted in the summary; libtest counts are **not** inferred from them.
`custom_benchmarks` separately counts extracted Criterion/Divan/Iai records.
Plain libtest does not supply historical baselines: use explicit baseline files.

Baseline schema:

```json
{
  "schema_version": 1,
  "benchmarks": [
    {"target": "benches/run.rs", "name": "sort", "harness": "libtest", "current_ns": 10.0}
  ]
}
```

Unsupported versions, duplicate keys, invalid JSON, empty names/targets, and
nonpositive/nonfinite baseline timings are errors. Baselines are written via a
temporary sibling file and renamed into place. Failed runs (including gated
regressions) do not overwrite baselines. Only positive timed records are saved.

With a matching baseline, delta is `(current - baseline) / baseline * 100`;
baseline comparison takes precedence over harness-reported direction/delta.
Without a baseline, Criterion's reported delta/markers are used. A regression
marker without a numeric delta is retained as a flag, but cannot exceed a
percentage threshold and does not trigger `--fail-on-regression`.

Repeated timings for the same target/name/harness are real samples, summarized
by their median. The optional recognized `samples: [10 ns 11 ns ...]` line can
also supply samples for the active record. At least five samples are required
for local MAD detection: modified Z-score above 3.5 marks an outlier. When MAD
is zero, any nonmedian value is flagged. Criterion's confidence-interval bounds
and Divan's aggregate columns are **not samples**; Criterion's own reported
outliers are retained independently.

## JSON schema

`--json` emits one newline-terminated object with `schema_version: 1`:

- `total`, `passed`, `failed`, `skipped`, `measured`, `filtered_out`: libtest
  counts; `total = passed + failed + measured`.
- `elapsed_ms`: compilation/execution wall time.
- `cargo_exit_code`, `exit_code`: original Cargo status and effective wrapper
  status (possibly 1 for the regression gate).
- `regressions`, `improvements`, `outliers`, `custom_benchmarks`: record counts.
- `uncounted_custom_targets`: target labels with unparsed custom output.
- `benchmarks`: final report records, filtered by anomalies/skipped options;
  **omitted** in `--summary-only`.

Record harnesses are `libtest`, `criterion`, `divan`, `iai`, or `unknown`
(synthetic target failures); statuses are `passed`, `failed`, `skipped`, or
`measured`. Flags are `failure`, `regression`, `improvement`, and `outlier`.
Unavailable timing/delta values are JSON `null`, displayed as `-` in the table.

## Streaming and failure safety

Both pipes are drained concurrently through a bounded queue and flushed
line-by-line. Suppressed lines are held for the current target, replayed when
failure is recognized or Cargo exits nonzero, and discarded when the next
successful target starts. The last target is retained through process exit
even after an `ok` result, covering a late crash. Failures are replayed on stderr
in summary-only, no-live, and JSON modes. Unknown blocks are already visible;
raw mode retains all chatter without needing replay.

Target labels come from Cargo launch metadata; libtest stdout boundaries are
used to avoid assigning rows to the wrong target when stderr arrives late.
Duplicate workspace source labels are disambiguated with their executable
filenames (including Cargo's hash); changing build configuration may consequently
require a fresh baseline for those targets.
When metadata is unavailable, labels are `target-N`. Cross-stream ordering is
not guaranteed; custom harnesses without reliable target/result boundaries have
best-effort target attribution. Use separate `--bench` runs for unambiguous
custom-harness baselines. Memory is proportional to suppressed current-target
output (including its status), not all raw workspace output.

Child processes see pipes, not a pseudo-terminal; interactive progress can
differ. Carriage-return-only progress is delivered at newline/EOF. Cargo exit
codes are preserved, including Unix signals as `128 + signal`. Spawn, I/O,
baseline, and configuration failures are reported explicitly with a nonzero
wrapper status.

## Development

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```
