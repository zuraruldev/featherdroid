use super::super::channel::OP_INSTALL_SET_BEGIN;
use super::*;
use std::os::fd::AsRawFd;

const MAX_PARTS: usize = 64;
const MAX_SET_BYTES: u64 = 1536 << 20;

struct ApkFile {
    file: File,
    len: u64,
}

fn open_input(path: &Path) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("cannot open APK input {path:?}"))
}

fn validate_apk(file: File) -> Result<ApkFile> {
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "APK must be a regular file");
    let len = meta.len();
    ensure!(
        (5..=MAX_APK_BYTES).contains(&len),
        "APK must be 5 bytes to 512 MiB"
    );
    let mut magic = [0; 4];
    file.read_exact_at(&mut magic, 0)
        .context("cannot read APK header")?;
    ensure!(&magic == b"PK\x03\x04", "invalid APK/ZIP header");
    Ok(ApkFile { file, len })
}

fn apk_files(path: &Path) -> Result<Vec<ApkFile>> {
    let input = open_input(path)?;
    if !input.metadata()?.is_dir() {
        return Ok(vec![validate_apk(input)?]);
    }
    // Pin the directory and open all members before starting a guest transaction.
    let dir = PathBuf::from(format!("/proc/self/fd/{}", input.as_raw_fd()));
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
        let name = entry?.file_name();
        if Path::new(&name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("apk"))
        {
            ensure!(
                names.len() < MAX_PARTS,
                "at most {MAX_PARTS} APK files are allowed"
            );
            names.push(name);
        }
    }
    names.sort_unstable();
    let base = names
        .iter()
        .position(|name| name == "base.apk")
        .context("APK directory requires base.apk")?;
    names[..=base].rotate_right(1);
    let mut files = Vec::with_capacity(names.len());
    let mut total = 0;
    for name in names {
        let part = validate_apk(open_input(&dir.join(&name))?)
            .with_context(|| format!("invalid APK {name:?}"))?;
        total += part.len;
        ensure!(total <= MAX_SET_BYTES, "APK set exceeds 1536 MiB");
        files.push(part);
    }
    Ok(files)
}

impl SessionControl {
    pub fn install_apk(&self, path: &Path) -> Result<String> {
        let _guard = self
            .shared
            .install_lock
            .lock()
            .map_err(|_| anyhow::anyhow!("APK install lock poisoned"))?;
        let files = apk_files(path)?;
        transfer(files, |op, payload, seconds| {
            let reply = self.exec(op, payload, Duration::from_secs(seconds))?;
            ensure!(reply.ok, "APK installation failed: {}", reply.body);
            Ok(reply.body)
        })
    }
}

