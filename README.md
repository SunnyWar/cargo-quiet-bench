# cargo-quiet-bench

A Cargo subcommand that streams `cargo bench` output, hides common noise, and
prints an aggregate libtest summary. Unknown harness output and diagnostics stay
visible, so Criterion, Divan, and Iai output is not accidentally discarded.

## Install and run

Requires Rust 1.85 or newer (edition 2024).

```sh
cargo install --path .
cargo quiet-bench --hide-skipped --workspace
cargo quiet-bench --compact -p my-crate --features fast -- bench_filter
cargo quiet-bench --summary-only --json --workspace
```

Cargo discovers the installed `cargo-quiet-bench` executable on `PATH`. Direct
invocation (`cargo-quiet-bench ...`) also works.

## Options

| Wrapper option | Behavior |
| --- | --- |
| `--hide-skipped` | Hide libtest ignored lines, inline reasons, and following indented reasons. |
| `--compact` | Hide Cargo build status, blank lines, and libtest running/success/ignored lines; retain per-target result lines. |
| `--summary-only` | Also hide successful per-target result lines. |
| `--json` | Write a single JSON summary to stdout; send retained live output to stderr. |
| `--help`, `-h` | Show wrapper help. For Cargo help, run `cargo bench --help`. |

Other arguments are forwarded to `cargo bench` in their original order. The first
`--` is **retained** and ends wrapper parsing: everything after it is a harness
argument, including names that look like wrapper flags. Cargo options taking
values (such as `-p`, `--features`, and `--manifest-path`) retain their values.
Use `--option=value` for unrecognized Cargo value-taking options whose values
could collide with wrapper flags.

Set `CARGO_QUIET_BENCH_HIDE_SKIPPED=1` (or `true`) to enable skipped filtering by
default; `0` and `false` disable it. Invalid values are reported as errors.
Configuration files are not currently read.

## Summaries and failure behavior

```text
Summary: 7 ran, 2 passed, 0 failed, 3 skipped, 5 measured, 1 filtered out; 1234 ms; exit 0
```

The JSON tail has numeric fields `total`, `passed`, `failed`, `skipped`,
`measured`, `filtered_out`, `elapsed_ms`, and `exit_code`. `total` is
`passed + failed + measured`; skipped and filtered-out cases are not run.
Elapsed time includes Cargo compilation and execution.

Counts come from libtest result lines across binaries, without double-counting
individual test lines. If a target never reports a recognized result, recognized
individual lines are counted instead. Custom harnesses are passed through but
**not counted**: zero libtest counts do not imply that no custom benchmarks ran.
ANSI colors and hyperlinks are stripped only for matching, not display.

Both streams are read concurrently with bounded queues and flushed live,
line-by-line. Stream-local ordering is preserved; cross-stream ordering is not
guaranteed. Cargo's automatic terminal colors are retained where possible, but
benchmark children see pipes, not a pseudo-terminal; interactive progress may
differ. Carriage-return-only progress is delivered at newline or EOF.

Suppressed libtest lines are retained until their target's result. A failed
result replays those lines, even in summary-only mode. If Cargo exits nonzero
without a result, pending suppressed lines and hidden Cargo status lines are
replayed. Warnings, errors, failure details, and unknown lines are never
intentionally suppressed. This needs memory proportional to suppressed output
for an unfinished target (and hidden Cargo status), not the entire raw run.

Cargo's exit code is propagated, including Unix signal exits as `128 + signal`.
Spawn and stream errors produce a diagnostic and a nonzero wrapper exit.

## Development

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```
