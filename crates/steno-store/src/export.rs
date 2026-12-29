//! An encrypted copy of everything under a password.
//!
//! The file starts with [`MAGIC`], a salt and a nonce, and then the main key, encrypted with a key that Argon2id makes from
//! the password. After that comes a tar archive of the recordings and the database. Those are encrypted already.

use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Write},
    path::Path,
};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use zeroize::Zeroizing;

use crate::{
    DATABASE, Error, KeyStore, RECORDINGS, Result, Store, connect, id_of,
    key::{Id, Key, hex, random},
    remove_if_there,
};

const MAGIC: &[u8; 16] = b"steno export 01\n";
const SALT: usize = 16;
const NONCE: usize = 24;
const SEALED_KEY: usize = 48;

impl Store {
    /// Writes a copy of everything to one file. A file that is there already is only replaced once the new one is complete.
    pub fn export(&self, to: &Path, password: &str) -> Result<()> {
        let mut part = OsString::from(to);
        part.push(".part");
        let snapshot = self.folder.join("export.db");
        let result = self.write_export(part.as_ref(), &snapshot, password);
        remove_if_there(&snapshot)?;
        let result = result.and_then(|()| Ok(fs::rename(&part, to)?));
        if result.is_err() {
            remove_if_there(part.as_ref())?;
        }
        result
    }

    fn write_export(&self, to: &Path, snapshot: &Path, password: &str) -> Result<()> {
        // A copy, so that a running Call can go on writing meanwhile. SQLCipher encrypts it with the same key.
        remove_if_there(snapshot)?;
        let name = snapshot.to_str().ok_or(io::Error::from(io::ErrorKind::InvalidFilename))?;
        self.db.execute("VACUUM INTO ?1", [name])?;

        let mut file = BufWriter::new(File::create(to)?);
        let (salt, nonce) = (random::<SALT>(), random::<NONCE>());
        let sealed = password_cipher(password, &salt).encrypt(&nonce.into(), Payload { msg: &*self.key.0, aad: MAGIC });
        file.write_all(&[MAGIC.as_slice(), &salt, &nonce, &sealed.expect("a key is short enough")].concat())?;

        let mut archive = tar::Builder::new(file);
        let mut query = self.db.prepare("SELECT id FROM recordings")?;
        let ids = query.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<Vec<Id>>>()?;
        for id in ids {
            match File::open(self.recording_path(&id)) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                file => add(&mut archive, file?, &format!("{RECORDINGS}/{}", hex(&id)))?,
            }
        }
        // It comes last, so that an export that was cut off has no database and can't pass for a whole one.
        add(&mut archive, File::open(snapshot)?, DATABASE)?;
        let file = archive.into_inner()?.into_inner().map_err(io::IntoInnerError::into_error)?;
        Ok(file.sync_all()?)
    }

    /// Opens an export in a folder without a database, and saves its key in this key store. A wrong password, a damaged
    /// export or a full disk leaves no database behind, so it can be tried again.
    pub fn import(from: &Path, password: &str, folder: &Path, keys: &dyn KeyStore) -> Result<Self> {
        if folder.join(DATABASE).try_exists()? {
            return Err(Error::AlreadyExists);
        }
        let mut file = BufReader::new(File::open(from)?);
        let key = read_key(&mut file, password)?;
        fs::create_dir_all(folder.join(RECORDINGS))?;
        // Unpacks beside where everything goes, on the same disk. It always has the same name, so that what a crash left
        // here goes away with the next try.
        const UNFINISHED: &str = "unfinished-import";
        if folder.join(UNFINISHED).try_exists()? {
            fs::remove_dir_all(folder.join(UNFINISHED))?;
        }
        let unpacked = tempfile::Builder::new().prefix(UNFINISHED).rand_bytes(0).tempdir_in(folder)?;
        unpack(file, unpacked.path(), &key)?;
        key.write(keys)?;
        for recording in fs::read_dir(unpacked.path().join(RECORDINGS))? {
            let recording = recording?;
            fs::rename(recording.path(), folder.join(RECORDINGS).join(recording.file_name()))?;
        }
        fs::rename(unpacked.path().join(DATABASE), folder.join(DATABASE))?;
        Self::open(folder, keys)
    }
}

/// Adds a file as long as it is now, because a recording can grow meanwhile.
fn add(archive: &mut tar::Builder<impl Write>, file: File, name: &str) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    let size = file.metadata()?.len();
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

fn unpack(file: impl Read, folder: &Path, key: &Key) -> Result<()> {
    fs::create_dir(folder.join(RECORDINGS))?;
    // An archive that was cut off or changed gives an error without a kind of its own.
    tar::Archive::new(file).unpack(folder).map_err(|error| match error.kind() {
        io::ErrorKind::Other => Error::Damaged,
        _ => error.into(),
    })?;
    let database = folder.join(DATABASE);
    if !database.try_exists()? || id_of(&database)? != key.id() {
        return Err(Error::Damaged);
    }
    // Gives a row for each page that isn't what Steno wrote.
    let db = connect(&database, key)?;
    let is_damaged = db.prepare("PRAGMA cipher_integrity_check")?.exists([])?;
    if is_damaged { Err(Error::Damaged) } else { Ok(()) }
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
