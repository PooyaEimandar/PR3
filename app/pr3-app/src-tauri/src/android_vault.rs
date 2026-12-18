//! Android's vault: the approval key in the Keystore, through `VaultPlugin.kt` in the
//! app's Android project. It lives in the app rather than in `pr3-vault` because
//! BiometricPrompt needs the app's activity.

use pr3_core::trusted::{Receipt, SignedReceipt};
use pr3_vault::{Vault, VaultError};
use serde::Deserialize;
use serde_json::json;
use tauri::plugin::mobile::PluginInvokeError;
use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{Manager, Wry};

/// The Kotlin plugin, registered at startup.
pub(crate) struct VaultHandle(PluginHandle<Wry>);

#[derive(Deserialize)]
struct StorageKeyReply {
    key: String,
}

impl VaultHandle {
    pub fn storage_key(&self) -> Result<Option<String>, String> {
        let reply: StorageKeyReply = self
            .0
            .run_mobile_plugin("storageKey", ())
            .map_err(|e| e.to_string())?;
        Ok(if reply.key.is_empty() {
            None
        } else {
            Some(reply.key)
        })
    }

    pub fn save_storage_key(&self, key: &str) -> Result<(), String> {
        self.0
            .run_mobile_plugin::<serde_json::Value>("saveStorageKey", json!({ "key": key }))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn authorize_storage_recovery(&self) -> Result<(), String> {
        self.0
            .run_mobile_plugin::<serde_json::Value>("authorizeStorageRecovery", ())
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new("pr3-vault")
        .setup(|app, api| {
            let handle = api.register_android_plugin("ai.pooya.pr3", "VaultPlugin")?;
            app.manage(VaultHandle(handle));
            Ok(())
        })
        .build()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublicKeyReply {
    public_key: String,
    storage: String,
}

#[derive(Deserialize)]
struct SignReply {
    signature: String,
}

/// Open the approval vault for a native host that installs a trusted action
/// connector. Keep this out of the WebView command surface and defer key
/// creation until the host needs approval signing.
pub fn open(app: &tauri::AppHandle<Wry>) -> Result<Box<dyn Vault>, VaultError> {
    let plugin = app
        .try_state::<VaultHandle>()
        .ok_or_else(|| VaultError::Platform("Android vault plugin is not ready".into()))?;
    Ok(Box::new(KeystoreVault::open(plugin.0.clone())?))
}

struct KeystoreVault {
    handle: PluginHandle<Wry>,
    public: Vec<u8>,
    label: &'static str,
}

impl KeystoreVault {
    /// Creates the key the first time. Fails if the phone has no secure screen lock:
    /// without one there is nothing to approve with.
    fn open(handle: PluginHandle<Wry>) -> Result<Self, VaultError> {
        let reply: PublicKeyReply = handle
            .run_mobile_plugin("publicKey", ())
            .map_err(platform)?;
        let public = from_hex(&reply.public_key).ok_or(VaultError::Corrupt)?;
        let label = match reply.storage.as_str() {
            "StrongBox" => {
                "Android Keystore key in StrongBox, approved with biometrics or the screen lock"
            }
            "TEE" => "Android Keystore key in the TEE, approved with biometrics or the screen lock",
            _ => {
                "Android Keystore key (software-backed, as on emulators), approved with biometrics or the screen lock"
            }
        };
        Ok(Self {
            handle,
            public,
            label,
        })
    }
}

impl Vault for KeystoreVault {
    fn public_key(&self) -> Vec<u8> {
        self.public.clone()
    }

    fn sign(&self, receipt: Receipt, reason: &str) -> Result<SignedReceipt, VaultError> {
        let message: String = receipt
            .signing_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let reply: SignReply = self
            .handle
            .run_mobile_plugin("sign", json!({ "message": message, "reason": reason }))
            .map_err(platform)?;
        Ok(SignedReceipt {
            receipt,
            signature: reply.signature,
        })
    }

    fn label(&self) -> &'static str {
        self.label
    }
}

fn platform(error: PluginInvokeError) -> VaultError {
    match error {
        PluginInvokeError::InvokeRejected(e) if e.code.as_deref() == Some("cancelled") => {
            VaultError::Cancelled
        }
        PluginInvokeError::InvokeRejected(e) => VaultError::Platform(
            e.message
                .unwrap_or_else(|| "the Keystore failed".to_string()),
        ),
        other => VaultError::Platform(other.to_string()),
    }
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}
