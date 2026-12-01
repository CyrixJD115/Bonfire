//! End-to-end encryption of hub uploads (ADR-019).
//!
//! A person's devices derive one key from a passphrase only they know (argon2id with a
//! per-user salt the hub hands out); uploads are encrypted on the device, so the hub (and any
//! hub it replicates to) stores bytes it cannot read. Downloads are decrypted on the device.
//!
//! File format (`BFRE`): a 36-byte header — magic, version, key id (8 bytes, tells which
//! passphrase), nonce prefix (19 bytes), chunk size — then the payload in chunks of
//! XChaCha20-Poly1305, each with its own nonce (prefix + 32-bit counter + last-chunk flag:
//! the STREAM construction, so chunks cannot be reordered, dropped or truncated). The header
//! is the associated data of every chunk.

use std::io::{Read, Write};
use std::path::Path;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use sha2::{Digest, Sha256};

use crate::{Error, Result};

pub const MAGIC: &[u8; 4] = b"BFRE";
const VERSION: u8 = 1;
const HEADER: usize = 36;
const CHUNK: usize = 1 << 20;
const TAG: usize = 16;

/// A 256-bit key.
pub type Key = [u8; 32];

/// Derive the key from a passphrase and the user's salt (hex). Slow on purpose.
pub fn derive_key(passphrase: &str, salt_hex: &str) -> Result<Key> {
    let pass = passphrase.trim();
    if pass.chars().count() < 8 {
        return Err(Error::invalid("the passphrase must have at least 8 characters"));
    }
    let salt = hex::decode(salt_hex).map_err(|_| Error::invalid("invalid salt"))?;
    let params = argon2::Params::new(64 * 1024, 3, 1, Some(32)).map_err(|e| Error::other(e.to_string()))?;
    let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut key = [0u8; 32];
    a.hash_password_into(pass.as_bytes(), &salt, &mut key).map_err(|e| Error::other(e.to_string()))?;
    Ok(key)
}

pub fn key_from_hex(s: &str) -> Result<Key> {
    let v = hex::decode(s.trim()).map_err(|_| Error::invalid("invalid key"))?;
    v.try_into().map_err(|_| Error::invalid("invalid key length"))
}

/// A short public id of a key (which passphrase encrypted a file), not the key.
pub fn key_id(key: &Key) -> [u8; 8] {
    let mut h = Sha256::new();
    h.update(b"bonfire-e2e-key-id\0");
    h.update(key);
    let d = h.finalize();
    let mut id = [0u8; 8];
    id.copy_from_slice(&d[..8]);
    id
}

/// The key id of an encrypted file, `None` when the file is not encrypted.
pub fn file_key_id(path: &Path) -> Option<[u8; 8]> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 13];
    f.read_exact(&mut head).ok()?;
    if &head[..4] != MAGIC || head[4] != VERSION {
        return None;
    }
    let mut id = [0u8; 8];
    id.copy_from_slice(&head[5..13]);
    Some(id)
}

pub fn is_encrypted(path: &Path) -> bool {
    file_key_id(path).is_some()
}

fn nonce(prefix: &[u8], counter: u32, last: bool) -> XNonce {
    let mut n = [0u8; 24];
    n[..19].copy_from_slice(prefix);
    n[19..23].copy_from_slice(&counter.to_be_bytes());
    n[23] = u8::from(last);
    XNonce::from(n)
}

