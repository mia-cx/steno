//! An encrypted copy of everything under a password.
//!
//! The file starts with [`MAGIC`], a salt and a nonce, and then the main key, encrypted with a key that Argon2id makes from
//! the password. After that comes a tar archive of the recordings and the database. Those are encrypted already.

use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Seek, Write},
    path::Path,
};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use zeroize::Zeroizing;

use crate::{
    Audio, Error, KeyStore, Result, Store, connect, folder, id_of,
    key::{Key, hex, random},
    recording::{Saved, all_saved},
};

const MAGIC: &[u8; 16] = b"steno export 01\n";
const SALT: usize = 16;
const NONCE: usize = 24;
const SEALED_KEY: usize = 48;

impl Store {
    /// Writes a copy of everything, as it is at one moment, to one file. Things can be added meanwhile, and whoever deletes
    /// something waits until this is done. A file that is there already is only replaced once the new one is complete.
    ///
    /// Gives the recordings that it had to leave out, because they are damaged or missing. In a store that is imported from
    /// it, [`listen`](Self::listen) gives [`Error::Missing`] for those.
    pub fn export(&self, to: &Path, password: &str) -> Result<Vec<Audio>> {
        let _lock = folder::lock(&self.folder)?;
        self.finish_removals()?;
        let temporary = folder::temporary(&self.folder)?;
        let copy = temporary.path().join(folder::DATABASE);
        let name = copy.to_str().ok_or(io::Error::from(io::ErrorKind::InvalidFilename))?;
        // SQLCipher encrypts it with the same key.
        self.db.execute("VACUUM INTO ?1", [name])?;
        let recordings = all_saved(&connect(&copy, &self.key)?)?;
        let mut left_out = Vec::new();
        self.write_file(
            to,
            true,
            || true,
            |file| {
                left_out = self.write_export(file, &copy, &recordings, password)?;
                Ok(())
            },
        )?;
        Ok(left_out)
    }

    fn write_export(&self, file: &mut File, copy: &Path, recordings: &[Saved], password: &str) -> Result<Vec<Audio>> {
        let mut file = BufWriter::new(file);
        let (salt, nonce) = (random::<SALT>(), random::<NONCE>());
        let sealed = password_cipher(password, &salt).encrypt(&nonce.into(), Payload { msg: &*self.key.0, aad: MAGIC });
        file.write_all(&[MAGIC.as_slice(), &salt, &nonce, &sealed.expect("a key is short enough")].concat())?;

        let mut archive = tar::Builder::new(file);
        let mut left_out = Vec::new();
        for saved in recordings {
            let mut file = match self.check_recording(saved) {
                Ok(file) => file,
                // A disk that is going bad gives errors of its own, and that is when a backup matters most.
                Err(Error::Damaged | Error::Missing | Error::File(_)) => {
                    left_out.push(saved);
                    continue;
                }
                Err(error) => return Err(error),
            };
            file.rewind()?;
            add(&mut archive, file, saved.size(), &format!("{}/{}", folder::RECORDINGS, hex(&saved.id)))?;
        }
        if !left_out.is_empty() {
            let mut db = connect(copy, &self.key)?;
            let step = db.transaction()?;
            for saved in &left_out {
                step.execute("UPDATE recordings SET is_left_out = 1 WHERE id = ?1", [saved.id])?;
            }
            step.commit()?;
        }
        // It comes last, so that an export that was cut off has no database and can't pass for a whole one.
        let copy = File::open(copy)?;
        let size = copy.metadata()?.len();
        add(&mut archive, copy, size, folder::DATABASE)?;
        archive.into_inner()?.flush()?;
        Ok(left_out.into_iter().map(|saved| saved.audio).collect())
    }

    /// Puts an export in a folder without a store, and saves its key in this key store. It opens the database and hears
    /// every recording first, so when this works, [`open`](Self::open) finds everything that the export holds. When it
    /// fails, no store is there and it can be tried again.
    pub fn import(from: &Path, password: &str, folder: &Path, keys: &dyn KeyStore) -> Result<()> {
        fs::create_dir_all(folder)?;
        let _lock = folder::lock(folder)?;
        if folder::store(folder).try_exists()? {
            return Err(Error::AlreadyExists);
        }
        let mut file = BufReader::new(File::open(from)?);
        let key = read_key(&mut file, password)?;
        let temporary = folder::temporary(folder)?;
        unpack(file, temporary.path(), &key)?;
        let store = Self::open_with(temporary.path(), key)?;
        store.check()?;
        store.key.write(keys)?;
        drop(store);
        folder::publish(temporary.path(), folder)
    }

    /// Whether everything in a store that was just unpacked can be read.
    fn check(&self) -> Result<()> {
        // Gives a row for each page that isn't what Steno wrote.
        if self.db.prepare("PRAGMA cipher_integrity_check")?.exists([])? {
            return Err(Error::Damaged);
        }
        for saved in all_saved(&self.db)? {
            self.check_recording(&saved)?;
            File::options().write(true).open(self.recording_path(&saved.id))?.sync_all()?;
        }
        // These are on the computer that made the export.
        self.db.execute("DELETE FROM unfinished_files", [])?;
        self.empty_log()
    }
}

fn add(archive: &mut tar::Builder<impl Write>, file: File, size: u64, name: &str) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(size);
    header.set_mode(0o600);
    archive.append_data(&mut header, name, file.take(size))
}

fn read_key(file: &mut impl Read, password: &str) -> Result<Key> {
    let mut head = [0; MAGIC.len() + SALT + NONCE + SEALED_KEY];
    file.read_exact(&mut head)?;
    let (magic, rest) = head.split_at(MAGIC.len());
    let (salt, rest) = rest.split_at(SALT);
    let (nonce, msg) = rest.split_at(NONCE);
    if magic != MAGIC {
        return Err(Error::Damaged);
    }
    let nonce: [u8; NONCE] = nonce.try_into().map_err(|_| Error::Damaged)?;
    let key = password_cipher(password, salt).decrypt(&nonce.into(), Payload { msg, aad: MAGIC });
    let key = Zeroizing::new(key.map_err(|_| Error::PasswordWrong)?);
    Ok(Key(Zeroizing::new(key.as_slice().try_into().map_err(|_| Error::Damaged)?)))
}

fn unpack(file: impl Read, temporary: &Path, key: &Key) -> Result<()> {
    fs::create_dir_all(folder::recordings(temporary))?;
    // An archive that was cut off or changed gives an error without a kind of its own.
    tar::Archive::new(file).unpack(folder::store(temporary)).map_err(|error| match error.kind() {
        io::ErrorKind::Other => Error::Damaged,
        _ => error.into(),
    })?;
    match id_of(&folder::database(temporary)) {
        Ok(id) if id == key.id() => Ok(()),
        Ok(_) | Err(Error::Missing) => Err(Error::Damaged),
        Err(error) => Err(error),
    }
}

/// The second choice in RFC 9106: 64 MiB and three passes, about a quarter of a second.
fn password_cipher(password: &str, salt: &[u8]) -> XChaCha20Poly1305 {
    const MEMORY_KIB: u32 = 64 * 1024;
    const PASSES: u32 = 3;
    const LANES: u32 = 4;
    let params = Params::new(MEMORY_KIB, PASSES, LANES, None).expect("these are allowed");
    let mut key = Zeroizing::new([0; 32]);
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    argon2.hash_password_into(password.as_bytes(), salt, &mut *key).expect("the salt is long enough");
    XChaCha20Poly1305::new((&*key).into())
}
