//! Confined-build credential store, independent of the native keyring.
//! No host Secret Service fallback, migration or caller-defined schema keys.
use std::{collections::HashMap, ffi::OsString, path::Path};
use zeroize::Zeroizing;

const SNAP_NAME: &str = "repoticker";
const SCHEMA: &str = "com.morozhenko.repoticker.SnapCredentials";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Purpose {
    GithubLease,
    RelaySecret,
}

impl Purpose {
    fn identity(self) -> &'static str {
        match self {
            Self::GithubLease => "github-app-user-token-v1",
            Self::RelaySecret => "personal-hybrid-client-v1",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::GithubLease => "RepoTicker GitHub OAuth lease",
            Self::RelaySecret => "RepoTicker relay credential",
        }
    }
}

fn valid_environment(get: impl Fn(&str) -> Option<OsString>) -> bool {
    if get("SNAP_NAME").as_deref() != Some(std::ffi::OsStr::new(SNAP_NAME))
        || get("SECRET_BACKEND").as_deref() != Some(std::ffi::OsStr::new("file"))
        || get("SECRET_FILE_TEST_PASSWORD").is_some()
        || get("SECRET_FILE_TEST_PATH").is_some()
    {
        return false;
    }
    let (Some(snap), Some(common), Some(data), Some(home), Some(config), Some(xdg_data)) = (
        get("SNAP"),
        get("SNAP_USER_COMMON"),
        get("SNAP_USER_DATA"),
        get("HOME"),
        get("XDG_CONFIG_HOME"),
        get("XDG_DATA_HOME"),
    ) else {
        return false;
    };
    let (common, data) = (Path::new(&common), Path::new(&data));
    Path::new(&snap).is_absolute()
        && common.is_absolute()
        && data.is_absolute()
        && data != common
        && Path::new(&home) == data
        && Path::new(&config) == data.join(".config")
        && Path::new(&xdg_data) == common.join(".local/share")
}

trait Vault {
    fn lookup(&self, purpose: Purpose) -> Result<Option<String>, ()>;
    fn put(&self, purpose: Purpose, secret: &str) -> Result<(), ()>;
    fn clear(&self, purpose: Purpose) -> Result<(), ()>;
}

struct PortalVault;

impl PortalVault {
    fn open() -> Result<Self, ()> {
        if valid_environment(|name| std::env::var_os(name)) {
            Ok(Self)
        } else {
            Err(())
        }
    }

    fn schema() -> libsecret::Schema {
        libsecret::Schema::new(
            SCHEMA,
            libsecret::SchemaFlags::NONE,
            HashMap::from([("purpose", libsecret::SchemaAttributeType::String)]),
        )
    }

    fn attributes(purpose: Purpose) -> HashMap<&'static str, &'static str> {
        HashMap::from([("purpose", purpose.identity())])
    }
}

impl Vault for PortalVault {
    fn lookup(&self, purpose: Purpose) -> Result<Option<String>, ()> {
        libsecret::password_lookup_sync(
            Some(&Self::schema()),
            Self::attributes(purpose),
            gtk::gio::Cancellable::NONE,
        )
        .map(|value| value.map(|secret| secret.to_string()))
        .map_err(|_| ())
    }

    fn put(&self, purpose: Purpose, secret: &str) -> Result<(), ()> {
        libsecret::password_store_sync(
            Some(&Self::schema()),
            Self::attributes(purpose),
            Some(libsecret::COLLECTION_DEFAULT),
            purpose.label(),
            secret,
            gtk::gio::Cancellable::NONE,
        )
        .map_err(|_| ())
    }

    fn clear(&self, purpose: Purpose) -> Result<(), ()> {
        libsecret::password_clear_sync(
            Some(&Self::schema()),
            Self::attributes(purpose),
            gtk::gio::Cancellable::NONE,
        )
        .map(|_| ())
        .map_err(|_| ())
    }
}

fn verified_store(vault: &impl Vault, purpose: Purpose, secret: &str) -> Result<(), ()> {
    vault.put(purpose, secret)?;
    let observed = vault.lookup(purpose)?.map(Zeroizing::new);
    if observed.as_ref().map(|value| value.as_str()) == Some(secret) {
        Ok(())
    } else {
        Err(())
    }
}

fn verified_erase(vault: &impl Vault, purpose: Purpose) -> Result<(), ()> {
    vault.clear(purpose)?;
    let observed = vault.lookup(purpose)?.map(Zeroizing::new);
    if observed.is_none() {
        Ok(())
    } else {
        Err(())
    }
}

pub(crate) fn read(purpose: Purpose) -> Result<Option<String>, ()> {
    PortalVault::open()?.lookup(purpose)
}

pub(crate) fn store(purpose: Purpose, secret: &str) -> Result<(), ()> {
    verified_store(&PortalVault::open()?, purpose, secret)
}