/// Read up to `n` bytes (fewer only at the end of the stream).
fn read_up_to(r: &mut impl Read, n: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(n);
    r.take(n as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Encrypt `src` into `dst` (written atomically).
pub fn encrypt_file(src: &Path, dst: &Path, key: &Key) -> Result<()> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let mut header = Vec::with_capacity(HEADER);
    header.extend_from_slice(MAGIC);
    header.push(VERSION);
    header.extend_from_slice(&key_id(key));
    let prefix: [u8; 19] = rand::random();
    header.extend_from_slice(&prefix);
    header.extend_from_slice(&(CHUNK as u32).to_le_bytes());
    let tmp = dst.with_extension("bfre-tmp");
    let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
    out.write_all(&header)?;
    let mut input = std::io::BufReader::new(std::fs::File::open(src)?);
    let mut current = read_up_to(&mut input, CHUNK)?;
    let mut counter: u32 = 0;
    loop {
        let next = if current.len() == CHUNK { read_up_to(&mut input, CHUNK)? } else { Vec::new() };
        let last = next.is_empty();
        let ct = cipher
            .encrypt(&nonce(&prefix, counter, last), Payload { msg: &current, aad: &header })
            .map_err(|_| Error::other("encryption failed"))?;
        out.write_all(&ct)?;
        if last {
            break;
        }
        counter = counter.checked_add(1).ok_or_else(|| Error::other("file too large to encrypt"))?;
        current = next;
    }
    out.flush()?;
    drop(out);
    std::fs::rename(&tmp, dst)?;
    Ok(())
}

/// Decrypt `src` into `dst` (written atomically). Fails on a wrong key or any tampering.
pub fn decrypt_file(src: &Path, dst: &Path, key: &Key) -> Result<()> {
    let mut input = std::io::BufReader::new(std::fs::File::open(src)?);
    let mut header = [0u8; HEADER];
    input.read_exact(&mut header).map_err(|_| Error::Archive("not an encrypted Bonfire archive".into()))?;
    if &header[..4] != MAGIC || header[4] != VERSION {
        return Err(Error::Archive("not an encrypted Bonfire archive".into()));
    }
    if header[5..13] != key_id(key) {
        return Err(Error::invalid(
            "this backup was encrypted with another passphrase — set the same passphrase on this device",
        ));
    }
    let prefix = &header[13..32];
    let chunk = u32::from_le_bytes([header[32], header[33], header[34], header[35]]) as usize;
    if chunk == 0 || chunk > 64 << 20 {
        return Err(Error::Archive("corrupt encrypted archive (chunk size)".into()));
    }
    let cipher = XChaCha20Poly1305::new(key.into());
    let tmp = dst.with_extension("bfr-dec-tmp");
    let result = (|| -> Result<()> {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        let mut current = read_up_to(&mut input, chunk + TAG)?;
        let mut counter: u32 = 0;
        loop {
            let next = if current.len() == chunk + TAG { read_up_to(&mut input, chunk + TAG)? } else { Vec::new() };
            let last = next.is_empty();
            let pt = cipher
                .decrypt(&nonce(prefix, counter, last), Payload { msg: &current, aad: &header })
                .map_err(|_| Error::Archive("the encrypted archive is corrupt or was tampered with".into()))?;
            out.write_all(&pt)?;
            if last {
                break;
            }
            counter = counter.checked_add(1).ok_or_else(|| Error::Archive("corrupt encrypted archive".into()))?;
            current = next;
        }
        out.flush()?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, dst)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_tamper() {
        let t = tempfile::tempdir().unwrap();
        let key = [7u8; 32];
        for len in [0usize, 5, CHUNK, CHUNK + 1, 2 * CHUNK + 3] {
            let src = t.path().join("a");
            let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            std::fs::write(&src, &data).unwrap();
            let enc = t.path().join("a.bfre");
            encrypt_file(&src, &enc, &key).unwrap();
            assert!(is_encrypted(&enc));
            assert_eq!(file_key_id(&enc), Some(key_id(&key)));
            let dec = t.path().join("a.dec");
            decrypt_file(&enc, &dec, &key).unwrap();
            assert_eq!(std::fs::read(&dec).unwrap(), data);
            // Wrong key.
            assert!(decrypt_file(&enc, &dec, &[8u8; 32]).is_err());
            // Truncation (drop the last chunk) and bit flips are detected.
            let mut bytes = std::fs::read(&enc).unwrap();
            if len > CHUNK {
                let cut = HEADER + CHUNK + TAG;
                std::fs::write(&enc, &bytes[..cut]).unwrap();
                assert!(decrypt_file(&enc, &dec, &key).is_err());
            }
            let last = bytes.len() - 1;
            bytes[last] ^= 1;
            std::fs::write(&enc, &bytes).unwrap();
            assert!(decrypt_file(&enc, &dec, &key).is_err());
        }
    }

    #[test]
    fn derive_is_stable() {
        let salt = "00112233445566778899aabbccddeeff";
        let a = derive_key("correct horse", salt).unwrap();
        assert_eq!(a, derive_key("correct horse", salt).unwrap());
        assert_ne!(a, derive_key("correct horsf", salt).unwrap());
        assert!(derive_key("short", salt).is_err());
    }
}
