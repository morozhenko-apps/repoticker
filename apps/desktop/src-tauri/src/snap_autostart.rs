//! Snap-owned login registration. The snapd app wrapper is stable across revisions;
//! the desktop marker is copied as Snap user data and removed with a purge.
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const SNAP_NAME: &str = "repoticker";
const MARKER_NAME: &str = "repoticker.desktop";
// snapd resolves the declared autostart app and passes only Exec arguments.
const MARKER: &[u8] =
    b"[Desktop Entry]\nType=Application\nName=RepoTicker\nExec=repoticker\nTerminal=false\n";
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid Snap login registration",
    )
}

fn valid_revision(value: &OsStr) -> bool {
    let Some(value) = value.to_str() else {
        return false;
    };
    let digits = value.strip_prefix('x').unwrap_or(value);
    digits
        .parse::<u32>()
        .is_ok_and(|number| number > 0 && number.to_string() == digits)
}

pub(crate) struct Registration {
    data: PathBuf,
}

impl Registration {
    pub(crate) fn from_environment(get: impl Fn(&str) -> Option<OsString>) -> io::Result<Self> {
        if get("SNAP_NAME").as_deref() != Some(OsStr::new(SNAP_NAME)) {
            return Err(invalid());
        }
        let revision = get("SNAP_REVISION").ok_or_else(invalid)?;
        let data = PathBuf::from(get("SNAP_USER_DATA").ok_or_else(invalid)?);
        let common = PathBuf::from(get("SNAP_USER_COMMON").ok_or_else(invalid)?);
        let package = data.parent().ok_or_else(invalid)?;
        if !valid_revision(&revision)
            || !data.is_absolute()
            || data
                .components()
                .any(|part| matches!(part, Component::ParentDir))
            || data.file_name() != Some(revision.as_os_str())
            || package.file_name() != Some(OsStr::new(SNAP_NAME))
            || common != package.join("common")
            || !directory_exists(&data)?
            || !directory_exists(package)?
        {
            return Err(invalid());
        }
        // Snapd can relocate user data (e.g. hidden directories); the injected
        // revision and sibling common directory, not a hardcoded HOME layout,
        // identify the package-owned directory.
        Ok(Self { data })
    }

    fn marker_dir(&self, create: bool) -> io::Result<Option<PathBuf>> {
        if !directory_exists(&self.data)?
            || !directory_exists(self.data.parent().ok_or_else(invalid)?)?
        {
            return Err(invalid());
        }
        let config = self.data.join(".config");
        let dir = config.join("autostart");
        for path in [&config, &dir] {
            if !directory_exists(path)? {
                if !create {
                    return Ok(None);
                }
                match fs::create_dir(path) {
                    Ok(()) => (),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(error) => return Err(error),
                }
                if !directory_exists(path)? {
                    return Err(invalid());
                }
            }
        }
        Ok(Some(dir))
    }

    pub(crate) fn is_enabled(&self) -> io::Result<bool> {
        match self.marker_dir(false)? {
            Some(dir) => marker_exists(&dir.join(MARKER_NAME)),
            None => Ok(false),
        }
    }

    pub(crate) fn set_enabled(&self, enabled: bool) -> io::Result<bool> {
        let previous = self.is_enabled()?;
        if previous == enabled {
            return Ok(enabled);
        }
        let dir = self.marker_dir(enabled)?.ok_or_else(invalid)?;
        let marker = dir.join(MARKER_NAME);
        if enabled {
            create_marker(&dir, &marker)?;
        } else {
            // Never remove a foreign or malformed registration.
            if marker_exists(&marker)? {
                fs::remove_file(&marker)?;
            }
        }
        if self.is_enabled()? == enabled {
            Ok(enabled)
        } else {
            Err(invalid())
        }
    }
}

fn directory_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Ok(_) => Err(invalid()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn marker_exists(path: &Path) -> io::Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || metadata.len() != MARKER.len() as u64 {
        return Err(invalid());
    }
    let file = File::open(path)?;
    let opened = file.metadata()?;
    if opened.dev() != metadata.dev() || opened.ino() != metadata.ino() || !opened.is_file() {
        return Err(invalid());
    }
    let mut contents = Vec::new();
    file.take(MARKER.len() as u64 + 1)
        .read_to_end(&mut contents)?;
    (contents == MARKER).then_some(true).ok_or_else(invalid)
}