pub(crate) fn erase(purpose: Purpose) -> Result<(), ()> {
    verified_erase(&PortalVault::open()?, purpose)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn environment() -> HashMap<&'static str, OsString> {
        HashMap::from([
            ("SNAP_NAME", "repoticker".into()),
            ("SECRET_BACKEND", "file".into()),
            ("SNAP", "/snap/repoticker/x1".into()),
            ("SNAP_USER_COMMON", "/fixture/private/common".into()),
            ("SNAP_USER_DATA", "/fixture/private/x1".into()),
            ("HOME", "/fixture/private/x1".into()),
            ("XDG_CONFIG_HOME", "/fixture/private/x1/.config".into()),
            (
                "XDG_DATA_HOME",
                "/fixture/private/common/.local/share".into(),
            ),
        ])
    }

    #[test]
    fn given_expected_environment_when_admitted_then_all_paths_and_backend_are_required() {
        let valid = environment();
        assert!(valid_environment(|name| valid.get(name).cloned()));
        for name in valid.keys() {
            let mut absent = valid.clone();
            absent.remove(name);
            assert!(
                !valid_environment(|key| absent.get(key).cloned()),
                "missing {name}"
            );
        }
        for (name, value) in [
            ("SNAP_NAME", "other"),
            ("SECRET_BACKEND", "service"),
            ("SNAP", "relative"),
            ("SNAP_USER_COMMON", "relative"),
            ("SNAP_USER_DATA", "relative"),
            ("HOME", "/outside"),
            ("XDG_CONFIG_HOME", "/outside"),
            ("XDG_DATA_HOME", "/outside"),
            ("SECRET_FILE_TEST_PASSWORD", ""),
            ("SECRET_FILE_TEST_PATH", ""),
            ("SNAP_USER_COMMON", "/fixture/private/x1"),
        ] {
            let mut altered = valid.clone();
            altered.insert(name, value.into());
            assert!(
                !valid_environment(|key| altered.get(key).cloned()),
                "invalid {name}"
            );
        }
    }

    #[derive(Default)]
    struct TestVault {
        values: RefCell<HashMap<Purpose, String>>,
        lookup_error: bool,
        put_error: bool,
        clear_error: bool,
        ignore_put: bool,
        ignore_clear: bool,
    }

    impl Vault for TestVault {
        fn lookup(&self, purpose: Purpose) -> Result<Option<String>, ()> {
            if self.lookup_error {
                Err(())
            } else {
                Ok(self.values.borrow().get(&purpose).cloned())
            }
        }
        fn put(&self, purpose: Purpose, secret: &str) -> Result<(), ()> {
            if self.put_error {
                return Err(());
            }
            if !self.ignore_put {
                self.values.borrow_mut().insert(purpose, secret.into());
            }
            Ok(())
        }
        fn clear(&self, purpose: Purpose) -> Result<(), ()> {
            if self.clear_error {
                return Err(());
            }
            if !self.ignore_clear {
                self.values.borrow_mut().remove(&purpose);
            }
            Ok(())
        }
    }

    #[test]
    fn given_both_purposes_when_replaced_and_erased_then_other_entry_unchanged() {
        let vault = TestVault::default();
        assert_ne!(
            Purpose::GithubLease.identity(),
            Purpose::RelaySecret.identity()
        );
        assert_ne!(
            PortalVault::attributes(Purpose::GithubLease),
            PortalVault::attributes(Purpose::RelaySecret)
        );
        assert!(verified_store(&vault, Purpose::GithubLease, "fixture-lease").is_ok());
        assert!(verified_store(&vault, Purpose::RelaySecret, "fixture-relay").is_ok());
        assert!(verified_store(&vault, Purpose::GithubLease, "fixture-rotated").is_ok());
        assert!(verified_erase(&vault, Purpose::RelaySecret).is_ok());
        assert!(verified_erase(&vault, Purpose::RelaySecret).is_ok());
        assert_eq!(
            vault.lookup(Purpose::GithubLease).unwrap().as_deref(),
            Some("fixture-rotated")
        );
        assert!(vault.lookup(Purpose::RelaySecret).unwrap().is_none());
        assert!(verified_erase(&vault, Purpose::GithubLease).is_ok());
    }

    #[test]
    fn given_failed_or_unconfirmed_backend_when_mutating_then_fail_closed() {
        for purpose in [Purpose::GithubLease, Purpose::RelaySecret] {
            for vault in [
                TestVault {
                    put_error: true,
                    ..Default::default()
                },
                TestVault {
                    lookup_error: true,
                    ..Default::default()
                },
                TestVault {
                    ignore_put: true,
                    ..Default::default()
                },
            ] {
                assert!(verified_store(&vault, purpose, "fixture").is_err());
            }
            for vault in [
                TestVault {
                    clear_error: true,
                    ..Default::default()
                },
                TestVault {
                    lookup_error: true,
                    ..Default::default()
                },
                TestVault {
                    ignore_clear: true,
                    ..Default::default()
                },
            ] {
                vault.values.borrow_mut().insert(purpose, "fixture".into());
                assert!(verified_erase(&vault, purpose).is_err());
            }
        }
    }
}
