// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Generic passwords in the user's macOS login keychain. These calls may prompt
//! for access and run on the same worker as the remote connection.

use arke_core::remote::RemoteUrl;
use security_framework::passwords::{
    PasswordOptions, delete_generic_password, generic_password, set_generic_password,
};

use super::{SecretKind, SecretStore, target_name};

/// The macOS credential store.
pub struct Keychain;

// Never offer a private key's passphrase to a server as a login password.
fn service(kind: SecretKind) -> &'static str {
    match kind {
        SecretKind::Password => "Arke — Network password",
        SecretKind::Passphrase => "Arke — SSH key passphrase",
    }
}

const ITEM_NOT_FOUND: i32 = -25300; // errSecItemNotFound

impl SecretStore for Keychain {
    fn load(&self, url: &RemoteUrl, kind: SecretKind) -> Option<String> {
        let options = PasswordOptions::new_generic_password(service(kind), &target_name(url));
        match generic_password(options) {
            Ok(bytes) => String::from_utf8(bytes).ok(),
            Err(err) if err.code() == ITEM_NOT_FOUND => None,
            Err(err) => {
                log::warn!("Keychain read failed ({})", err.code());
                None
            }
        }
    }

    fn save(&self, url: &RemoteUrl, kind: SecretKind, secret: &str) -> bool {
        if let Err(err) = set_generic_password(service(kind), &target_name(url), secret.as_bytes())
        {
            log::warn!("Keychain write failed ({})", err.code());
            return false;
        }
        true
    }

    fn forget(&self, url: &RemoteUrl) {
        let account = target_name(url);
        for kind in [SecretKind::Password, SecretKind::Passphrase] {
            if let Err(err) = delete_generic_password(service(kind), &account)
                && err.code() != ITEM_NOT_FOUND
            {
                log::warn!("Keychain deletion failed ({})", err.code());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SecretKind::{Passphrase, Password};
    use super::*;

    #[test]
    #[ignore = "uses a temporary entry in the current macOS login keychain"]
    fn keychain_round_trip() {
        let id = tempfile::tempdir().unwrap();
        let user = id.path().file_name().unwrap().to_str().unwrap();
        let url = RemoteUrl::parse_input(&format!("sftp://{user}@arke-test.invalid/a")).unwrap();
        assert!(Keychain.load(&url, Password).is_none());
        assert!(Keychain.load(&url, Passphrase).is_none());
        struct Cleanup(RemoteUrl);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                Keychain.forget(&self.0);
            }
        }
        let cleanup = Cleanup(url.clone());
        assert!(Keychain.save(&url, Password, "päss🔑"));
        assert_eq!(
            Keychain.load(&url.with_path("/b"), Password).as_deref(),
            Some("päss🔑")
        );
        assert!(Keychain.load(&url, Passphrase).is_none());
        assert!(Keychain.save(&url, Passphrase, "key"));
        assert!(Keychain.save(&url, Password, "updated"));
        assert_eq!(Keychain.load(&url, Password).as_deref(), Some("updated"));
        assert_eq!(Keychain.load(&url, Passphrase).as_deref(), Some("key"));
        drop(cleanup);
        assert!(Keychain.load(&url, Password).is_none());
        assert!(Keychain.load(&url, Passphrase).is_none());
    }
}
