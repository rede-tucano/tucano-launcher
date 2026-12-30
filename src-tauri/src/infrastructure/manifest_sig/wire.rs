//! Compartilhado por fonte com o signer offline. Nenhuma operação com chave privada.
use crate::domain::contracts::Manifest;
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use std::collections::HashSet;

pub const LIMIT: usize = 4 * 1024 * 1024;
const DOMAIN: &[u8] = b"tucano-cobblemon-manifest-v1\0";

pub fn message(raw: &[u8]) -> Vec<u8> {
    [DOMAIN, raw].concat()
}

pub fn public_key(encoded: &str) -> Option<VerifyingKey> {
    if encoded.len() != 44 {
        return None;
    }
    let key = VerifyingKey::from_bytes(&STANDARD.decode(encoded).ok()?.try_into().ok()?).ok()?;
    (!key.is_weak()).then_some(key)
}

pub fn verify(public: &str, raw: &[u8], detached: &[u8]) -> Option<Manifest> {
    if raw.len() > LIMIT || detached.len() != 88 {
        return None;
    }
    let key = public_key(public)?;
    let signature = Signature::from_slice(&STANDARD.decode(detached).ok()?).ok()?;
    key.verify_strict(&message(raw), &signature).ok()?;
    parse(raw)
}

pub fn parse(raw: &[u8]) -> Option<Manifest> {
    if raw.len() > LIMIT {
        return None;
    }
    // Deserialização tipada rejeita campos extras, repetidos, tuplas e outras versões.
    let manifest: Manifest = serde_json::from_slice(raw).ok()?;
    for text in [
        &manifest.version,
        &manifest.minecraft,
        &manifest.loader.version,
    ] {
        valid_version(text.as_str())?;
    }
    valid_files(
        manifest
            .files
            .iter()
            .map(|f| (f.path.as_str(), u64::from(&f.size))),
    )?;
    Some(manifest)
}

pub fn valid_version(s: &str) -> Option<()> {
    (s.len() <= 80
        && !s.ends_with('.')
        && s.as_bytes().first()?.is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+_-".contains(&b)))
    .then_some(())
}

pub fn valid_files<'a>(files: impl ExactSizeIterator<Item = (&'a str, u64)>) -> Option<()> {
    if files.len() > 10_000 {
        return None;
    }
    let mut total = 0u64;
    let mut previous = "";
    let mut paths = HashSet::new();
    for (path, size) in files {
        total = total.checked_add(size)?;
        if !(1..=512 * 1024 * 1024).contains(&size)
            || total > 4 * 1024 * 1024 * 1024
            || path <= previous
            || path.len() > 220
            || path.split('/').count() > 12
            || !matches!(
                path.split_once('/')?.0,
                "mods" | "config" | "resourcepacks" | "shaderpacks" | "defaultconfigs" | "kubejs"
            )
            || path.to_ascii_lowercase().split('/').any(|s| {
                s.starts_with("accounts.")
                    || matches!(
                        s,
                        "saves"
                            | "sidemods"
                            | "sidemods.json"
                            | "screenshots"
                            | "logs"
                            | "options.txt"
                            | "servers.dat"
                            | "tokens.bin"
                            | "settings.json"
                            | "runtime.json"
                    )
            })
            || !path.is_ascii()
            || !paths.insert(path.to_ascii_lowercase())
        {
            return None;
        }
        previous = path;
    }
    for path in &paths {
        if path
            .match_indices('/')
            .any(|(i, _)| paths.contains(&path[..i]))
        {
            return None;
        }
    }
    Some(())
}
