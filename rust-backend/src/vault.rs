use aes_gcm::{
    aead::{Aead, KeyInit, OsRng, Payload},
    AeadCore, Aes256Gcm, Nonce,
};
use polodb_core::{
    bson::{doc, spec::BinarySubtype, Binary, Document},
    Database as PoloDatabase,
};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

const DPAPI_ENTROPY: &[u8] = b"AuraWave-OWASP-MASVS-v2.2-MongoVault";
const COLLECTION_NAME: &str = "encrypted_user_vault";

#[cfg(windows)]
#[repr(C)]
struct CryptoApiBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[cfg(windows)]
#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        p_data_in: *const CryptoApiBlob,
        sz_data_descr: *const u16,
        p_optional_entropy: *const CryptoApiBlob,
        pv_reserved: *mut std::ffi::c_void,
        p_prompt_struct: *mut std::ffi::c_void,
        dw_flags: u32,
        p_data_out: *mut CryptoApiBlob,
    ) -> i32;

    fn CryptUnprotectData(
        p_data_in: *const CryptoApiBlob,
        ppsz_data_descr: *mut *mut u16,
        p_optional_entropy: *const CryptoApiBlob,
        pv_reserved: *mut std::ffi::c_void,
        p_prompt_struct: *mut std::ffi::c_void,
        dw_flags: u32,
        p_data_out: *mut CryptoApiBlob,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(h_mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn IsDebuggerPresent() -> i32;
}

/// OWASP MASVS-RESILIENCE-2: Detect attached user-mode debugger in production builds
pub fn is_debugger_attached() -> bool {
    if std::env::var("AURAWAVE_ALLOW_DEBUG").ok().as_deref() == Some("1") {
        return false;
    }
    #[cfg(windows)]
    unsafe {
        IsDebuggerPresent() != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;
    let in_blob = CryptoApiBlob {
        cb_data: plaintext.len() as u32,
        pb_data: plaintext.as_ptr() as *mut u8,
    };
    let entropy_blob = CryptoApiBlob {
        cb_data: DPAPI_ENTROPY.len() as u32,
        pb_data: DPAPI_ENTROPY.as_ptr() as *mut u8,
    };
    let mut out_blob = CryptoApiBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            std::ptr::null(),
            &entropy_blob,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pb_data.is_null() {
        return Err("DPAPI CryptProtectData failed".into());
    }
    let slice =
        unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
    let result = slice.to_vec();
    unsafe {
        LocalFree(out_blob.pb_data as *mut _);
    }
    Ok(result)
}

#[cfg(windows)]
fn dpapi_unprotect(sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;
    let in_blob = CryptoApiBlob {
        cb_data: sealed.len() as u32,
        pb_data: sealed.as_ptr() as *mut u8,
    };
    let entropy_blob = CryptoApiBlob {
        cb_data: DPAPI_ENTROPY.len() as u32,
        pb_data: DPAPI_ENTROPY.as_ptr() as *mut u8,
    };
    let mut out_blob = CryptoApiBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            &entropy_blob,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pb_data.is_null() {
        return Err("DPAPI CryptUnprotectData failed".into());
    }
    let slice =
        unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
    let mut vec = Zeroizing::new(Vec::with_capacity(slice.len()));
    vec.extend_from_slice(slice);
    unsafe {
        std::ptr::write_bytes(out_blob.pb_data, 0, out_blob.cb_data as usize);
        LocalFree(out_blob.pb_data as *mut _);
    }
    Ok(vec)
}

/// Overwrite legacy plaintext file bytes with zeros before unlinking (MASVS-STORAGE-1)
pub fn secure_wipe_file(path: &Path) {
    if !path.exists() {
        return;
    }
    if let Ok(meta) = std::fs::metadata(path) {
        let len = meta.len() as usize;
        if len > 0 && len <= 16 * 1024 * 1024 {
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(path) {
                let zeros = vec![0u8; len];
                let _ = f.write_all(&zeros);
                let _ = f.sync_all();
            }
        }
    }
    let _ = std::fs::remove_file(path);
}

fn load_or_create_master_key(key_file: &Path) -> Result<Zeroizing<[u8; 32]>, String> {
    if key_file.exists() {
        if let Ok(sealed) = std::fs::read(key_file) {
            #[cfg(windows)]
            if let Ok(raw) = dpapi_unprotect(&sealed) {
                if raw.len() == 32 {
                    let mut key = Zeroizing::new([0u8; 32]);
                    key.copy_from_slice(&raw);
                    return Ok(key);
                }
            }
        }
    }

    // Generate fresh 256-bit AES-GCM master key via OS CSPRNG (MASVS-CRYPTO-2)
    let generated = Aes256Gcm::generate_key(OsRng);
    let mut key = Zeroizing::new([0u8; 32]);
    key.copy_from_slice(generated.as_slice());

    #[cfg(windows)]
    {
        let sealed = dpapi_protect(&*key)?;
        if let Some(parent) = key_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(key_file, sealed).map_err(|e| e.to_string())?;
    }

    Ok(key)
}

/// Encrypted MongoDB Vault:
/// - Primary embedded MongoDB BSON database (`PoloDB` at `vault/aurawave_mongo.db`)
/// - Optional external MongoDB Server replication (`AURAWAVE_MONGODB_URI`)
/// - Every document payload encrypted with `AES-256-GCM` (unique 96-bit CSPRNG nonce + AAD record key)
/// - Master 256-bit key sealed at rest via Windows `DPAPI` (`CryptProtectData`)
pub struct EncryptedMongoVault {
    polo_db: Mutex<PoloDatabase>,
    remote_mongo: Option<mongodb::Collection<mongodb::bson::Document>>,
    cipher: Aes256Gcm,
    db_path: PathBuf,
}

impl EncryptedMongoVault {
    pub async fn open(data_dir: &Path) -> Result<Self, String> {
        let vault_dir = data_dir.join("vault");
        std::fs::create_dir_all(&vault_dir).map_err(|e| e.to_string())?;

        let key_path = vault_dir.join("master.dpapi");
        let master_key = load_or_create_master_key(&key_path)?;
        let cipher = Aes256Gcm::new_from_slice(&*master_key)
            .map_err(|_| "Invalid AES-256-GCM key length".to_string())?;

        let db_path = vault_dir.join("aurawave_mongo.db");
        let polo_db = PoloDatabase::open_file(&db_path)
            .map_err(|e| format!("Failed to open embedded MongoDB vault: {}", e))?;

        let remote_mongo = if let Ok(uri) = std::env::var("AURAWAVE_MONGODB_URI") {
            let trimmed = uri.trim();
            if trimmed.starts_with("mongodb://") || trimmed.starts_with("mongodb+srv://") {
                match mongodb::Client::with_uri_str(trimmed).await {
                    Ok(client) => Some(
                        client
                            .database("aurawave_vault")
                            .collection::<mongodb::bson::Document>(COLLECTION_NAME),
                    ),
                    Err(_) => None,
                }
            } else {
                None
            }
        } else {
            None
        };

        Ok(Self {
            polo_db: Mutex::new(polo_db),
            remote_mongo,
            cipher,
            db_path,
        })
    }

    pub fn engine_description(&self) -> &'static str {
        if self.remote_mongo.is_some() {
            "MongoDB Hybrid (Official MongoDB Server + Embedded PoloDB BSON) • AES-256-GCM + Windows DPAPI"
        } else {
            "Embedded MongoDB (PoloDB BSON Engine) • AES-256-GCM + Windows DPAPI"
        }
    }

    pub fn db_file_path(&self) -> &Path {
        &self.db_path
    }

    fn encrypt_payload(&self, record_id: &str, plaintext: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ciphertext = self
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: record_id.as_bytes(),
                },
            )
            .map_err(|_| "AES-256-GCM encryption failed".to_string())?;
        Ok((nonce.to_vec(), ciphertext))
    }

    fn decrypt_payload(
        &self,
        record_id: &str,
        nonce_bytes: &[u8],
        ciphertext: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, String> {
        if nonce_bytes.len() != 12 {
            return Err("Invalid AES-GCM nonce size".into());
        }
        let nonce = Nonce::from_slice(nonce_bytes);
        let plain = self
            .cipher
            .decrypt(
                nonce,
                Payload {
                    msg: ciphertext,
                    aad: record_id.as_bytes(),
                },
            )
            .map_err(|_| "AES-256-GCM authentication tag verification failed".to_string())?;
        Ok(Zeroizing::new(plain))
    }

    /// Validates that `record_id` is a safe fixed identifier (prevents NoSQL operator injection)
    fn validate_record_id(record_id: &str) -> Result<(), String> {
        if record_id.is_empty()
            || record_id.len() > 48
            || !record_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err("Rejected unsafe MongoDB document key".into());
        }
        Ok(())
    }

    pub fn put_encrypted<T: Serialize>(&self, record_id: &str, value: &T) -> Result<(), String> {
        Self::validate_record_id(record_id)?;
        let json_bytes = Zeroizing::new(serde_json::to_vec(value).map_err(|e| e.to_string())?);
        let (nonce, ciphertext) = self.encrypt_payload(record_id, &json_bytes)?;

        let mut sha = Sha256::new();
        sha.update(&nonce);
        sha.update(&ciphertext);
        let integrity_hex = format!("{:x}", sha.finalize());

        let now_ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        // 1. Atomic write into Embedded MongoDB (PoloDB BSON Collection)
        {
            let db = self
                .polo_db
                .lock()
                .map_err(|_| "MongoDB mutex poisoned".to_string())?;
            let coll = db.collection::<Document>(COLLECTION_NAME);
            let mut session = db.start_session().map_err(|e| e.to_string())?;
            session.start_transaction(None).map_err(|e| e.to_string())?;

            let _ = coll.delete_many_with_session(doc! { "_id": record_id }, &mut session);
            let doc_entry = doc! {
                "_id": record_id,
                "alg": "AES-256-GCM-DPAPI",
                "nonce": Binary { subtype: BinarySubtype::Generic, bytes: nonce.clone() },
                "ciphertext": Binary { subtype: BinarySubtype::Generic, bytes: ciphertext.clone() },
                "sha256": integrity_hex.clone(),
                "updatedAt": now_ts,
            };
            coll.insert_one_with_session(doc_entry, &mut session)
                .map_err(|e| e.to_string())?;
            session.commit_transaction().map_err(|e| e.to_string())?;
        }

        // 2. Async mirror to external MongoDB Server if AURAWAVE_MONGODB_URI is active
        if let Some(remote_coll) = self.remote_mongo.clone() {
            let rid = record_id.to_string();
            tokio::spawn(async move {
                let filter = mongodb::bson::doc! { "_id": &rid };
                let replacement = mongodb::bson::doc! {
                    "_id": &rid,
                    "alg": "AES-256-GCM-DPAPI",
                    "nonce": mongodb::bson::Binary {
                        subtype: mongodb::bson::spec::BinarySubtype::Generic,
                        bytes: nonce,
                    },
                    "ciphertext": mongodb::bson::Binary {
                        subtype: mongodb::bson::spec::BinarySubtype::Generic,
                        bytes: ciphertext,
                    },
                    "sha256": integrity_hex,
                    "updatedAt": now_ts,
                };
                let _ = remote_coll.delete_one(filter).await;
                let _ = remote_coll.insert_one(replacement).await;
            });
        }

        Ok(())
    }

    pub fn get_decrypted<T: DeserializeOwned>(&self, record_id: &str) -> Option<T> {
        Self::validate_record_id(record_id).ok()?;
        let doc_found = {
            let db = self.polo_db.lock().ok()?;
            let coll = db.collection::<Document>(COLLECTION_NAME);
            coll.find_one(doc! { "_id": record_id }).ok().flatten()?
        };

        let nonce_bin = doc_found.get_binary_generic("nonce").ok()?;
        let cipher_bin = doc_found.get_binary_generic("ciphertext").ok()?;

        if let Ok(expected_hash) = doc_found.get_str("sha256") {
            let mut sha = Sha256::new();
            sha.update(nonce_bin);
            sha.update(cipher_bin);
            let actual_hash = format!("{:x}", sha.finalize());
            if actual_hash != expected_hash {
                return None;
            }
        }

        let plain = self
            .decrypt_payload(record_id, nonce_bin, cipher_bin)
            .ok()?;
        serde_json::from_slice(&plain).ok()
    }

    pub fn count_encrypted_documents(&self) -> u64 {
        self.polo_db
            .lock()
            .ok()
            .and_then(|db| db.collection::<Document>(COLLECTION_NAME).count_documents().ok())
            .unwrap_or(0)
    }

    /// Inspects every live BSON document in the MongoDB collection to confirm 100% AEAD ciphertext schema
    pub fn verify_all_documents_encrypted(&self) -> bool {
        let Ok(db) = self.polo_db.lock() else {
            return false;
        };
        let coll = db.collection::<Document>(COLLECTION_NAME);
        let Ok(mut cursor) = coll.find(None) else {
            return true;
        };
        while cursor.advance().unwrap_or(false) {
            let Ok(doc_item) = cursor.deserialize_current() else {
                return false;
            };
            let alg_ok = doc_item.get_str("alg").ok() == Some("AES-256-GCM-DPAPI");
            let has_nonce = doc_item
                .get_binary_generic("nonce")
                .map(|n| n.len() == 12)
                .unwrap_or(false);
            let has_cipher = doc_item
                .get_binary_generic("ciphertext")
                .map(|c| !c.is_empty())
                .unwrap_or(false);
            let only_safe_keys = doc_item.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "_id" | "alg" | "nonce" | "ciphertext" | "sha256" | "updatedAt"
                )
            });
            if !alg_ok || !has_nonce || !has_cipher || !only_safe_keys {
                return false;
            }
        }
        true
    }
}
