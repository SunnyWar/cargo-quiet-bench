use cargo_quiet_bench::{Filter, HELP, Options, cargo_progress};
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

fn run() -> io::Result<i32> {
    let options = Options::parse(
        std::env::args_os().skip(1),
        std::env::var_os("CARGO_QUIET_BENCH_HIDE_SKIPPED"),
    )
    .map_err(|message| io::Error::new(io::ErrorKind::InvalidInput, message))?;
    if options.help {
        println!("{HELP}");
        return Ok(0);
    }
    let started = Instant::now();
    let mut command = Command::new("cargo");
    command.arg("bench");
    // Piping stderr would otherwise disable Cargo's automatic terminal colors.
    let explicit_color = options
        .forwarded
        .iter()
        .any(|arg| arg == "--color" || arg.to_str().is_some_and(|arg| arg.starts_with("--color=")));
    if io::stderr().is_terminal()
        && !explicit_color
        && std::env::var_os("CARGO_TERM_COLOR").is_none()
        && std::env::var_os("NO_COLOR").is_none()
    {
        command.args(["--color", "always"]);
    }
    let mut child = command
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
    let mut filter = Filter::new(&options);
    let mut hidden_progress = Vec::new();
    let result = (|| -> io::Result<i32> {
        for event in receiver {
            match event {
                Event::Error(error) => return Err(error),
                Event::Line { stderr, bytes } => {
                    if stderr {
                        if (options.compact || options.summary_only) && cargo_progress(&bytes) {
                            hidden_progress.push(bytes);
                        } else {
                            diagnostics.write_all(&bytes)?;
                            diagnostics.flush()?;
                        }
                    } else {
                        for line in filter.line(bytes) {
                            let destination: &mut dyn Write = if options.json {
                                &mut diagnostics
                            } else {
                                &mut output
                            };
                            destination.write_all(&line)?;
                            destination.flush()?;
                        }
                    }
                }
            }
        }
        let status = child.wait()?;
        let code = exit_code(status);
        for line in filter.finish(!status.success()) {
            if options.json {
                diagnostics.write_all(&line)?;
            } else {
                output.write_all(&line)?;
            }
        }
        if !status.success() {
            for line in hidden_progress {
                diagnostics.write_all(&line)?;
            }
        }
        diagnostics.flush()?;
        output.write_all(
            filter
                .counts
                .summary(started.elapsed().as_millis(), code, options.json)
                .as_bytes(),
        )?;
        output.flush()?;
        Ok(code)
    })();
    if result.is_err() {
        // A failed reader/writer must not leave cargo running with blocked pipes.
        let kill_result = child.kill();
        let wait_result = child.wait();
        if let Err(error) = kill_result {
            eprintln!("cargo-quiet-bench: failed to stop cargo: {error}");
        }
        if let Err(error) = wait_result {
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
        Ok(code) => {
            // process::exit preserves the full Windows exit code as well.
            std::process::exit(code);
        }
        Err(error) => {
            eprintln!("cargo-quiet-bench: {error}");
            ExitCode::FAILURE
        }
    }
}
