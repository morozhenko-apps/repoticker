//! Atomic, schema-agnostic persistence for the non-secret desktop JSON
//! preferences. The caller owns the schema, defaults and synchronization.

use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_STAGING_ID: AtomicU64 = AtomicU64::new(0);

fn backup_path(path: &Path) -> PathBuf {
    path.with_file_name(format!(
        "{}.bak",
        path.file_name().unwrap_or_default().to_string_lossy()
    ))
}

fn sibling_name(path: &Path, suffix: &str) -> PathBuf {
    path.with_file_name(format!(
        "{}.{suffix}.{}.{}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id(),
        NEXT_STAGING_ID.fetch_add(1, Ordering::Relaxed)
    ))
}

fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

struct StagingFile {
    path: PathBuf,
    cleanup: bool,
}

impl Drop for StagingFile {
    fn drop(&mut self) {
        if self.cleanup {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn sync_directory(parent: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(parent)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = parent;
    }
    Ok(())
}

fn atomic_replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing config parent"))?;
    fs::create_dir_all(parent)?;
    let (temporary, mut file) = loop {
        let name = sibling_name(path, "tmp");
        match create_private(&name) {
            Ok(file) => {
                break (
                    StagingFile {
                        path: name,
                        cleanup: true,
                    },
                    file,
                )
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary.path, path)?;
    sync_directory(parent)
}

fn load(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("Cannot read {}: {err}", path.display())),
    }
}

fn quarantine_corrupt(path: &Path, raw: &[u8]) -> Result<(), String> {
    loop {
        let name = sibling_name(path, "corrupt");
        let mut file = match create_private(&name) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("Cannot preserve corrupt config: {err}")),
        };
        let mut guard = StagingFile {
            path: name,
            cleanup: true,
        };
        file.write_all(raw)
            .and_then(|_| file.sync_all())
            .map_err(|err| format!("Cannot preserve corrupt config: {err}"))?;
        drop(file);
        // The copy survives a failed repair for independent diagnosis.
        guard.cleanup = false;
        return Ok(());
    }
}

/// A valid primary is authoritative. A valid backup repairs an absent or
/// invalid primary; invalid user bytes are quarantined before replacement.
/// A damaged file never silently turns into an empty default configuration.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    let primary = load(path)?;
    if let Some(raw) = &primary {
        if let Ok(value) = serde_json::from_slice::<T>(raw) {
            return Ok(Some(value));
        }
    }
    let backup = backup_path(path);
    let previous = load(&backup)?;
    let Some(bytes) = previous else {
        if primary.is_some() {
            return Err(format!(
                "Config {} is invalid and no recovery backup exists",
                path.display()
            ));
        }
        return Ok(None);
    };
    let recovered = serde_json::from_slice::<T>(&bytes).map_err(|err| {
        format!(
            "Config {} cannot be recovered: backup {} is invalid ({err})",
            path.display(),
            backup.display()
        )
    })?;
    if let Some(corrupt) = &primary {
        quarantine_corrupt(path, corrupt)?;
    }
    atomic_replace(path, &bytes)
        .map_err(|err| format!("Cannot restore {} from backup: {err}", path.display()))?;
    Ok(Some(recovered))
}

/// Atomically replace a verified config. Its last valid primary is written
/// to .bak before the new value becomes visible. A backup is not rotated on
/// recovery and cannot be replaced by invalid primary JSON.
pub fn save_json<T: Serialize + DeserializeOwned>(path: &Path, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|err| format!("Cannot serialize config: {err}"))?;
    let _ = read_json::<T>(path)?;
    if let Some(previous) = load(path)? {
        atomic_replace(&backup_path(path), &previous)
            .map_err(|err| format!("Cannot update config backup: {err}"))?;
    }
    atomic_replace(path, &bytes)
        .map_err(|err| format!("Cannot save config {}: {err}", path.display()))
}

/// Serialize all per-process read/modify/write transactions, including
/// backup recovery, under a single mutex. The desktop manages one instance.
#[derive(Default)]
pub struct JsonStore(std::sync::Mutex<()>);

