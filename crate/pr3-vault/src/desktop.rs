//! SQLCipher key custody in the signed-in user's Windows Credential Manager
//! or desktop Secret Service. Never log a backend error containing secret bytes.
use super::VaultError;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;

pub(super) fn storage_key(service: &str) -> Result<Option<String>, VaultError> {
    platform::storage_key(service)
}

pub(super) fn save_storage_key(service: &str, key: &str) -> Result<(), VaultError> {
    platform::save_storage_key(service, key)?;
    // Confirm the OS store can return the key before SQLCipher creates or
    // migrates any files. A failed lookup must never lead to a new database.
    let saved = zeroize::Zeroizing::new(platform::storage_key(service)?);
    if saved.as_deref() != Some(key) {
        return Err(VaultError::Platform(
            "Could not verify the saved database key.".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an unlocked test desktop credential store"]
    fn desktop_key_round_trip() {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).unwrap();
        let service = format!("ai.pooya.pr3.test.{:032x}", u128::from_le_bytes(nonce));
        assert!(storage_key(&service).unwrap().is_none());
        for value in ["ab".repeat(32), "cd".repeat(32)] {
            save_storage_key(&service, &value).unwrap();
            assert_eq!(storage_key(&service).unwrap(), Some(value));
        }
        platform::delete_fixture(&service);
        assert!(storage_key(&service).unwrap().is_none());
    }
}
