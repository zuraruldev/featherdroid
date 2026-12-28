use super::*;

const MAX_PARTS: usize = 64;
const MAX_SET_BYTES: u64 = 1536 << 20;

fn decode_sizes(op: u8, header: &[u8]) -> Result<Vec<u64>, String> {
    let valid = match op {
        OP_INSTALL_BEGIN => header.len() == 8,
        OP_INSTALL_SET_BEGIN => {
            (16..=8 * MAX_PARTS).contains(&header.len()) && header.len().is_multiple_of(8)
        }
        _ => false,
    };
    if !valid {
        return Err("invalid APK size header".into());
    }
    let sizes: Vec<_> = header
        .as_chunks::<8>()
        .0
        .iter()
        .map(|n| u64::from_le_bytes(*n))
        .collect();
    if sizes.iter().any(|len| !(5..=MAX_APK_BYTES).contains(len))
        || sizes.iter().sum::<u64>() > MAX_SET_BYTES
    {
        return Err("APK or package set exceeds size limits".into());
    }
    Ok(sizes)
}

fn session_id(output: &str) -> Result<u32, String> {
    output
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("Success: created install session [")?
                .strip_suffix(']')?
                .parse()
                .ok()
        })
        .ok_or_else(|| format!("cannot create APK session: {output}"))
}

fn open_staging_apk() -> io::Result<File> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(STAGING_DIR)?;
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(O_DIRECTORY | O_NOFOLLOW | O_NONBLOCK)
        .open(STAGING_DIR)?;
    // SAFETY: root-only staging directory owned by PID 1 helper (uid 0, gid 0, mode 0700).
    unsafe {
        if fchown(dir.as_raw_fd(), 0, 0) != 0 || fchmod(dir.as_raw_fd(), 0o700) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let _ = fs::remove_file(STAGING_APK);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(STAGING_APK)?;
    // Only the file descriptor should survive an interrupted install.
    fs::remove_file(STAGING_APK)?;
    Ok(file)
}

pub(super) struct Install {
    id: u32,
    sizes: Vec<u64>,
    index: usize,
    file: Option<File>,
    written: u64,
    committed: bool,
}

impl Drop for Install {
    fn drop(&mut self) {
        // Covers transfer errors, cancellation, replacement, and channel disconnect.
        if !self.committed {
            let _ = run_android_cmd(
                "/system/bin/cmd",
                &["package", "install-abandon", &self.id.to_string()],
            );
        }
    }
}

impl Install {
    fn begin(op: u8, header: &[u8]) -> Result<Self, String> {
        let sizes = decode_sizes(op, header)?;
        let total = sizes.iter().sum::<u64>().to_string();
        let (ok, text) = run_android_cmd(
            "/system/bin/cmd",
            &["package", "install-create", "-r", "-S", &total],
        );
        if !ok {
            return Err(text);
        }
        Ok(Self {
            id: session_id(&text)?,
            sizes,
            index: 0,
            file: None,
            written: 0,
            committed: false,
        })
    }

    fn chunk(&mut self, bytes: &[u8]) -> Result<(), String> {
        let len = *self
            .sizes
            .get(self.index)
            .ok_or("unexpected extra APK data")?;
        if bytes.is_empty() || bytes.len() as u64 > len - self.written {
            return Err("invalid APK chunk size".into());
        }
        if self.file.is_none() {
            self.file = Some(open_staging_apk().map_err(|e| format!("cannot stage APK: {e}"))?);
        }
        let file = self.file.as_mut().ok_or("no staged APK")?;
        file.write_all(bytes)
            .map_err(|e| format!("APK write failed: {e}"))?;
        self.written += bytes.len() as u64;
        if self.written == len {
            file.sync_data()
                .and_then(|_| file.rewind())
                .map_err(|e| format!("cannot finalize APK: {e}"))?;
            let file = self.file.take().ok_or("no staged APK")?;
            self.write_split(file, len)?;
            self.index += 1;
            self.written = 0;
        }
        Ok(())
    }

    fn write_split(&self, file: File, len: u64) -> Result<(), String> {
        let name = if self.index == 0 {
            "base.apk".to_owned()
        } else {
            format!("split_{}.apk", self.index)
        };
        let out = Command::new("/system/bin/cmd")
            .args([
                "package",
                "install-write",
                "-S",
                &len.to_string(),
                &self.id.to_string(),
                &name,
                "-",
            ])
            .stdin(file)
            .env("PATH", "/system/bin:/vendor/bin")
            .env("ANDROID_ROOT", "/system")
            .env("ANDROID_DATA", "/data")
            .output()
            .map_err(|e| format!("cmd package install-write: {e}"))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let expected = format!("Success: streamed {len} bytes");
        if !out.status.success() || !stdout.lines().any(|line| line.trim() == expected) {
            return Err(format!(
                "install-write {name}: {stdout} {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(())
    }

    fn commit(mut self) -> Result<String, String> {
        if self.index != self.sizes.len() {
            return Err("incomplete APK transfer".into());
        }
        let (ok, text) = run_android_cmd(
            "/system/bin/cmd",
            &["package", "install-commit", &self.id.to_string()],
        );
        if !ok || !text.lines().any(|line| line.trim() == "Success") {
            return Err(format!("install-commit: {text}"));
        }
        self.committed = true;
        let _ = run_android_cmd("/system/bin/sync", &[]);
        Ok(text)
    }
}

pub(super) fn handle(active: &mut Option<Install>, op: u8, payload: &[u8]) -> (bool, String) {
    let result = match op {
        OP_INSTALL_BEGIN | OP_INSTALL_SET_BEGIN => {
            *active = None;
            Install::begin(op, payload).map(|session| {
                *active = Some(session);
                "staging ready".into()
            })
        }
        OP_INSTALL_ABORT => {
            *active = None;
            Ok("aborted".into())
        }
        OP_INSTALL_CHUNK => active
            .as_mut()
            .ok_or_else(|| "no active APK install".to_owned())
            .and_then(|session| session.chunk(payload))
            .map(|_| String::new()),
        OP_INSTALL_COMMIT if payload.is_empty() => active
            .take()
            .ok_or_else(|| "no active APK install".to_owned())
            .and_then(Install::commit),
        _ => Err("invalid APK command".into()),
    };
    match result {
        Ok(text) => (true, text),
        Err(error) => {
            *active = None;
            (false, error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_lengths_and_count_independently_of_host() {
        let sizes = [5_u64.to_le_bytes(), MAX_APK_BYTES.to_le_bytes()].concat();
        assert_eq!(
            decode_sizes(OP_INSTALL_SET_BEGIN, &sizes).unwrap(),
            [5, MAX_APK_BYTES]
        );
        assert!(decode_sizes(OP_INSTALL_BEGIN, &sizes).is_err());
        for bad in [
            vec![],
            vec![1; 9],
            4_u64.to_le_bytes().repeat(2),
            (MAX_APK_BYTES + 1).to_le_bytes().repeat(2),
            MAX_APK_BYTES.to_le_bytes().repeat(4),
            5_u64.to_le_bytes().repeat(MAX_PARTS + 1),
        ] {
            assert!(decode_sizes(OP_INSTALL_SET_BEGIN, &bad).is_err());
        }
    }

    #[test]
    fn parses_only_successful_android_session_ids() {
        assert_eq!(
            session_id("Success: created install session [42]\n").unwrap(),
            42
        );
        for text in [
            "Failure [42]",
            "Success: created install session [-1]",
            "Success: created install session [1;cmd]",
        ] {
            assert!(session_id(text).is_err());
        }
    }
}
