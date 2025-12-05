use std::io::{Read, Write};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};

fn main() -> Result<()> {
    let pty_system = native_pty_system();
    let pair = pty_system.openpty(PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    })?;

    let mut cmd = CommandBuilder::new("powershell.exe");
    cmd.arg("-NoLogo");
    cmd.arg("-NoProfile");
    let mut child = pair.slave.spawn_command(cmd)?;

    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    writer.write_all(b"Write-Output 'hello from portable_pty'\r\n")?;
    writer.write_all(b"Exit 0\r\n")?;
    writer.flush()?;

    // Read PTY output on a separate thread so the main thread can enforce a timeout.
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut collected = String::new();
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let chunk = String::from_utf8_lossy(&buf[..n]);
                    print!("{chunk}");
                    collected.push_str(&chunk);
                }
                Err(e) => {
                    eprintln!("read error: {e}");
                    break;
                }
            }
        }
        let _ = done_tx.send(collected);
    });

    // Wait for PowerShell to exit, but don't hang forever.
    let timeout = Duration::from_secs(10);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > timeout {
            eprintln!("timed out waiting for powershell; sending kill");
            let _ = child.kill();
            break child.wait()?;
        }
        thread::sleep(Duration::from_millis(100));
    };

    // Give the reader thread a moment to flush remaining output.
    // Drop stdin after the process has exited to avoid sending an early EOF.
    drop(writer);
    let output = done_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();

    if !output.contains("hello from portable_pty") {
        eprintln!("did not see expected PowerShell output, raw capture:\n{output}");
    }

    println!("powershell exited with: {:?}", status);

    Ok(())
}
