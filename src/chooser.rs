use std::{
    ffi::OsString,
    io::Read,
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const MAX_PATH_BYTES: usize = 64 * 1024;

pub enum ChooseOutcome {
    Selected(PathBuf),
    Cancelled,
    Error(String),
}

pub struct ApkChooser {
    cancel: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    rx: mpsc::Receiver<ChooseOutcome>,
    worker: Option<JoinHandle<()>>,
}

struct ReapOnDrop(Option<Child>);
impl Drop for ReapOnDrop {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl ApkChooser {
    pub fn spawn() -> Result<Self, String> {
        let mut kdialog = Command::new("kdialog");
        kdialog.args(["--getopenfilename", ".", "*.apk *.APK|Android packages"]);
        if let Ok(chooser) = Self::spawn_command(&mut kdialog) {
            return Ok(chooser);
        }
        let mut zenity = Command::new("zenity");
        zenity.args([
            "--file-selection",
            "--file-filter=Android packages | *.apk *.APK",
        ]);
        Self::spawn_command(&mut zenity).map_err(|_| "No file chooser available".to_owned())
    }

    pub(crate) fn spawn_command(cmd: &mut Command) -> std::io::Result<Self> {
        let mut guard = ReapOnDrop(Some(
            cmd.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?,
        ));
        let stdout = guard
            .0
            .as_mut()
            .and_then(|child| child.stdout.take())
            .ok_or_else(|| std::io::Error::other("chooser stdout unavailable"))?;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let child_slot = Arc::new(Mutex::new(guard.0.take()));
        let worker_slot = Arc::clone(&child_slot);
        let (tx, rx) = mpsc::sync_channel(1);
        let worker = match thread::Builder::new()
            .name("apk-chooser".into())
            .spawn(move || {
                let mut bytes = Vec::new();
                let read_res = stdout
                    .take((MAX_PATH_BYTES + 1) as u64)
                    .read_to_end(&mut bytes);
                let status = wait_child(&worker_slot, &worker_cancel);
                let outcome = match (read_res, status) {
                    (Ok(_), _) if bytes.len() > MAX_PATH_BYTES => {
                        ChooseOutcome::Error("File chooser path is too long".to_owned())
                    }
                    (Ok(_), Some(Ok(st))) if st.success() => {
                        while bytes.last().is_some_and(|&b| b == b'\n' || b == b'\r') {
                            bytes.pop();
                        }
                        if bytes.is_empty() {
                            ChooseOutcome::Cancelled
                        } else {
                            ChooseOutcome::Selected(PathBuf::from(OsString::from_vec(bytes)))
                        }
                    }
                    (_, Some(Ok(st))) if st.code() == Some(1) => ChooseOutcome::Cancelled,
                    _ => ChooseOutcome::Error("Cannot open the file chooser".to_owned()),
                };
                let _ = tx.send(outcome);
            }) {
            Ok(worker) => worker,
            Err(e) => {
                if let Ok(mut slot) = child_slot.lock() {
                    guard.0 = slot.take();
                }
                return Err(e);
            }
        };
        Ok(Self {
            cancel,
            child: child_slot,
            rx,
            worker: Some(worker),
        })
    }

    pub fn try_finish(&self) -> Option<ChooseOutcome> {
        match self.rx.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(ChooseOutcome::Cancelled),
        }
    }
}

fn wait_child(
    slot: &Mutex<Option<Child>>,
    cancel: &AtomicBool,
) -> Option<std::io::Result<std::process::ExitStatus>> {
    loop {
        let state = {
            let Ok(mut guard) = slot.lock() else {
                return None;
            };
            let child = guard.as_mut()?;
            if cancel.load(Ordering::Acquire) {
                let _ = child.kill();
                let res = child.wait();
                *guard = None;
                return Some(res);
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    *guard = None;
                    return Some(Ok(status));
                }
                Ok(None) => None,
                Err(e) => {
                    *guard = None;
                    return Some(Err(e));
                }
            }
        };
        if state.is_some() {
            return state;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

impl Drop for ApkChooser {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Ok(mut slot) = self.child.lock()
            && let Some(child) = slot.as_mut()
        {
            let _ = child.kill();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn wait_outcome(chooser: &ApkChooser) -> ChooseOutcome {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Some(out) = chooser.try_finish() {
                return out;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("chooser did not complete in time");
    }

    #[test]
    fn preserves_non_utf8_paths_and_handles_cancel_error_and_overflow() {
        let mut ok = Command::new("/bin/sh");
        ok.args(["-c", r#"printf '/tmp/game-\377.APK\n'"#]);
        let chooser = ApkChooser::spawn_command(&mut ok).unwrap();
        match wait_outcome(&chooser) {
            ChooseOutcome::Selected(path) => {
                assert_eq!(path.as_os_str().as_encoded_bytes(), b"/tmp/game-\xff.APK");
            }
            _ => panic!("expected selected path"),
        }

        let mut cancel = Command::new("/bin/sh");
        cancel.args(["-c", "exit 1"]);
        let chooser = ApkChooser::spawn_command(&mut cancel).unwrap();
        assert!(matches!(wait_outcome(&chooser), ChooseOutcome::Cancelled));

        let mut fail = Command::new("/bin/sh");
        fail.args(["-c", "exit 2"]);
        let chooser = ApkChooser::spawn_command(&mut fail).unwrap();
        assert!(matches!(wait_outcome(&chooser), ChooseOutcome::Error(_)));

        let mut huge = Command::new("/bin/sh");
        huge.args([
            "-c",
            "dd if=/dev/zero bs=1024 count=70 2>/dev/null | tr '\\0' a",
        ]);
        let chooser = ApkChooser::spawn_command(&mut huge).unwrap();
        assert!(matches!(wait_outcome(&chooser), ChooseOutcome::Error(_)));
    }

    #[test]
    fn drop_kills_and_reaps_running_chooser_even_after_stdout_closes() {
        for script in ["exec sleep 30", "exec 1>&-; exec sleep 30"] {
            let mut slow = Command::new("/bin/sh");
            slow.args(["-c", script]);
            let chooser = ApkChooser::spawn_command(&mut slow).unwrap();
            thread::sleep(Duration::from_millis(40));
            assert!(chooser.try_finish().is_none());
            let start = Instant::now();
            drop(chooser);
            assert!(start.elapsed() < Duration::from_secs(2), "hung on {script}");
        }
    }
}