fn transfer(
    files: Vec<ApkFile>,
    mut send: impl FnMut(u8, &[u8], u64) -> Result<String>,
) -> Result<String> {
    let begin = if files.len() == 1 {
        OP_INSTALL_BEGIN
    } else {
        OP_INSTALL_SET_BEGIN
    };
    let header: Vec<u8> = files
        .iter()
        .flat_map(|part| part.len.to_le_bytes())
        .collect();
    let result = (|| {
        send(begin, &header, 30)?;
        let mut buf = vec![0; APK_CHUNK_BYTES];
        for ApkFile { mut file, len } in files {
            let mut left = len;
            while left != 0 {
                let n = (left as usize).min(buf.len());
                file.read_exact(&mut buf[..n])
                    .context("short read while streaming APK")?;
                left -= n as u64;
                // The last chunk waits for Android to ingest this file via install-write.
                send(OP_INSTALL_CHUNK, &buf[..n], if left == 0 { 90 } else { 15 })?;
            }
            ensure!(
                file.metadata()?.len() == len,
                "APK changed size during transfer"
            );
        }
        send(OP_INSTALL_COMMIT, &[], 90)
    })();
    if result.is_err() {
        let _ = send(OP_INSTALL_ABORT, &[], 3);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn validates_single_file_and_orders_base_before_splits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let split = dir.path().join("a.apk");
        fs::write(&split, b"PK\x03\x04aa")?;
        assert_eq!(apk_files(&split)?[0].len, 6);
        assert!(apk_files(dir.path()).is_err());
        fs::write(dir.path().join("base.apk"), b"PK\x03\x04b")?;
        fs::write(dir.path().join("ignore.txt"), b"not an APK")?;
        let parts = apk_files(dir.path())?;
        assert_eq!(parts.iter().map(|p| p.len).collect::<Vec<_>>(), [5, 6]);
        fs::write(&split, b"invalid")?;
        assert!(apk_files(dir.path()).is_err());
        Ok(())
    }

    #[test]
    fn sends_declared_sizes_and_separate_file_chunks_before_commit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("base.apk");
        fs::write(&base, b"PK\x03\x04b")?;
        let length = (APK_CHUNK_BYTES + 1) as u64;
        File::options().write(true).open(&base)?.set_len(length)?;
        fs::write(dir.path().join("a.apk"), b"PK\x03\x04aa")?;
        let mut messages = Vec::new();
        transfer(apk_files(dir.path())?, |op, payload, _| {
            messages.push((op, payload.to_vec()));
            Ok(String::new())
        })?;
        assert_eq!(messages.len(), 5);
        let header = [length.to_le_bytes(), 6_u64.to_le_bytes()].concat();
        assert_eq!(messages[0], (OP_INSTALL_SET_BEGIN, header));
        assert_eq!(messages[1].0, OP_INSTALL_CHUNK);
        assert_eq!(messages[1].1.len(), APK_CHUNK_BYTES);
        assert_eq!(&messages[1].1[..5], b"PK\x03\x04b");
        assert_eq!(messages[2], (OP_INSTALL_CHUNK, vec![0]));
        assert_eq!(messages[3], (OP_INSTALL_CHUNK, b"PK\x03\x04aa".to_vec()));
        assert_eq!(messages[4], (OP_INSTALL_COMMIT, vec![]));
        Ok(())
    }

    #[test]
    fn aborts_single_apk_after_any_command_failure_or_truncation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("game.apk");
        fs::write(&path, b"PK\x03\x04b")?;
        for failure in [OP_INSTALL_BEGIN, OP_INSTALL_CHUNK, OP_INSTALL_COMMIT] {
            let mut ops = Vec::new();
            let result = transfer(apk_files(&path)?, |op, _, _| {
                ops.push(op);
                ensure!(op != failure, "simulated error");
                Ok(String::new())
            });
            assert!(result.is_err());
            assert_eq!(ops[0], OP_INSTALL_BEGIN);
            assert_eq!(&ops[ops.len() - 2..], &[failure, OP_INSTALL_ABORT]);
        }
        let files = apk_files(&path)?;
        fs::write(&path, b"")?;
        let mut ops = Vec::new();
        let result = transfer(files, |op, _, _| {
            ops.push(op);
            Ok(String::new())
        });
        assert!(result.is_err());
        assert_eq!(ops, [OP_INSTALL_BEGIN, OP_INSTALL_ABORT]);
        Ok(())
    }

    #[test]
    fn rejects_symlinks_and_oversize_sets_before_transfer() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("base.apk");
        fs::write(&base, b"PK\x03\x04b")?;
        symlink(&base, dir.path().join("split.apk"))?;
        assert!(apk_files(dir.path()).is_err());
        fs::remove_file(dir.path().join("split.apk"))?;
        File::options()
            .write(true)
            .open(&base)?
            .set_len(MAX_APK_BYTES + 1)?;
        assert!(apk_files(&base).is_err());
        File::options()
            .write(true)
            .open(&base)?
            .set_len(MAX_APK_BYTES)?;
        for i in 0..3 {
            fs::hard_link(&base, dir.path().join(format!("{i}.apk")))?;
        }
        assert!(apk_files(dir.path()).is_err());
        fs::write(&base, b"PK\x03\x04b")?;
        for i in 3..MAX_PARTS {
            fs::hard_link(&base, dir.path().join(format!("{i}.apk")))?;
        }
        assert!(apk_files(dir.path()).is_err());
        Ok(())
    }
}
