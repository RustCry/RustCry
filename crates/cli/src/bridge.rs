//! `rustcry bridge`: started by Claude Code, not by the person. It carries the
//! lines of its MCP server to and from the RustCry that is open, where the
//! tools are served. It reads and decides nothing.

use std::{env, io, io::Write as _, os::unix::net::UnixStream, process::ExitCode, thread};

/// Carries until either side closes.
pub fn run() -> ExitCode {
    match carry() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rustcry bridge: {}", error.kind());
            ExitCode::FAILURE
        }
    }
}

fn carry() -> io::Result<()> {
    let set = |name| env::var(name).map_err(|_| io::Error::from(io::ErrorKind::NotFound));
    let mut stream = UnixStream::connect(set("RUSTCRY_BRIDGE_SOCKET")?)?;
    writeln!(stream, "{}", set("RUSTCRY_BRIDGE_KEY")?)?;
    let mut to_rustcry = stream.try_clone()?;
    thread::spawn(move || {
        let copied = io::copy(&mut io::stdin().lock(), &mut to_rustcry);
        // Its input closed: nothing more will be asked.
        if copied.is_ok() {
            let _ = to_rustcry.shutdown(std::net::Shutdown::Write);
        }
    });
    // Each message is one line, so each one leaves as it arrives.
    io::copy(&mut stream, &mut io::stdout().lock())?;
    Ok(())
}
