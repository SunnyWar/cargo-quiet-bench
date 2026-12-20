use std::io::{self, Write};

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(args.first().map(String::as_str), Some("bench"));
    if let Ok(path) = std::env::var("FAKE_CARGO_ARGS") {
        std::fs::write(path, args.join("\n")).unwrap();
    }
    let mode = std::env::var("FAKE_CARGO_MODE").unwrap();
    if mode == "custom" {
        println!("Benchmarking sort: Analyzing");
        println!("sort time: [10 ns 12 ns 14 ns]");
        println!("change: [+10% +20% +30%] (p = 0.00 < 0.05)");
        println!("Performance has regressed.");
        println!("Found 1 outliers among 100 measurements (1.00%)");
        println!("Benchmarking faster: Analyzing");
        println!("faster time: [6 ns 8 ns 10 ns]");
        println!("change: [-30% -20% -10%]");
        println!("Performance has improved.");
        println!("timer fastest │ slowest │ median │ mean │ samples │ iters");
        println!("├─ divan_sort  10 ns │ 30 ns │ 20 ns │ 21 ns │ 100 │ 1");
        println!("iai_sort");
        println!("  Instructions: 1234 (No change)");
        println!("custom unparsed block");
        return;
    }
    if mode == "samples" {
        for sample in [10, 10, 10, 10, 100] {
            println!("test sampled ... bench: {sample} ns/iter");
        }
        return;
    }
    // Exceed pipe capacity before stdout, exposing serial-reader deadlocks.
    for index in 0..2000 {
        eprintln!("   Compiling dependency{index} v0.1.0");
    }
    eprintln!("warning: retain this diagnostic");
    println!("running 4 tests");
    println!("test success ... ok");
    println!("\x1b[33mtest skipped ... ignored, unavailable\x1b[0m");
    println!("    skip reason");
    println!("test timing_one ... bench: 10 ns/iter (+/- 1)");
    println!("test timing_two ... bench: 20 ns/iter (+/- 2)");
    println!("Criterion custom output remains visible");
    if mode == "unfinished" {
        eprintln!("error: benchmark process crashed");
        std::process::exit(37);
    }
    println!("test result: ok. 1 passed; 0 failed; 1 ignored; 2 measured; 3 filtered out; finished in 0.00s");
    if mode == "after-result" {
        std::process::exit(37);
    }
    if mode == "failure" {
        println!("running 2 tests");
        println!("test before_failure ... ok");
        println!("test broken ... FAILED");
        println!("failures:");
        println!("    assertion failed: important details");
        println!("test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s");
        eprintln!("error: bench failed");
        std::process::exit(37);
    }
    // No final newline, and invalid UTF-8 must not truncate the stream.
    io::stdout().write_all(b"custom tail \xff").unwrap();
}
