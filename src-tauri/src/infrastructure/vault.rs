//! O chamador mantém settings.lock durante load → alteração → persistência atômica.
//! Só o envelope autenticado sai deste módulo para gravação.
use std::collections::BTreeMap;

use chacha20poly1305::{
    aead::{rand_core::RngCore, AeadInPlace, OsRng},
    ChaCha20Poly1305, KeyInit, Nonce, Tag,
};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::domain::{accounts::Account, contracts::PublicError};

// Cabeçalho autenticado (formato e versão), nonce de 96 bits, corpo cifrado, tag.
const HEADER: &[u8] = b"TUCANO-VAULT\x01";
const NONCE_SIZE: usize = 12;
const TAG_SIZE: usize = 16;
const OVERHEAD: usize = HEADER.len() + NONCE_SIZE + TAG_SIZE;
const MAX_BYTES: usize = 4 * 1024 * 1024;
type MasterKey = Zeroizing<Vec<u8>>;

pub(crate) struct Tokens {
    pub uuid: Uuid,
    pub nick: String,
    pub access_token: Zeroizing<String>,
    pub refresh_token: Zeroizing<String>,
    pub expires_at: u64,
}

// Sem Debug, Display ou Serialize. As chaves do mapa são IDs internos de contas.
pub(crate) struct Vault {
    key: Option<MasterKey>,
    records: BTreeMap<Uuid, Tokens>,
}

fn unavailable() -> PublicError {
    PublicError {
        code: "vaultUnavailable".into(),
        message: "Não foi possível acessar o cofre de contas Microsoft.".into(),
        retryable: false,
        job_id: None,
    }
}

#[cfg(all(windows, not(test)))]
fn credential() -> Result<keyring::Entry, PublicError> {
    keyring::Entry::new("br.com.redetucano.launcher", "accounts-v1").map_err(|_| unavailable())
}

pub(super) fn delete_master_key() -> Result<(), PublicError> {
    #[cfg(test)]
    if FAIL_NEXT_DELETE.replace(false) {
        return Err(unavailable());
    }
    #[cfg(all(windows, not(test)))]
    match credential()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => (),
        Err(_) => return Err(unavailable()),
    }
    Ok(())
}

#[cfg(all(windows, not(test)))]
fn master_key(create: bool) -> Result<MasterKey, PublicError> {
    let entry = credential()?;
    let key = match entry.get_secret() {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(keyring::Error::NoEntry) if create => {
            let mut bytes = Zeroizing::new(vec![0; 32]);
            OsRng
                .try_fill_bytes(&mut bytes)
                .map_err(|_| unavailable())?;
            entry.set_secret(&bytes).map_err(|_| unavailable())?;
            bytes
        }
        _ => return Err(unavailable()),
    };
    if key.len() != 32 {
        return Err(unavailable());
    }
    Ok(key)
}

#[cfg(all(not(windows), not(test)))]
fn master_key(_: bool) -> Result<MasterKey, PublicError> {
    Err(unavailable())
}

