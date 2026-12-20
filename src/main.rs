use cargo_quiet_bench::{
    Baseline, Environment, Filter, HELP, Options, OutputLine, RunSummary, Status,
};
use std::io::{self, BufRead, BufReader, IsTerminal, Write};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{self, SyncSender};
use std::thread;
use std::time::Instant;

enum Event {
    Line { stderr: bool, bytes: Vec<u8> },
    Error(io::Error),
}

fn read_stream(stream: impl io::Read, stderr: bool, sender: SyncSender<Event>) {
    let mut reader = BufReader::new(stream);
    loop {
        let mut bytes = Vec::new();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) => break,
            Ok(_) => {
                if sender.send(Event::Line { stderr, bytes }).is_err() {
                    break;
                }
            }
            Err(error) => {
                let _ = sender.send(Event::Error(error));
                break;
            }
        }
    }
}

struct Destinations<'a> {
    stdout: &'a mut dyn Write,
    stderr: &'a mut dyn Write,
    stdout_color: bool,
    stderr_color: bool,
    diagnostic_only: bool,
}

impl Destinations<'_> {
    fn write(&mut self, line: OutputLine) -> io::Result<()> {
        let (destination, color) = if line.stderr || self.diagnostic_only {
            (&mut self.stderr, self.stderr_color)
        } else {
            (&mut self.stdout, self.stdout_color)
        };
        destination.write_all(&line.display(color))?;
        destination.flush()
    }
}

fn run() -> io::Result<i32> {
    let options = Options::parse(std::env::args_os().skip(1), &Environment::read())
        .map_err(|message| io::Error::new(io::ErrorKind::InvalidInput, message))?;
    if options.help {
        println!("{HELP}");
        return Ok(0);
    }
    let baseline = options
        .baseline
        .as_ref()
        .map(|path| Baseline::load(path))
        .transpose()?
        .unwrap_or_default();
    let no_color = std::env::var_os("NO_COLOR").is_some();
    let force =
        std::env::var_os("CLICOLOR_FORCE").is_some_and(|value| !value.is_empty() && value != "0");
    let stdout_color = options
        .color
        .enabled(io::stdout().is_terminal(), no_color, force);
    let stderr_color = options
        .color
        .enabled(io::stderr().is_terminal(), no_color, force);
    let started = Instant::now();
    let mut child = Command::new("cargo")
        .arg("bench")
        .args(["--color", if stderr_color { "always" } else { "never" }])
        .args(&options.forwarded)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("failed to invoke cargo bench: {error}"),
            )
        })?;
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let (sender, receiver) = mpsc::sync_channel(64);
    let stdout_sender = sender.clone();
    let stdout_thread = thread::spawn(move || read_stream(stdout, false, stdout_sender));
    let stderr_thread = thread::spawn(move || read_stream(stderr, true, sender));
    let mut output = io::stdout().lock();
    let mut diagnostics = io::stderr().lock();
    let mut destinations = Destinations {
        stdout: &mut output,
        stderr: &mut diagnostics,
        stdout_color,
        stderr_color,
        diagnostic_only: options.summary_only || options.json || options.no_live,
    };
    let mut filter = Filter::new(&options);
    let mut child_reaped = false;
    let result = (|| -> io::Result<i32> {
        for event in receiver {
            match event {
                Event::Error(error) => return Err(error),
                Event::Line { stderr, bytes } => {
                    for line in filter.line(stderr, bytes) {
                        destinations.write(line)?;
                    }
                }
            }
        }
        let status = child.wait()?;
        child_reaped = true;
        let cargo_code = exit_code(status);
        for line in filter.finish(!status.success()) {
            destinations.write(line)?;
        }
        if let Err(error) = filter.parser.analyze(&baseline) {
            if cargo_code == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, error));
            }
            writeln!(destinations.stderr, "cargo-quiet-bench: {error}")?;
        }
        let summary = RunSummary::new(
            filter.counts,
            &filter.parser.records,
            filter.uncounted_targets(),
            started.elapsed().as_millis(),
            cargo_code,
            &options,
        );
        if let Some(path) = &options.save_baseline {
            if summary.exit_code == 0
                && !filter
                    .parser
                    .records
                    .iter()
                    .any(|record| record.status == Status::Failed)
            {
                Baseline::from_records(&filter.parser.records).save(path)?;
            } else {
                writeln!(
                    destinations.stderr,
                    "cargo-quiet-bench: baseline not saved because the run failed"
                )?;
            }
        }
        if options.json {
            serde_json::to_writer(&mut destinations.stdout, &summary).map_err(io::Error::other)?;
            destinations.stdout.write_all(b"\n")?;
        } else {
            destinations
                .stdout
                .write_all(summary.text(stdout_color).as_bytes())?;
            if options.table {
                destinations.stdout.write_all(
                    summary
                        .table(options.regression_threshold, stdout_color)
                        .as_bytes(),
                )?;
            }
        }
        destinations.stdout.flush()?;
        destinations.stderr.flush()?;
        Ok(summary.exit_code)
    })();
    if result.is_err() && !child_reaped {
        // Stop Cargo on a reader/writer error rather than leave blocked pipes behind.
        if let Err(error) = child.kill() {
            eprintln!("cargo-quiet-bench: failed to stop cargo: {error}");
        }
        if let Err(error) = child.wait() {
            eprintln!("cargo-quiet-bench: failed to reap cargo: {error}");
        }
    }
    for reader in [stdout_thread, stderr_thread] {
        if reader.join().is_err() {
            return Err(io::Error::other("cargo output reader panicked"));
        }
    }
    result
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    1
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("cargo-quiet-bench: {error}");
            ExitCode::FAILURE
        }
    }
}
