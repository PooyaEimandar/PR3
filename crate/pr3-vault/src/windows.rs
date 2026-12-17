//! Win32 generic credentials scoped to this user and this computer. An
//! enterprise-persistent credential could roam with a Windows profile.
#![allow(unsafe_code)]

use super::VaultError;
use windows_sys::Win32::{
    Foundation::ERROR_NOT_FOUND,
    Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW, CredWriteW,
    },
};
use zeroize::{Zeroize, Zeroizing};

fn target(service: &str) -> Result<Vec<u16>, VaultError> {
    if service.is_empty() || service.contains('\0') {
        return Err(VaultError::Corrupt);
    }
    Ok(format!("PR3/{service}/sqlcipher")
        .encode_utf16()
        .chain([0])
        .collect())
}

pub(super) fn storage_key(service: &str) -> Result<Option<String>, VaultError> {
    let name = target(service)?;
    let mut raw = std::ptr::null_mut();
    // SAFETY: name is NUL-terminated. The out-pointer is used only on success.
    if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
        let error = std::io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            Ok(None)
        } else {
            Err(error.into())
        };
    }
    // SAFETY: CredReadW returns one allocated record including its blob, owned
    // by this call until CredFree. Copy only a validated 64-byte hex key.
    unsafe {
        let record = &*raw;
        let result = if record.CredentialBlobSize == 64 && !record.CredentialBlob.is_null() {
            let bytes = std::slice::from_raw_parts_mut(record.CredentialBlob, 64);
            let key = std::str::from_utf8(bytes)
                .ok()
                .filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned);
            bytes.zeroize();
            key.map(Some).ok_or(VaultError::Corrupt)
        } else {
            Err(VaultError::Corrupt)
        };
        CredFree(raw.cast());
        result
    }
}

pub(super) fn save_storage_key(service: &str, key: &str) -> Result<(), VaultError> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(VaultError::Corrupt);
    }
    let mut name = target(service)?;
    let mut bytes = Zeroizing::new(key.as_bytes().to_vec());
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: name.as_mut_ptr(),
        CredentialBlob: bytes.as_mut_ptr(),
        CredentialBlobSize: bytes.len() as u32,
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: the terminated name and key buffers live through the call.
    if unsafe { CredWriteW(&credential, 0) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn delete_fixture(service: &str) {
    use windows_sys::Win32::Security::Credentials::CredDeleteW;
    let name = target(service).unwrap();
    // SAFETY: name is a live NUL-terminated fixture identifier.
    assert_ne!(
        unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) },
        0
    );
}
