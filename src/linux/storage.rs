use super::devices::Backing;
use anyhow::{Context, Result, bail, ensure};
use featherdroid::Profile;
use std::{
    fs::{DirBuilder, File, OpenOptions},
    io::ErrorKind,
    os::unix::{
        fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    process::Command,
};

const USERDATA_BYTES: u64 = 2 << 30; // 2 GiB sparse ext4 per edition

pub struct UserdataVolume {
    pub path: PathBuf,
    pub file: File,
    _lock: File,
}

pub fn default_data_dir() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local/share"))
        })
        .context("cannot resolve XDG_DATA_HOME or HOME for persistent storage")?;
    Ok(base.join("featherdroid"))
}

pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("cannot create directory {dir:?}"))?;
    let dfd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir)
        .with_context(|| format!("directory {dir:?} must be a non-symlink directory"))?;
    let meta = dfd.metadata()?;
    // SAFETY: geteuid has no preconditions.
    let euid = unsafe { libc::geteuid() };
    ensure!(
        meta.is_dir() && meta.uid() == euid,
        "directory {dir:?} must be owned by the current user"
    );
    if meta.mode() & 0o077 != 0 {
        // SAFETY: fchmod operates on the verified owned non-symlink directory fd.
        ensure!(
            unsafe { libc::fchmod(dfd.as_raw_fd(), 0o700) } == 0,
            "cannot restrict permissions on {dir:?}: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(())
}

fn acquire_exclusive_lock(file: &File, what: &str) -> Result<()> {
    // SAFETY: flock on a live owned file descriptor with valid LOCK_EX | LOCK_NB flags.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == ErrorKind::WouldBlock {
            bail!("{what} is already in use by another FeatherDroid session");
        }
        return Err(err).with_context(|| format!("cannot lock {what}"));
    }
    Ok(())
}

#[must_use]
pub fn userdata_filename(profile: Profile) -> &'static str {
    match profile {
        Profile::General => "general-userdata.img",
        Profile::Lite => "lite-userdata.img",
    }
}

fn format_ext4(path: &Path) -> Result<()> {
    let status = Command::new("mke2fs")
        .args([
            "-q",
            "-t",
            "ext4",
            "-b",
            "4096",
            "-m",
            "0",
            "-L",
            "featherdata",
            "--",
        ])
        .arg(path)
        .status()
        .context("cannot execute mke2fs (install e2fsprogs) to format persistent userdata")?;
    ensure!(status.success(), "mke2fs failed to format userdata image");
    Ok(())
}

/// Opens (or creates on first use) a private, exclusively locked per-edition ext4 userdata
/// image without ever modifying the base Android rootfs image.
pub fn open_userdata(dir: &Path, profile: Profile) -> Result<UserdataVolume> {
    ensure_private_dir(dir)?;
    let name = userdata_filename(profile);
    let lock_path = dir.join(format!(".{name}.lock"));
    let lock_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&lock_path)
        .with_context(|| format!("cannot open userdata lock {lock_path:?}"))?;
    acquire_exclusive_lock(&lock_file, name)?;

    let target = dir.join(name);
    // SAFETY: geteuid has no preconditions.
    let euid = unsafe { libc::geteuid() };
    match std::fs::symlink_metadata(&target) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let tmp = tempfile::Builder::new()
                .prefix(".fd-userdata-")
                .tempfile_in(dir)
                .context("cannot create temporary userdata image")?;
            tmp.as_file().set_len(USERDATA_BYTES)?;
            format_ext4(tmp.path())?;
            // hard_link fails closed if target exists (including as a dangling symlink).
            std::fs::hard_link(tmp.path(), &target).context("cannot publish userdata image")?;
            drop(tmp);
            if let Ok(d) = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(dir)
            {
                let _ = d.sync_all();
            }
        }
        Err(e) => return Err(e).with_context(|| format!("cannot inspect {target:?}")),
        Ok(meta) => {
            ensure!(
                !meta.file_type().is_symlink() && meta.file_type().is_file(),
                "userdata image {target:?} must be a regular non-symlink file"
            );
            ensure!(
                meta.uid() == euid && meta.nlink() == 1 && (meta.mode() & 0o077 == 0),
                "userdata image {target:?} must be owned by you with private mode 0600 and single link"
            );
        }
    }

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&target)
        .with_context(|| format!("cannot open userdata image {target:?}"))?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.uid() == euid && meta.nlink() == 1 && (meta.mode() & 0o077 == 0),
        "userdata image {target:?} failed private ownership checks"
    );
    acquire_exclusive_lock(&file, name)?;
    Backing::direct(&file).context("invalid userdata image")?;
    let mut magic = [0; 2];
    file.read_exact_at(&mut magic, 1024 + 56)?;
    ensure!(
        magic == [0x53, 0xef],
        "userdata image must be a raw ext4 filesystem"
    );
    Ok(UserdataVolume {
        path: target,
        file,
        _lock: lock_file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn creates_locks_validates_and_separates_edition_userdata_images() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let lite = open_userdata(tmp.path(), Profile::Lite)?;
        let gen_vol = open_userdata(tmp.path(), Profile::General)?;
        assert_ne!(lite.path, gen_vol.path);
        assert_eq!(lite.file.metadata()?.len(), USERDATA_BYTES);
        assert_eq!(gen_vol.file.metadata()?.len(), USERDATA_BYTES);

        // Concurrent open of the same edition must fail cleanly instead of corrupting ext4.
        let busy = open_userdata(tmp.path(), Profile::Lite);
        assert!(busy.is_err());
        let lite_path = lite.path.clone();
        drop(lite);
        let reopened = open_userdata(tmp.path(), Profile::Lite)?;
        assert_eq!(reopened.path, lite_path);
        drop(reopened);

        // Symlink and dangling symlink targets must be rejected.
        let link_dir = tempfile::tempdir()?;
        std::os::unix::fs::symlink(&lite_path, link_dir.path().join("lite-userdata.img"))?;
        assert!(open_userdata(link_dir.path(), Profile::Lite).is_err());
        let dangling_dir = tempfile::tempdir()?;
        std::os::unix::fs::symlink(
            "/nonexistent/fd-target",
            dangling_dir.path().join("lite-userdata.img"),
        )?;
        assert!(open_userdata(dangling_dir.path(), Profile::Lite).is_err());

        // Permissive owned directory is safely tightened to 0700; permissive userdata image is rejected.
        let open_dir = tempfile::tempdir()?;
        std::fs::set_permissions(open_dir.path(), std::fs::Permissions::from_mode(0o755))?;
        let tightened = open_userdata(open_dir.path(), Profile::Lite)?;
        assert_eq!(std::fs::metadata(open_dir.path())?.mode() & 0o077, 0);
        let img_path = tightened.path.clone();
        drop(tightened);
        std::fs::set_permissions(&img_path, std::fs::Permissions::from_mode(0o644))?;
        assert!(open_userdata(open_dir.path(), Profile::Lite).is_err());
        Ok(())
    }
}
