use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use yy_ime_core::Snippet;
use zeroize::{Zeroize, Zeroizing};

const MAGIC: &[u8; 4] = b"YYR1";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const HEADER: usize = MAGIC.len() + SALT_LEN + NONCE_LEN;

pub fn data_dir() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("YY IME Rust"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA"))
}

pub fn load(path: &Path) -> io::Result<Vec<Snippet>> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

pub fn save(path: &Path, items: &[Snippet]) -> io::Result<()> {
    replace(path, &serde_json::to_vec(items)?)
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes)
}

fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{:016x}.tmp", u64::from_le_bytes(random()?)));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub struct Vault {
    path: PathBuf,
    salt: [u8; SALT_LEN],
    key: Zeroizing<[u8; 32]>,
    pub items: Vec<Snippet>,
}

fn bad_data() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid vault")
}
fn wrong_password() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "Incorrect password")
}

impl Vault {
    pub fn open(path: &Path, password: &[u8]) -> io::Result<Self> {
        let payload = match fs::read(path) {
            Ok(bytes) if bytes.starts_with(MAGIC) && bytes.len() >= HEADER + 16 => Some(bytes),
            Ok(_) => return Err(bad_data()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let salt = if let Some(bytes) = payload.as_ref() {
            bytes[4..4 + SALT_LEN].try_into().map_err(|_| bad_data())?
        } else {
            random()?
        };
        let mut key = Zeroizing::new([0; 32]);
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password, &salt, 600_000, &mut key[..]);
        let mut vault = Self {
            path: path.to_owned(),
            salt,
            key,
            items: Vec::new(),
        };
        if let Some(bytes) = payload {
            let nonce: [u8; NONCE_LEN] = bytes[4 + SALT_LEN..HEADER]
                .try_into()
                .map_err(|_| bad_data())?;
            let cipher = Aes256Gcm::new_from_slice(vault.key.as_ref()).map_err(|_| bad_data())?;
            let plain = Zeroizing::new(
                cipher
                    .decrypt(
                        &Nonce::from(nonce),
                        Payload {
                            msg: &bytes[HEADER..],
                            aad: &bytes[..HEADER],
                        },
                    )
                    .map_err(|_| wrong_password())?,
            );
            vault.items = serde_json::from_slice(&plain)?;
        } else {
            vault.store(Vec::new())?;
        }
        Ok(vault)
    }

    pub fn store(&mut self, items: Vec<Snippet>) -> io::Result<()> {
        let nonce = random::<NONCE_LEN>()?;
        let mut envelope = Vec::new();
        envelope.extend_from_slice(MAGIC);
        envelope.extend_from_slice(&self.salt);
        envelope.extend_from_slice(&nonce);
        let cipher = Aes256Gcm::new_from_slice(self.key.as_ref()).map_err(|_| bad_data())?;
        let plain = Zeroizing::new(serde_json::to_vec(&items)?);
        let encrypted = cipher
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &plain,
                    aad: &envelope,
                },
            )
            .map_err(|_| bad_data())?;
        envelope.extend_from_slice(&encrypted);
        replace(&self.path, &envelope)?;
        wipe(&mut self.items);
        self.items = items;
        Ok(())
    }
}

pub fn wipe(items: &mut Vec<Snippet>) {
    for item in items.iter_mut() {
        item.title.zeroize();
        item.category.zeroize();
        item.text.zeroize();
    }
    items.clear();
}

impl Drop for Vault {
    fn drop(&mut self) {
        wipe(&mut self.items);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_vault_is_readable_after_reopen() {
        let path = std::env::temp_dir().join(format!(
            "yy-ime-rust-test-{:016x}.dat",
            u64::from_le_bytes(random().unwrap())
        ));
        let sample = Snippet {
            title: "Sample secret".into(),
            category: "Private".into(),
            text: "定型文の本文".into(),
        };
        let mut vault = Vault::open(&path, b"test unguessable phrase").unwrap();
        vault.store(vec![sample.clone()]).unwrap();
        drop(vault);
        let encoded = fs::read(&path).unwrap();
        assert!(
            !encoded
                .windows(sample.title.len())
                .any(|bytes| bytes == sample.title.as_bytes())
        );
        assert!(Vault::open(&path, b"wrong phrase").is_err());
        assert_eq!(
            Vault::open(&path, b"test unguessable phrase")
                .unwrap()
                .items,
            [sample]
        );
        let mut invalid = encoded;
        *invalid.last_mut().unwrap() ^= 1;
        fs::write(&path, invalid).unwrap();
        assert!(Vault::open(&path, b"test unguessable phrase").is_err());
        fs::remove_file(path).unwrap();
    }
}