#[cfg(test)]
thread_local! {
    pub(super) static FAIL_NEXT_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static FAIL_NEXT_DELETE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn master_key(create: bool) -> Result<MasterKey, PublicError> {
    if !create && FAIL_NEXT_READ.replace(false) {
        return Err(unavailable());
    }
    Ok(Zeroizing::new(vec![42; 32]))
}

impl Vault {
    // Identifica a gravação no diário. A leitura de credenciais sempre exige a autenticação AEAD.
    pub(super) fn write_tag(bytes: &[u8]) -> Option<&[u8]> {
        (bytes.len() >= OVERHEAD && bytes.starts_with(HEADER))
            .then(|| &bytes[bytes.len() - TAG_SIZE..])
    }

    pub(crate) fn load(bytes: Option<&[u8]>) -> Result<Self, PublicError> {
        Self::decode(bytes, || master_key(false))
    }

    #[cfg(test)]
    pub(crate) fn load_with_test_key(
        bytes: Option<&[u8]>,
        key: [u8; 32],
    ) -> Result<Self, PublicError> {
        let key = Zeroizing::new(key.to_vec());
        let mut vault = Self::decode(bytes, || Ok(key.clone()))?;
        vault.key = Some(key);
        Ok(vault)
    }

    fn decode(
        bytes: Option<&[u8]>,
        read_key: impl FnOnce() -> Result<MasterKey, PublicError>,
    ) -> Result<Self, PublicError> {
        let Some(bytes) = bytes else {
            return Ok(Self {
                key: None,
                records: BTreeMap::new(),
            });
        };
        if !(OVERHEAD..=MAX_BYTES).contains(&bytes.len()) || !bytes.starts_with(HEADER) {
            return Err(unavailable());
        }
        // Uma falha de acesso à chave não prova corrupção do envelope.
        let key = read_key().map_err(|mut error| {
            error.retryable = true;
            error
        })?;
        let cipher = ChaCha20Poly1305::new_from_slice(&key).map_err(|_| unavailable())?;
        let (nonce, rest) = bytes[HEADER.len()..].split_at(NONCE_SIZE);
        let (ciphertext, tag) = rest.split_at(rest.len() - TAG_SIZE);
        let mut plain = Zeroizing::new(ciphertext.to_vec());
        cipher
            .decrypt_in_place_detached(
                Nonce::from_slice(nonce),
                HEADER,
                &mut plain,
                Tag::from_slice(tag),
            )
            .map_err(|_| unavailable())?;
        let mut records = BTreeMap::new();
        let mut cursor = plain.as_slice();
        while !cursor.is_empty() {
            let id = Uuid::from_bytes(take(&mut cursor)?);
            let tokens = Tokens {
                uuid: Uuid::from_bytes(take(&mut cursor)?),
                nick: read_secret(&mut cursor)?.to_string(),
                expires_at: u64::from_le_bytes(take(&mut cursor)?),
                access_token: read_secret(&mut cursor)?,
                refresh_token: read_secret(&mut cursor)?,
            };
            if records.insert(id, tokens).is_some() {
                return Err(unavailable());
            }
        }
        Ok(Self {
            key: Some(key),
            records,
        })
    }

    pub(crate) fn verified(&self, account: &Account) -> Option<&Tokens> {
        self.records
            .get(&account.id)
            .filter(|r| r.uuid == account.uuid && r.nick == account.nick.as_str())
    }

    #[cfg(test)]
    pub(crate) fn get(&self, id: Uuid) -> Option<&Tokens> {
        self.records.get(&id)
    }

    pub(crate) fn remove(&mut self, id: Uuid) {
        self.records.remove(&id);
    }

    pub(crate) fn insert(&mut self, id: Uuid, tokens: Tokens) {
        self.records.insert(id, tokens);
    }

    pub(crate) fn encode(&self) -> Result<Vec<u8>, PublicError> {
        // Dimensionar antes de preencher evita realocar e abandonar cópias em claro.
        let mut size = OVERHEAD;
        for record in self.records.values() {
            size += 2 * 16 + 8 + 3 * 4 + record.nick.len();
            for secret in [&record.access_token, &record.refresh_token] {
                size = size.checked_add(secret.len()).ok_or_else(unavailable)?;
                if size > MAX_BYTES || secret.is_empty() {
                    return Err(unavailable());
                }
            }
        }
        let fresh;
        let key = match &self.key {
            Some(key) => key,
            None => {
                fresh = master_key(true)?;
                &fresh
            }
        };
        let cipher = ChaCha20Poly1305::new_from_slice(key).map_err(|_| unavailable())?;
        let mut nonce = [0; NONCE_SIZE];
        OsRng
            .try_fill_bytes(&mut nonce)
            .map_err(|_| unavailable())?;
        let mut plain = Zeroizing::new(Vec::with_capacity(size - OVERHEAD));
        for (id, record) in &self.records {
            plain.extend_from_slice(id.as_bytes());
            plain.extend_from_slice(record.uuid.as_bytes());
            plain.extend_from_slice(&(record.nick.len() as u32).to_le_bytes());
            plain.extend_from_slice(record.nick.as_bytes());
            plain.extend_from_slice(&record.expires_at.to_le_bytes());
            for secret in [&record.access_token, &record.refresh_token] {
                plain.extend_from_slice(&(secret.len() as u32).to_le_bytes());
                plain.extend_from_slice(secret.as_bytes());
            }
        }
        let tag = cipher
            .encrypt_in_place_detached(Nonce::from_slice(&nonce), HEADER, &mut plain)
            .map_err(|_| unavailable())?;
        let mut encoded = Vec::with_capacity(size);
        encoded.extend_from_slice(HEADER);
        encoded.extend_from_slice(&nonce);
        encoded.extend_from_slice(&plain);
        encoded.extend_from_slice(&tag);
        Ok(encoded)
    }
}

fn take<const N: usize>(cursor: &mut &[u8]) -> Result<[u8; N], PublicError> {
    let (part, rest) = cursor.split_first_chunk::<N>().ok_or_else(unavailable)?;
    *cursor = rest;
    Ok(*part)
}

fn read_secret(cursor: &mut &[u8]) -> Result<Zeroizing<String>, PublicError> {
    let len = u32::from_le_bytes(take(cursor)?) as usize;
    let (part, rest) = cursor.split_at_checked(len).ok_or_else(unavailable)?;
    *cursor = rest;
    if part.is_empty() {
        return Err(unavailable());
    }
    let secret = std::str::from_utf8(part).map_err(|_| unavailable())?;
    Ok(Zeroizing::new(secret.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens() -> Tokens {
        Tokens {
            uuid: Uuid::new_v4(),
            nick: "TestPlayer".into(),
            access_token: Zeroizing::new("fixture-access".repeat(400)),
            refresh_token: Zeroizing::new("fixture-refresh".into()),
            expires_at: 12345,
        }
    }

    #[test]
    fn roundtrip_large_tokens_random_nonce_and_logout() -> Result<(), PublicError> {
        let mut vault = Vault::decode(None, || panic!("não deve consultar o cofre do SO"))?;
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        vault.insert(first, tokens());
        vault.insert(second, tokens());
        let encoded = vault.encode()?;
        let range = HEADER.len()..HEADER.len() + NONCE_SIZE;
        assert_ne!(encoded[range.clone()], vault.encode()?[range]);
        assert!(!String::from_utf8_lossy(&encoded).contains("fixture-"));
        let mut restored = Vault::load(Some(&encoded))?;
        let record = restored.get(first).ok_or_else(unavailable)?;
        assert_eq!(record.access_token.as_str(), tokens().access_token.as_str());
        assert_eq!(record.refresh_token.as_str(), "fixture-refresh");
        assert_eq!(record.expires_at, 12345);
        restored.remove(first);
        let mut remaining = Vault::load(Some(&restored.encode()?))?;
        assert!(remaining.get(first).is_none());
        assert!(remaining.get(second).is_some());
        remaining.remove(second);
        assert!(Vault::load(Some(&remaining.encode()?))?.records.is_empty());
        Ok(())
    }

    #[test]
    fn tamper_truncation_and_missing_key_fail_closed() -> Result<(), PublicError> {
        let mut vault = Vault::load(None)?;
        vault.insert(Uuid::new_v4(), tokens());
        let encoded = vault.encode()?;
        for index in [
            0,
            HEADER.len() - 1,
            HEADER.len(),
            HEADER.len() + NONCE_SIZE,
            encoded.len() - 1,
        ] {
            let mut changed = encoded.clone();
            changed[index] ^= 1;
            assert!(Vault::load(Some(&changed)).is_err());
        }
        for len in [0, OVERHEAD - 1, OVERHEAD, encoded.len() - 1] {
            assert!(Vault::load(Some(&encoded[..len])).is_err());
        }
        assert!(Vault::load_with_test_key(Some(&encoded), [99; 32]).is_err());
        let Err(error) = Vault::decode(Some(&encoded), || Err(unavailable())) else {
            panic!("cofre existente exige a chave original");
        };
        assert_eq!(error.code, "vaultUnavailable");
        assert!(error.retryable);
        assert!(
            !format!("{error:?} {}", serde_json::to_string(&error).unwrap()).contains("fixture-")
        );
        Ok(())
    }
}
