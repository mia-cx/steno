//! The main key, where it is kept, and the keys made from it.

use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::{Error, Result};

/// Where main keys are kept. Each database has its own key under its own name, so a new one never replaces another.
pub trait KeyStore {
    /// Gives [`Error::KeyMissing`] when there is no key with this name, and [`Error::KeyLocked`] when it can't be read now.
    fn read(&self, name: &str) -> Result<Vec<u8>>;
    fn write(&self, name: &str, key: &[u8]) -> Result<()>;
}

/// The same for what the owner gives and takes back, such as the key for a service. A database never loses its key.
pub trait SecretStore: KeyStore {
    /// One that isn't there is fine.
    fn delete(&self, name: &str) -> Result<()>;
}

/// The system's own password store: Keychain on macOS, Credential Manager on Windows, Secret Service on Linux.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub struct PasswordStore;

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
impl KeyStore for PasswordStore {
    fn read(&self, name: &str) -> Result<Vec<u8>> {
        Ok(keyring::Entry::new("Steno", name)?.get_secret()?)
    }

    fn write(&self, name: &str, key: &[u8]) -> Result<()> {
        Ok(keyring::Entry::new("Steno", name)?.set_secret(key)?)
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
impl SecretStore for PasswordStore {
    fn delete(&self, name: &str) -> Result<()> {
        match keyring::Entry::new("Steno", name)?.delete_credential() {
            Err(keyring::Error::NoEntry) => Ok(()),
            result => Ok(result?),
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
impl From<keyring::Error> for Error {
    fn from(error: keyring::Error) -> Self {
        match error {
            keyring::Error::NoEntry => Self::KeyMissing,
            // Its message could hold the key.
            keyring::Error::BadEncoding(_) | keyring::Error::BadDataFormat(..) => Self::KeyWrong,
            other => Self::KeyLocked(other.to_string()),
        }
    }
}

/// Names a database and its key. It is made from the key and is also the database's salt, its first 16 bytes. So a key can
/// be checked before anything opens the database, which would already change files.
pub(crate) type Id = [u8; 16];

#[derive(Clone)]
pub(crate) struct Key(pub Zeroizing<[u8; 32]>);

impl Key {
    pub fn new() -> Self {
        Self(Zeroizing::new(random()))
    }

    pub fn read(keys: &dyn KeyStore, id: &Id) -> Result<Self> {
        Self::check(&Zeroizing::new(keys.read(&hex(id))?), id).ok_or(Error::KeyWrong)
    }

    pub fn write(&self, keys: &dyn KeyStore) -> Result<()> {
        keys.write(&hex(&self.id()), &*self.0)
    }

    /// The key in these bytes, if it belongs to the database with this name.
    pub fn check(bytes: &[u8], id: &Id) -> Option<Self> {
        let key = Self(Zeroizing::new(bytes.try_into().ok()?));
        (key.id() == *id).then_some(key)
    }

    pub fn id(&self) -> Id {
        *self.derive(&[b"steno store"])
    }

    /// Has to be the first thing that a new connection runs.
    pub fn pragma(&self) -> Zeroizing<String> {
        let key = Zeroizing::new(hex(&*self.derive::<32>(&[b"steno database"])));
        Zeroizing::new(format!("PRAGMA key = \"x'{}{}'\"", *key, hex(&self.id())))
    }

    pub fn recording_cipher(&self, id: &Id) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&*self.derive::<32>(&[b"steno recording", id])).into())
    }

    fn derive<const N: usize>(&self, purpose: &[&[u8]]) -> Zeroizing<[u8; N]> {
        let mut derived = Zeroizing::new([0; N]);
        let hkdf = Hkdf::<Sha256>::new(None, &*self.0);
        hkdf.expand_multi_info(purpose, &mut *derived).expect("HKDF makes up to 8160 bytes");
        derived
    }
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the system gives random numbers");
    bytes
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