impl JsonStore {
    pub fn read<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>, String> {
        let _guard = self.0.lock().map_err(|_| "Config store lock poisoned")?;
        read_json(path)
    }

    pub fn update<T, R>(
        &self,
        path: &Path,
        default: impl FnOnce() -> T,
        change: impl FnOnce(&mut T) -> Result<(R, bool), String>,
    ) -> Result<R, String>
    where
        T: Serialize + DeserializeOwned,
    {
        let _guard = self.0.lock().map_err(|_| "Config store lock poisoned")?;
        let mut config = read_json(path)?.unwrap_or_else(default);
        let (result, changed) = change(&mut config)?;
        if changed {
            save_json(path, &config)?;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct Preferences {
        roots: Vec<String>,
        #[serde(default = "default_language")]
        language: String,
    }

    fn default_language() -> String {
        "en".into()
    }

    struct Fixture {
        dir: PathBuf,
        path: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "repoticker-config-test-{}-{}",
                std::process::id(),
                TEST_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).expect("fresh fixture");
            let path = dir.join("config.json");
            Self { dir, path }
        }

        fn pref(language: &str) -> Preferences {
            Preferences {
                roots: vec!["/repo".into()],
                language: language.into(),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn missing_config_and_backup_return_none_for_caller_defaults() {
        let f = Fixture::new();
        assert_eq!(read_json::<Preferences>(&f.path).unwrap(), None);
    }

    #[test]
    fn atomic_save_preserves_previous_valid_snapshot() {
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        assert!(!backup_path(&f.path).exists());
        save_json(&f.path, &Fixture::pref("ru")).unwrap();
        assert_eq!(
            read_json::<Preferences>(&f.path).unwrap(),
            Some(Fixture::pref("ru"))
        );
        assert_eq!(
            serde_json::from_slice::<Preferences>(&fs::read(backup_path(&f.path)).unwrap())
                .unwrap(),
            Fixture::pref("en")
        );
    }

    #[test]
    fn invalid_primary_recovers_prior_config_and_quarantines_original_bytes() {
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        save_json(&f.path, &Fixture::pref("ru")).unwrap();
        let damage = b"{invalid broken config";
        fs::write(&f.path, damage).unwrap();
        assert_eq!(
            read_json::<Preferences>(&f.path).unwrap(),
            Some(Fixture::pref("en"))
        );
        assert_eq!(
            read_json::<Preferences>(&f.path).unwrap(),
            Some(Fixture::pref("en"))
        );
        let quarantine: Vec<_> = fs::read_dir(&f.dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("config.json.corrupt.")
            })
            .collect();
        assert_eq!(quarantine.len(), 1);
        assert_eq!(fs::read(&quarantine[0]).unwrap(), damage);
    }

    #[test]
    fn missing_primary_recovers_from_valid_backup() {
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        save_json(&f.path, &Fixture::pref("ru")).unwrap();
        fs::remove_file(&f.path).unwrap();
        assert_eq!(
            read_json::<Preferences>(&f.path).unwrap(),
            Some(Fixture::pref("en"))
        );
        assert!(f.path.exists());
    }

    #[test]
    fn two_invalid_copies_fail_closed_without_overwriting_files() {
        let f = Fixture::new();
        fs::write(&f.path, b"{broken").unwrap();
        fs::write(backup_path(&f.path), b"{broken backup").unwrap();
        assert!(read_json::<Preferences>(&f.path)
            .unwrap_err()
            .contains("backup"));
        assert_eq!(fs::read(&f.path).unwrap(), b"{broken");
        assert_eq!(fs::read(backup_path(&f.path)).unwrap(), b"{broken backup");
    }

    #[test]
    fn invalid_primary_without_backup_never_resets_preferences() {
        let f = Fixture::new();
        fs::write(&f.path, b"{damaged").unwrap();
        assert!(save_json(&f.path, &Fixture::pref("ru")).is_err());
        assert_eq!(fs::read(&f.path).unwrap(), b"{damaged");
    }

    #[test]
    fn backup_write_error_leaves_original_primary_unchanged() {
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        fs::create_dir(backup_path(&f.path)).unwrap();
        assert!(save_json(&f.path, &Fixture::pref("ru")).is_err());
        assert_eq!(
            read_json::<Preferences>(&f.path).unwrap(),
            Some(Fixture::pref("en"))
        );
    }

    #[test]
    fn stale_temporary_file_does_not_override_valid_config() {
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        fs::write(f.dir.join("config.json.tmp.0000"), b"stale").unwrap();
        save_json(&f.path, &Fixture::pref("ru")).unwrap();
        assert_eq!(
            read_json::<Preferences>(&f.path).unwrap(),
            Some(Fixture::pref("ru"))
        );
    }

    #[test]
    fn old_schema_with_omitted_default_field_is_still_supported() {
        let f = Fixture::new();
        fs::write(&f.path, br#"{"roots":["/old"]}"#).unwrap();
        assert_eq!(
            read_json::<Preferences>(&f.path).unwrap(),
            Some(Preferences {
                roots: vec!["/old".into()],
                language: "en".into()
            })
        );
    }

    #[test]
    fn concurrent_changes_are_serialized_as_complete_transactions() {
        let f = Fixture::new();
        let store = std::sync::Arc::new(JsonStore::default());
        let jobs: Vec<_> = (0..16)
            .map(|_| {
                let store = std::sync::Arc::clone(&store);
                let path = f.path.clone();
                std::thread::spawn(move || {
                    store
                        .update(
                            &path,
                            || 0u32,
                            |counter| {
                                *counter += 1;
                                Ok(((), true))
                            },
                        )
                        .expect("atomic counter update");
                })
            })
            .collect();
        for job in jobs {
            job.join().expect("thread finished");
        }
        assert_eq!(store.read::<u32>(&f.path).unwrap(), Some(16));
    }

    #[test]
    fn unchanged_transaction_skips_disk_write_and_backup_rotation() {
        let f = Fixture::new();
        let store = JsonStore::default();
        let value = store
            .update(
                &f.path,
                || Fixture::pref("en"),
                |prefs| {
                    assert_eq!(prefs.language, "en");
                    Ok((prefs.language.clone(), false))
                },
            )
            .unwrap();
        assert_eq!(value, "en");
        assert!(!f.path.exists());
        assert!(!backup_path(&f.path).exists());
    }

    #[test]
    fn mode_b_valid_primary_ignores_corrupt_backup_without_rewriting_it() {
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        let backup = backup_path(&f.path);
        let damage = b"{bad backup";
        fs::write(&backup, damage).unwrap();

        assert_eq!(
            read_json::<Preferences>(&f.path).unwrap(),
            Some(Fixture::pref("en"))
        );
        assert_eq!(fs::read(&backup).unwrap(), damage);
    }

    #[test]
    fn mode_b_validation_rejection_keeps_primary_and_backup_bytes() {
        let f = Fixture::new();
        let store = JsonStore::default();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        let original = fs::read(&f.path).unwrap();

        let error = store
            .update::<Preferences, ()>(
                &f.path,
                || Fixture::pref("ru"),
                |prefs| {
                    prefs.language = "invalid".to_owned();
                    Err("Validation denied".to_owned())
                },
            )
            .unwrap_err();
        assert_eq!(error, "Validation denied");
        assert_eq!(fs::read(&f.path).unwrap(), original);
        assert!(!backup_path(&f.path).exists());
    }

    #[test]
    fn mode_b_third_successful_save_backs_up_the_latest_valid_primary() {
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        save_json(&f.path, &Fixture::pref("ru")).unwrap();
        save_json(&f.path, &Fixture::pref("es")).unwrap();

        let current = read_json::<Preferences>(&f.path).unwrap();
        assert_eq!(current, Some(Fixture::pref("es")));
        let last_good: Preferences =
            serde_json::from_slice(&fs::read(backup_path(&f.path)).unwrap()).unwrap();
        assert_eq!(last_good, Fixture::pref("ru"));
    }

    #[test]
    fn given_valid_primary_when_backup_is_unreadable_then_read_ignores_backup() {
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        let primary = fs::read(&f.path).unwrap();
        let backup = backup_path(&f.path);
        fs::create_dir(&backup).unwrap();

        assert_eq!(
            read_json::<Preferences>(&f.path).unwrap(),
            Some(Fixture::pref("en"))
        );

        assert_eq!(fs::read(&f.path).unwrap(), primary);
        assert!(backup.is_dir());
        assert_eq!(fs::read_dir(&f.dir).unwrap().count(), 2);
    }

    #[test]
    fn given_primary_io_error_when_valid_backup_exists_then_no_mutation_or_recovery() {
        let f = Fixture::new();
        fs::create_dir(&f.path).unwrap();
        let sentinel = f.path.join("owned-fixture.txt");
        fs::write(&sentinel, b"preserve").unwrap();
        let backup = backup_path(&f.path);
        let previous = serde_json::to_vec(&Fixture::pref("en")).unwrap();
        fs::write(&backup, &previous).unwrap();

        assert!(read_json::<Preferences>(&f.path)
            .unwrap_err()
            .contains("Cannot read"));

        assert!(f.path.is_dir());
        assert_eq!(fs::read(sentinel).unwrap(), b"preserve");
        assert_eq!(fs::read(backup).unwrap(), previous);
        assert_eq!(fs::read_dir(&f.dir).unwrap().count(), 2);
    }

    #[test]
    fn given_missing_primary_and_invalid_backup_when_updating_then_defaults_are_not_used() {
        let f = Fixture::new();
        let backup = backup_path(&f.path);
        let damage = br#"{"roots":17}"#;
        fs::write(&backup, damage).unwrap();
        let store = JsonStore::default();

        let error = store
            .update::<Preferences, ()>(
                &f.path,
                || panic!("invalid backup must not use defaults"),
                |_| panic!("invalid backup must not run mutation"),
            )
            .unwrap_err();

        assert!(error.contains("backup"));
        assert!(!f.path.exists());
        assert_eq!(fs::read(backup).unwrap(), damage);
        assert_eq!(fs::read_dir(&f.dir).unwrap().count(), 1);
    }

    #[test]
    fn given_schema_damage_when_noop_update_recovers_then_backup_and_quarantine_preserve_bytes() {
        let f = Fixture::new();
        let backup = backup_path(&f.path);
        let previous = b"{ \"roots\": [\"/repo\"], \"language\": \"en\" }\n";
        let damaged = br#"{"roots":17,"language":"en"}"#;
        fs::write(&f.path, damaged).unwrap();
        fs::write(&backup, previous).unwrap();
        let store = JsonStore::default();

        let result = store
            .update(
                &f.path,
                || panic!("valid backup must prevent defaults"),
                |prefs: &mut Preferences| {
                    assert_eq!(*prefs, Fixture::pref("en"));
                    Ok((prefs.language.clone(), false))
                },
            )
            .unwrap();

        assert_eq!(result, "en");
        assert_eq!(fs::read(&f.path).unwrap(), previous);
        assert_eq!(fs::read(&backup).unwrap(), previous);
        let copies: Vec<_> = fs::read_dir(&f.dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("config.json.corrupt.")
            })
            .collect();
        assert_eq!(copies.len(), 1);
        assert_eq!(fs::read(&copies[0]).unwrap(), damaged);
        assert_eq!(fs::read_dir(&f.dir).unwrap().count(), 3);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&copies[0]).unwrap().permissions().mode() & 0o077,
                0
            );
        }
    }

    #[test]
    fn given_valid_snapshots_when_transaction_does_not_commit_then_both_bytes_stay_exact() {
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        save_json(&f.path, &Fixture::pref("ru")).unwrap();
        let primary = fs::read(&f.path).unwrap();
        let backup = backup_path(&f.path);
        let previous = fs::read(&backup).unwrap();
        let store = JsonStore::default();

        let unchanged = store
            .update(
                &f.path,
                || panic!("valid primary must prevent defaults"),
                |prefs: &mut Preferences| {
                    prefs.language = "es".into();
                    Ok((17u32, false))
                },
            )
            .unwrap();
        assert_eq!(unchanged, 17);
        assert_eq!(fs::read(&f.path).unwrap(), primary);
        assert_eq!(fs::read(&backup).unwrap(), previous);

        let error = store
            .update::<Preferences, ()>(
                &f.path,
                || panic!("valid primary must prevent defaults"),
                |prefs| {
                    prefs.language = "es".into();
                    Err("Rejected change".into())
                },
            )
            .unwrap_err();
        assert_eq!(error, "Rejected change");
        assert_eq!(fs::read(&f.path).unwrap(), primary);
        assert_eq!(fs::read(backup).unwrap(), previous);
        assert_eq!(fs::read_dir(&f.dir).unwrap().count(), 2);
    }

    #[test]
    fn given_serialization_error_when_saving_then_no_existing_bytes_are_repaired_or_rotated() {
        #[derive(Deserialize)]
        struct RejectedValue;
        impl Serialize for RejectedValue {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("Synthetic serialization failure"))
            }
        }
        let f = Fixture::new();
        let damaged = b"{damaged";
        let backup = backup_path(&f.path);
        fs::write(&f.path, damaged).unwrap();
        fs::write(&backup, b"null").unwrap();

        let error = save_json(&f.path, &RejectedValue).unwrap_err();

        assert!(error.starts_with("Cannot serialize config:"));
        assert_eq!(fs::read(&f.path).unwrap(), damaged);
        assert_eq!(fs::read(backup).unwrap(), b"null");
        assert_eq!(fs::read_dir(&f.dir).unwrap().count(), 2);
    }

    #[test]
    fn given_directory_collision_when_atomic_rename_fails_then_owned_staging_file_is_removed() {
        let f = Fixture::new();
        fs::create_dir(&f.path).unwrap();
        let sentinel = f.path.join("owned-fixture.txt");
        fs::write(&sentinel, b"preserve").unwrap();

        assert!(atomic_replace(&f.path, b"candidate").is_err());

        assert_eq!(fs::read(sentinel).unwrap(), b"preserve");
        assert_eq!(fs::read_dir(&f.dir).unwrap().count(), 1);
    }

    #[test]
    fn given_poisoned_transaction_when_reading_or_updating_then_no_mutation_is_admitted() {
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        save_json(&f.path, &Fixture::pref("ru")).unwrap();
        let primary = fs::read(&f.path).unwrap();
        let backup = backup_path(&f.path);
        let previous = fs::read(&backup).unwrap();
        let store = JsonStore::default();

        let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = store.update::<Preferences, ()>(
                &f.path,
                || panic!("valid primary must prevent defaults"),
                |prefs| {
                    prefs.language = "es".into();
                    panic!("Synthetic transaction interruption")
                },
            );
        }));
        assert!(unwind.is_err());

        assert_eq!(
            store.read::<Preferences>(&f.path).unwrap_err(),
            "Config store lock poisoned"
        );
        assert_eq!(
            store
                .update::<Preferences, ()>(
                    &f.path,
                    || panic!("poisoned lock must prevent defaults"),
                    |_| panic!("poisoned lock must prevent mutation"),
                )
                .unwrap_err(),
            "Config store lock poisoned"
        );
        assert_eq!(fs::read(&f.path).unwrap(), primary);
        assert_eq!(fs::read(backup).unwrap(), previous);
        assert_eq!(fs::read_dir(&f.dir).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn mode_b_atomic_config_and_backup_are_not_accessible_to_other_users() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        save_json(&f.path, &Fixture::pref("en")).unwrap();
        save_json(&f.path, &Fixture::pref("ru")).unwrap();

        let backup = backup_path(&f.path);
        for path in [&f.path, &backup] {
            let mode = fs::metadata(path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
    }
}
