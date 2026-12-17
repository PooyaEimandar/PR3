//! Access only the persistent default collection, never a session keyring.
use super::VaultError;
use dbus_secret_service::{Collection, EncryptionType, Error, SecretService};
use std::collections::HashMap;
use zeroize::Zeroizing;

fn unavailable(_: Error) -> VaultError {
    VaultError::Platform("Unlock your desktop keyring and restart PR3. A Secret Service provider such as GNOME Keyring or KWallet is required.".into())
}

fn attributes(service: &str) -> HashMap<&str, &str> {
    HashMap::from([("application", service), ("purpose", "sqlcipher")])
}

fn collection(bus: &SecretService) -> Result<Collection<'_>, VaultError> {
    let store = bus.get_default_collection().map_err(unavailable)?;
    if store.is_locked().map_err(unavailable)? {
        store.unlock().map_err(unavailable)?;
    }
    Ok(store)
}

pub(super) fn storage_key(service: &str) -> Result<Option<String>, VaultError> {
    let bus = SecretService::connect(EncryptionType::Dh).map_err(unavailable)?;
    let store = collection(&bus)?;
    let items = store
        .search_items(attributes(service))
        .map_err(unavailable)?;
    match items.as_slice() {
        [] => Ok(None),
        [item] => {
            let bytes = Zeroizing::new(item.get_secret().map_err(unavailable)?);
            let key = std::str::from_utf8(&bytes).map_err(|_| VaultError::Corrupt)?;
            Ok(Some(key.to_owned()))
        }
        _ => Err(VaultError::Platform(
            "Multiple PR3 database keys found in your keyring.".into(),
        )),
    }
}

pub(super) fn save_storage_key(service: &str, key: &str) -> Result<(), VaultError> {
    let bus = SecretService::connect(EncryptionType::Dh).map_err(unavailable)?;
    let store = collection(&bus)?;
    store
        .create_item(
            "PR3 encrypted storage",
            attributes(service),
            key.as_bytes(),
            true,
            "text/plain",
        )
        .map_err(unavailable)?;
    Ok(())
}

#[cfg(test)]
pub(super) fn delete_fixture(service: &str) {
    let bus = SecretService::connect(EncryptionType::Dh).unwrap();
    let store = collection(&bus).unwrap();
    let items = store.search_items(attributes(service)).unwrap();
    assert_eq!(items.len(), 1);
    items[0].delete().unwrap();
}