struct OwnedTemp(PathBuf);
impl Drop for OwnedTemp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn create_marker(dir: &Path, marker: &Path) -> io::Result<()> {
    // Publish a complete marker atomically without replacing an existing entry.
    let temp_path = dir.join(format!(
        ".repoticker-{}-{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .mode(0o600)
        .write(true)
        .create_new(true)
        .open(&temp_path)?;
    let temp = OwnedTemp(temp_path);
    file.write_all(MARKER)?;
    file.sync_all()?;
    drop(file);
    match fs::hard_link(&temp.0, marker) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && marker_exists(marker)? => {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashMap, os::unix::fs::symlink};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "repoticker-login-test-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).expect("new disposable fixture");
            Self(root)
        }
        fn environment(&self, rev: &str) -> HashMap<&'static str, OsString> {
            let package = self.0.join("snap/repoticker");
            let data = package.join(rev);
            fs::create_dir_all(&data).unwrap();
            HashMap::from([
                ("SNAP_NAME", SNAP_NAME.into()),
                ("SNAP_REVISION", rev.into()),
                ("SNAP_USER_DATA", data.into_os_string()),
                ("SNAP_USER_COMMON", package.join("common").into_os_string()),
            ])
        }
        fn registration(&self, rev: &str) -> Registration {
            let env = self.environment(rev);
            Registration::from_environment(|key| env.get(key).cloned()).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn given_absent_marker_when_read_then_no_write_and_disabled() {
        let fixture = Fixture::new();
        let registration = fixture.registration("x1");
        assert!(!registration.is_enabled().unwrap());
        assert!(!registration.set_enabled(false).unwrap());
        assert!(!registration.data.join(".config").exists());
    }

    #[test]
    fn given_native_registration_when_snap_toggled_then_native_is_unchanged() {
        let fixture = Fixture::new();
        let native = fixture.0.join(".config/autostart/RepoTicker.desktop");
        fs::create_dir_all(native.parent().unwrap()).unwrap();
        fs::write(&native, b"native fixture").unwrap();
        let registration = fixture.registration("x1");
        let marker = registration
            .data
            .join(".config/autostart")
            .join(MARKER_NAME);
        assert!(registration.set_enabled(true).unwrap());
        assert!(registration.is_enabled().unwrap());
        assert_eq!(fs::read(&marker).unwrap(), MARKER);
        assert_eq!(fs::read(&native).unwrap(), b"native fixture");
        let inode = fs::metadata(&marker).unwrap().ino();
        assert!(registration.set_enabled(true).unwrap());
        assert_eq!(fs::metadata(&marker).unwrap().ino(), inode);
        assert_eq!(fs::read_dir(marker.parent().unwrap()).unwrap().count(), 1);
        assert!(!registration.set_enabled(false).unwrap());
        assert!(!registration.is_enabled().unwrap());
        assert!(!marker.exists());
        assert_eq!(fs::read(native).unwrap(), b"native fixture");
    }

    #[test]
    fn given_snapd_copied_marker_when_revision_changes_then_stable_registration_remains() {
        let fixture = Fixture::new();
        let first = fixture.registration("x1");
        let current = fixture.registration("2");
        first.set_enabled(true).unwrap();
        let copied = current.data.join(".config/autostart");
        fs::create_dir_all(&copied).unwrap();
        fs::copy(
            first.data.join(".config/autostart").join(MARKER_NAME),
            copied.join(MARKER_NAME),
        )
        .unwrap();
        fs::remove_dir_all(&first.data).unwrap();
        assert!(current.is_enabled().unwrap());
        assert_eq!(fs::read(copied.join(MARKER_NAME)).unwrap(), MARKER);
        assert!(!current.set_enabled(false).unwrap());
    }

    #[test]
    fn given_invalid_context_when_opened_then_fail_closed() {
        let fixture = Fixture::new();
        let baseline = fixture.environment("x1");
        for key in baseline.keys() {
            let mut env = baseline.clone();
            env.remove(key);
            assert!(Registration::from_environment(|key| env.get(key).cloned()).is_err());
        }
        for (key, value) in [
            ("SNAP_NAME", "another"),
            ("SNAP_REVISION", "0"),
            ("SNAP_REVISION", "x01"),
            ("SNAP_REVISION", "../x1"),
            ("SNAP_REVISION", "x2"),
            ("SNAP_USER_DATA", "relative/snap/repoticker/x1"),
            ("SNAP_USER_DATA", "/tmp/snap/repoticker/../x1"),
            ("SNAP_USER_COMMON", "/tmp/elsewhere"),
        ] {
            let mut env = baseline.clone();
            env.insert(key, value.into());
            assert!(Registration::from_environment(|key| env.get(key).cloned()).is_err());
        }
        let data = PathBuf::from(baseline["SNAP_USER_DATA"].clone());
        fs::remove_dir(&data).unwrap();
        assert!(Registration::from_environment(|key| baseline.get(key).cloned()).is_err());
        symlink(&fixture.0, &data).unwrap();
        assert!(Registration::from_environment(|key| baseline.get(key).cloned()).is_err());
    }

    #[test]
    fn given_relocated_snap_user_data_when_opened_then_use_injected_layout() {
        let fixture = Fixture::new();
        let mut env = fixture.environment("x1");
        let package = fixture.0.join(".snap/data/repoticker");
        let data = package.join("x1");
        fs::create_dir_all(&data).unwrap();
        env.insert("SNAP_USER_DATA", data.clone().into_os_string());
        env.insert("SNAP_USER_COMMON", package.join("common").into_os_string());
        let registration = Registration::from_environment(|key| env.get(key).cloned()).unwrap();
        assert!(registration.set_enabled(true).unwrap());
        assert_eq!(
            fs::read(data.join(".config/autostart").join(MARKER_NAME)).unwrap(),
            MARKER
        );
    }

    #[test]
    fn given_foreign_or_malformed_marker_when_toggled_then_no_overwrite_or_removal() {
        let fixture = Fixture::new();
        let registration = fixture.registration("x1");
        let dir = registration.marker_dir(true).unwrap().unwrap();
        let marker = dir.join(MARKER_NAME);
        for bytes in [
            b"".to_vec(),
            b"unrelated registration".to_vec(),
            vec![b'x'; MARKER.len()],
            vec![b'x'; 8192],
        ] {
            fs::write(&marker, &bytes).unwrap();
            assert!(registration.is_enabled().is_err());
            for enabled in [false, true] {
                assert!(registration.set_enabled(enabled).is_err());
                assert_eq!(fs::read(&marker).unwrap(), bytes);
            }
        }
        fs::remove_file(&marker).unwrap();
        let outside = fixture.0.join("native.desktop");
        fs::write(&outside, MARKER).unwrap();
        symlink(&outside, &marker).unwrap();
        assert!(registration.set_enabled(false).is_err());
        assert!(registration.set_enabled(true).is_err());
        assert_eq!(fs::read(&outside).unwrap(), MARKER);
        assert!(fs::symlink_metadata(&marker).unwrap().is_symlink());
    }

    #[test]
    fn given_symlink_or_file_parent_when_enabled_then_no_external_write() {
        let fixture = Fixture::new();
        let registration = fixture.registration("x1");
        let config = registration.data.join(".config");
        let outside = fixture.0.join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, &config).unwrap();
        assert!(registration.set_enabled(true).is_err());
        assert!(registration.is_enabled().is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        fs::remove_file(&config).unwrap();
        fs::create_dir(&config).unwrap();
        fs::write(config.join("autostart"), b"not directory").unwrap();
        assert!(registration.set_enabled(true).is_err());
        assert_eq!(
            fs::read(config.join("autostart")).unwrap(),
            b"not directory"
        );
    }

    #[test]
    fn given_conflicting_target_when_atomically_published_then_foreign_marker_preserved() {
        let fixture = Fixture::new();
        let registration = fixture.registration("x1");
        let dir = registration.marker_dir(true).unwrap().unwrap();
        let marker = dir.join(MARKER_NAME);
        fs::write(&marker, b"foreign").unwrap();
        assert!(create_marker(&dir, &marker).is_err());
        assert_eq!(fs::read(&marker).unwrap(), b"foreign");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::write(&marker, MARKER).unwrap();
        assert!(create_marker(&dir, &marker).is_ok());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }
}
