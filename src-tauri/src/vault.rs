//! Opaque application secrets; native store failures are returned to the caller.
use anyhow::Context;
use hellas_private::SecretStore;
use serde::{Serialize, de::DeserializeOwned};
#[cfg(test)]
use std::path::PathBuf;
use std::{path::Path, sync::Arc};
use zeroize::Zeroizing;

#[derive(Clone)]
enum VaultBackend {
    Native {
        service: String,
    },
    #[cfg(test)]
    HeadlessFiles {
        directory: PathBuf,
        service: String,
    },
}

#[derive(Clone)]
pub struct Vault {
    store: Arc<SecretStore>,
    backend: VaultBackend,
}
impl Vault {
    pub fn native(directory: &Path) -> anyhow::Result<Self> {
        let namespace = hellas_auth::Digest::hash(directory.as_os_str().as_encoded_bytes());
        let service = format!("hellas-gate-{}", &hex::encode(namespace.as_bytes())[..24]);
        Ok(Self {
            store: Arc::new(SecretStore::native(service.clone())?),
            backend: VaultBackend::Native { service },
        })
    }
    #[cfg(test)]
    pub fn fixture(directory: &Path) -> Self {
        hellas_private::restrict_directory(directory).unwrap();
        let service = "gate-test".to_owned();
        Self {
            store: Arc::new(
                SecretStore::headless_files(directory.to_owned(), service.clone()).unwrap(),
            ),
            backend: VaultBackend::HeadlessFiles {
                directory: directory.to_owned(),
                service,
            },
        }
    }
    pub fn http_secret_store(&self, key: &str) -> hellas_providers::HttpSecretStore {
        match &self.backend {
            VaultBackend::Native { service } => hellas_providers::HttpSecretStore::Native {
                service: service.clone(),
                key: key.to_owned(),
            },
            #[cfg(test)]
            VaultBackend::HeadlessFiles { directory, service } => {
                hellas_providers::HttpSecretStore::HeadlessFiles {
                    directory: directory.clone(),
                    service: service.clone(),
                    key: key.to_owned(),
                }
            }
        }
    }
    pub fn blocking_get(&self, key: &str) -> anyhow::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(tokio::task::block_in_place(|| self.store.get(key))?)
    }
    pub fn blocking_set(&self, key: &str, value: &[u8]) -> anyhow::Result<()> {
        tokio::task::block_in_place(|| self.store.set(key, value))?;
        Ok(())
    }
    pub async fn get(&self, key: &str) -> anyhow::Result<Option<Zeroizing<Vec<u8>>>> {
        let store = self.store.clone();
        let key = key.to_owned();
        Ok(tokio::task::spawn_blocking(move || store.get(&key)).await??)
    }
    pub async fn required(&self, key: &str) -> anyhow::Result<Zeroizing<Vec<u8>>> {
        self.get(key)
            .await?
            .context("required vault entry missing; owner-approved recovery is required")
    }
    pub async fn set(&self, key: &str, value: &[u8]) -> anyhow::Result<()> {
        let store = self.store.clone();
        let key = key.to_owned();
        let value = Zeroizing::new(value.to_vec());
        tokio::task::spawn_blocking(move || store.set(&key, &value)).await??;
        Ok(())
    }
    pub async fn delete(&self, key: &str) -> anyhow::Result<()> {
        let store = self.store.clone();
        let key = key.to_owned();
        tokio::task::spawn_blocking(move || store.delete(&key)).await??;
        Ok(())
    }
}

pub fn read<T: DeserializeOwned>(path: &Path) -> anyhow::Result<Option<T>> {
    match hellas_private::read_bounded_regular_file(path, 8 << 20) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub fn write<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    #[cfg(test)]
    publication_fault::check(path)?;
    let parent = path.parent().context("metadata path needs a parent")?;
    hellas_private::create_dir_all_durable(parent)?;
    hellas_private::write_atomically(path, ".writing", &serde_json::to_vec(value)?)?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod publication_fault {
    use std::{
        collections::BTreeSet,
        path::{Path, PathBuf},
        sync::{Mutex, OnceLock},
    };
    static FAILURES: OnceLock<Mutex<BTreeSet<PathBuf>>> = OnceLock::new();
    pub fn fail_next_write(path: PathBuf) {
        FAILURES
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(path);
    }
    pub(super) fn check(path: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(
            !FAILURES
                .get_or_init(Default::default)
                .lock()
                .unwrap()
                .remove(path),
            "injected metadata publication failure"
        );
        Ok(())
    }
}
