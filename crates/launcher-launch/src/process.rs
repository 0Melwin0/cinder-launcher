//! Spawn the game, capture its output to a log file and a live channel.

use crate::logs::{LogDecoder, LogLine};
use crate::{LaunchCommand, LaunchError};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

pub struct GameProcess {
    child: tokio::process::Child,
    pub pid: Option<u32>,
    pub log_path: PathBuf,
    pump: JoinHandle<()>,
}

impl GameProcess {
    /// Wait for exit; the log file is complete when this returns.
    pub async fn wait(mut self) -> Result<ExitStatus, LaunchError> {
        let status = self
            .child
            .wait()
            .await
            .map_err(|e| LaunchError::io(&self.log_path, e))?;
        let _ = self.pump.await;
        Ok(status)
    }

    pub async fn kill(&mut self) -> Result<(), LaunchError> {
        self.child.kill().await.map_err(|e| LaunchError::io(&self.log_path, e))
    }

    /// Wait for exit, or kill the game when `stop` fires (or its sender is dropped
    /// without firing, which is ignored).
    pub async fn wait_or_stop(mut self, stop: tokio::sync::oneshot::Receiver<()>) -> Result<ExitStatus, LaunchError> {
        tokio::select! {
            status = self.child.wait() => {
                let status = status.map_err(|e| LaunchError::io(&self.log_path, e))?;
                let _ = self.pump.await;
                return Ok(status);
            }
            Ok(()) = stop => {
                self.kill().await?;
            }
        }
        self.wait().await
    }
}

enum Raw {
    Out(String),
    Err(String),
}

pub(crate) fn spawn(
    cmd: &LaunchCommand,
    log_path: &Path,
    sink: Option<mpsc::UnboundedSender<LogLine>>,
) -> Result<GameProcess, LaunchError> {
    if let Some(parent) = log_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| LaunchError::io(parent, e))?;
    }
    let log_file = std::fs::File::create(log_path).map_err(|e| LaunchError::io(log_path, e))?;

    let mut command = tokio::process::Command::new(&cmd.java);
    command
        .args(&cmd.args)
        .current_dir(&cmd.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console popping up
    let mut child = command.spawn().map_err(|e| LaunchError::Spawn {
        java: cmd.java.clone(),
        reason: e.to_string(),
    })?;

    let (tx, mut rx) = mpsc::unbounded_channel::<Raw>();
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let out_task = tokio::spawn(read_lines(stdout, tx.clone(), Raw::Out));
    let err_task = tokio::spawn(read_lines(stderr, tx, Raw::Err));

    let pump = tokio::spawn(async move {
        let mut file = tokio::io::BufWriter::new(tokio::fs::File::from_std(log_file));
        let mut out_dec = LogDecoder::new();
        let mut err_dec = LogDecoder::new();
        let emit = |lines: Vec<LogLine>, buf: &mut Vec<u8>| {
            for l in lines {
                buf.extend_from_slice(l.text.as_bytes());
                buf.push(b'\n');
                if let Some(s) = &sink {
                    let _ = s.send(l);
                }
            }
        };
        let mut buf = Vec::new();
        while let Some(raw) = rx.recv().await {
            buf.clear();
            match raw {
                Raw::Out(l) => emit(out_dec.push(&l), &mut buf),
                Raw::Err(l) => emit(err_dec.push(&l), &mut buf),
            }
            let _ = file.write_all(&buf).await;
            // Keep the file current while the game runs (it is read for
            // crash reports and by people tailing it), but don't flush per
            // line when output arrives in bursts.
            if rx.is_empty() {
                let _ = file.flush().await;
            }
        }
        buf.clear();
        emit(out_dec.finish(), &mut buf);
        emit(err_dec.finish(), &mut buf);
        let _ = file.write_all(&buf).await;
        let _ = file.flush().await;
        let _ = (out_task.await, err_task.await);
    });

    Ok(GameProcess {
        pid: child.id(),
        child,
        log_path: log_path.to_path_buf(),
        pump,
    })
}

/// Read lines as bytes so non-UTF-8 output (e.g. Windows code pages) is not lost.
async fn read_lines<R: AsyncRead + Unpin>(r: R, tx: mpsc::UnboundedSender<Raw>, wrap: fn(String) -> Raw) {
    let mut reader = BufReader::new(r);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                while matches!(line.last(), Some(b'\n' | b'\r')) {
                    line.pop();
                }
                if tx.send(wrap(String::from_utf8_lossy(&line).into_owned())).is_err() {
                    break;
                }
            }
        }
    }
}
