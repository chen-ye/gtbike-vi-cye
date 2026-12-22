//! Duplex client for ViceHook's named pipe (`\\.\pipe\ViceHook`).
//!
//! Used to inject analog left-stick steering (`pad LX=<val> 250`) when `[pipe] on = 1`
//! is enabled in `ViceHook.ini`. Reads back each JSON reply line so the pipe never stalls.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::time::{Duration, Instant};

use tokio::sync::watch;

const PIPE_PATH: &str = r"\\.\pipe\ViceHook";

#[derive(Debug, Clone, Copy, Default)]
pub struct SteerPipeCommand {
    pub active: bool,
    pub steer_norm: f32,
}

struct PipeConn {
    writer: File,
    reader: BufReader<File>,
}

impl PipeConn {
    fn open() -> std::io::Result<Self> {
        let writer = OpenOptions::new().read(true).write(true).open(PIPE_PATH)?;
        let reader = BufReader::new(writer.try_clone()?);
        Ok(Self { writer, reader })
    }

    fn send_line(&mut self, line: &str) -> std::io::Result<String> {
        self.writer.write_all(line.as_bytes())?;
        self.writer.flush()?;
        let mut reply = String::new();
        let n = self.reader.read_line(&mut reply)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "pipe closed by ViceHook",
            ));
        }
        Ok(reply)
    }
}

pub async fn run_steer_pipe_task(
    rx: watch::Receiver<SteerPipeCommand>,
    connected_tx: watch::Sender<bool>,
) {
    let mut pipe: Option<PipeConn> = None;
    let mut last_attempt = Instant::now() - Duration::from_secs(5);
    let mut last_sent_norm: Option<f32> = None;
    let mut last_sent_at = Instant::now() - Duration::from_secs(5);
    let mut was_active = false;
    let mut logged_offline = false;
    let mut tick = tokio::time::interval(Duration::from_millis(40)); // 25 Hz check

    loop {
        tick.tick().await;
        let cmd = *rx.borrow();

        if !cmd.active {
            if was_active {
                if let Some(mut conn) = pipe.take() {
                    let res = tokio::task::spawn_blocking(move || {
                        let r = conn.send_line("pad LX=0.000 50\n");
                        (conn, r)
                    })
                    .await;
                    match res {
                        Ok((conn, Ok(_))) => pipe = Some(conn),
                        _ => {
                            let _ = connected_tx.send(false);
                        }
                    }
                }
                last_sent_norm = None;
                was_active = false;
            }
            continue;
        }
        was_active = true;

        if pipe.is_none() {
            if last_attempt.elapsed() < Duration::from_secs(1) {
                continue;
            }
            last_attempt = Instant::now();
            match tokio::task::spawn_blocking(|| {
                let mut conn = PipeConn::open()?;
                let _ = conn.send_line("pad CONNECT\n")?;
                Ok::<PipeConn, std::io::Error>(conn)
            })
            .await
            {
                Ok(Ok(conn)) => {
                    pipe = Some(conn);
                    logged_offline = false;
                    last_sent_norm = None;
                    let _ = connected_tx.send(true);
                    eprintln!("\n[PIPE] Connected to {PIPE_PATH} (pad CONNECT sent).");
                }
                _ => {
                    let _ = connected_tx.send(false);
                    if !logged_offline {
                        logged_offline = true;
                        eprintln!(
                            "\n[PIPE] Could not open {PIPE_PATH}. Enable [pipe] on = 1 in ViceHook.ini and restart GTA VI for pipe steering."
                        );
                    }
                    continue;
                }
            }
        }

        let norm = cmd.steer_norm.clamp(-1.0, 1.0);
        let changed = last_sent_norm.is_none_or(|prev| (norm - prev).abs() > 0.005);
        let refresh_due = last_sent_at.elapsed() >= Duration::from_millis(120);
        if !changed && !refresh_due {
            continue;
        }

        let line = format!("pad LX={norm:.3} 250\n");
        if let Some(mut conn) = pipe.take() {
            let res = tokio::task::spawn_blocking(move || {
                let r = conn.send_line(&line);
                (conn, r)
            })
            .await;

            match res {
                Ok((conn, Ok(_))) => {
                    pipe = Some(conn);
                    last_sent_norm = Some(norm);
                    last_sent_at = Instant::now();
                }
                _ => {
                    // Game or ViceHook closed; retry quietly on next backoff window.
                    pipe = None;
                    last_sent_norm = None;
                    let _ = connected_tx.send(false);
                }
            }
        }
    }
}
