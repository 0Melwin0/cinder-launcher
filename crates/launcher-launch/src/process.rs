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
    /// The program's input, if it was started with a console (once).
    pub fn take_stdin(&mut self) -> Option<tokio::process::ChildStdin> {
        self.child.stdin.take()
    }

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
    console: bool,
) -> Result<GameProcess, LaunchError> {
    if let Some(parent) = log_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| LaunchError::io(parent, e))?;
    }
    let log_file = std::fs::File::create(log_path).map_err(|e| LaunchError::io(log_path, e))?;

    let mut command = match cmd.wrapper.split_first() {
        Some((program, rest)) => {
            let mut c = tokio::process::Command::new(program);
            c.args(rest).arg(&cmd.java);
            c
        }
        None => tokio::process::Command::new(&cmd.java),
    };
    command
        .args(&cmd.args)
        .envs(cmd.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&cmd.cwd)
        .stdin(if console { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console popping up
    let mut child = command.spawn().map_err(|e| LaunchError::Spawn {
        java: cmd.wrapper.first().map(PathBuf::from).unwrap_or_else(|| cmd.java.clone()),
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

#[cfg(test)]
mod tests {
    use crate::LaunchCommand;
    use std::path::PathBuf;

    #[tokio::test]
    async fn console_input_reaches_the_process() {
        use tokio::io::AsyncWriteExt;
        let dir = tempfile::tempdir().unwrap();
        // Programs that print their input until it ends.
        let (exe, args) = if cfg!(windows) { ("findstr", vec!["^".to_string()]) } else { ("cat", vec![]) };
        let cmd = LaunchCommand::new(PathBuf::from(exe), args, dir.path().to_path_buf());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut p = cmd.spawn_with_console(&dir.path().join("console.log"), Some(tx)).unwrap();
        let mut stdin = p.take_stdin().unwrap();
        assert!(p.take_stdin().is_none());
        stdin.write_all(b"say hi\nstop\n").await.unwrap();
        drop(stdin);
        assert!(p.wait().await.unwrap().success());
        let mut got = vec![];
        while let Some(l) = rx.recv().await {
            got.push(l.text);
        }
        assert_eq!(got, ["say hi", "stop"]);
    }

    #[tokio::test]
    async fn wrapper_and_env_reach_the_process() {
        let dir = tempfile::tempdir().unwrap();
        // The wrapper prints the variable, then the "java" path and its first argument.
        #[cfg(windows)]
        let wrapper = vec!["cmd".to_string(), "/C".into(), "echo".into(), "%CINDER_T%".into()];
        #[cfg(not(windows))]
        let wrapper = vec!["sh".to_string(), "-c".into(), "echo $CINDER_T $0 $1".into()];
        let cmd = LaunchCommand {
            java: PathBuf::from("fake-java"),
            args: vec!["arg1".into()],
            cwd: dir.path().to_path_buf(),
            wrapper,
            env: vec![("CINDER_T".into(), "from-env".into())],
            secrets: vec![],
        };
        let log = dir.path().join("out.log");
        let status = cmd.spawn(&log, None).unwrap().wait().await.unwrap();
        assert!(status.success());
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("from-env fake-java arg1"), "log was: {text:?}");
    }
}
