//! Fronteira de confiança para o consumidor de manifestos do B2.
pub(crate) mod wire;

use crate::domain::contracts::{Manifest, PublicError, PROFILE_ID};

pub(crate) fn configured() -> bool {
    super::config()
        .ok()
        .and_then(|c| c.manifest_public_key)
        .is_some_and(|s| wire::public_key(&s).is_some())
}

pub(crate) fn verify(raw: &[u8], signature: Option<&[u8]>) -> Result<Manifest, PublicError> {
    let config = super::config().map_err(|_| invalid())?;
    let manifest = authenticate(config.manifest_public_key.as_deref(), raw, signature)?;
    compatible(manifest, &config)
}
fn compatible(manifest: Manifest, config: &super::LauncherConfig) -> Result<Manifest, PublicError> {
    // LoaderId só admite Fabric no contrato v1; o launcher acompanha o canal stable.
    if manifest.channel.as_str() != "stable"
        || manifest.profile_id.as_str() != PROFILE_ID
        || manifest.minecraft != config.minecraft
        || manifest.loader.version != config.loader.version
    {
        return Err(invalid());
    }
    Ok(manifest)
}

fn invalid() -> PublicError {
    PublicError::permanent(
        "manifestSignatureInvalid",
        "Assinatura ou manifesto inválido.",
    )
}

fn authenticate(
    key: Option<&str>,
    raw: &[u8],
    signature: Option<&[u8]>,
) -> Result<Manifest, PublicError> {
    let key = key.ok_or_else(|| {
        PublicError::permanent("manifestKeyUnconfigured", "Chave pública pendente.")
    })?;
    wire::verify(key, raw, signature.ok_or_else(invalid)?).ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use ed25519_dalek::{Signer, SigningKey};
    use uuid::Uuid;
    use zeroize::Zeroizing;

    const RAW: &[u8] = include_bytes!("../../../contracts/v1/fixtures/valid/manifest.valid.json");

    #[test]
    fn compatibility_and_scope() {
        let config = super::super::config().unwrap();
        let raw = String::from_utf8_lossy(RAW);
        for version in ["1.21.1", "0.20.1"] {
            assert!(compatible(
                wire::parse(raw.replace(version, "99.0.0").as_bytes()).unwrap(),
                &config
            )
            .is_err());
        }
        let valid = String::from_utf8_lossy(RAW);
        for (from, to) in [
            ("\"channel\": \"stable\"", "\"channel\": \"Stable\""),
            (
                "\"profileId\": \"tucano-cobblemon\"",
                "\"profileId\": \"rede-tucano-cobblemon\"",
            ),
            ("\"releaseSeq\": 1", "\"releaseSeq\": 0"),
            ("\"releaseSeq\": 1", "\"releaseSeq\": 9007199254740992"),
        ] {
            let raw = valid.replace(from, to);
            assert_ne!(raw, valid, "substituição ausente: {from}");
            assert!(wire::parse(raw.as_bytes()).is_none(), "aceitou {to}");
        }
        assert!(compatible(wire::parse(RAW).unwrap(), &config).is_ok());
        // Canal é um ID válido no contrato, mas o launcher só sincroniza stable.
        for channel in ["beta", "nightly"] {
            let beta = valid.replace(
                "\"channel\": \"stable\"",
                &format!("\"channel\": \"{channel}\""),
            );
            assert!(wire::parse(beta.as_bytes()).is_some());
            assert!(compatible(wire::parse(beta.as_bytes()).unwrap(), &config).is_err());
        }
        for path in [
            "mods/CON.jar",
            "mods/../a",
            "world/a",
            "config/Accounts.dat",
            "mods/logs/a",
            "mods/SideMods/a.jar",
            "config/sidemods.json",
            "config/settings.json",
        ] {
            assert!(wire::parse(raw.replace("mods/example.jar", path).as_bytes()).is_none());
        }
        assert!(wire::valid_files([("mods/A", 1), ("mods/a", 1)].into_iter()).is_none());
        let paths: Vec<_> = (0..9).map(|i| format!("mods/{i}")).collect();
        assert!(wire::valid_files(paths.iter().map(|p| (p.as_str(), 512 * 1024 * 1024))).is_none());
    }
    fn pair() -> SigningKey {
        let mut seed = Zeroizing::new([0u8; 32]);
        for chunk in seed.as_chunks_mut::<16>().0 {
            chunk.copy_from_slice(Uuid::new_v4().as_bytes());
        }
        SigningKey::from_bytes(&seed)
    }

    #[test]
    fn raw_bytes_key_and_domain_must_match() {
        let key = pair();
        let public = STANDARD.encode(key.verifying_key().as_bytes());
        let other = STANDARD.encode(pair().verifying_key().as_bytes());
        let sign = |prefix: &[u8], bytes: &[u8]| {
            STANDARD.encode(key.sign(&[prefix, bytes].concat()).to_bytes())
        };
        let domain = b"tucano-cobblemon-manifest-v1\0";
        let sig = sign(domain, RAW);
        let check = |key: &str, bytes: &[u8], sig: &str| {
            authenticate(Some(key), bytes, Some(sig.as_bytes()))
        };
        assert!(check(&public, RAW, &sig).is_ok());
        assert!(check(&other, RAW, &sig).is_err());
        assert!(check(&public, &[RAW, b" "].concat(), &sig).is_err());
        assert!(check(&public, RAW, &sign(b"tucano-cobblemon-manifest-v2\0", RAW)).is_err());
        for bad in [
            sig[..87].to_owned(),
            sig[..86].to_owned(),
            format!("{sig}\n"),
            "!".repeat(88),
            "A".repeat(88),
        ] {
            assert_eq!(
                check(&public, RAW, &bad).unwrap_err().code,
                "manifestSignatureInvalid"
            );
        }
        for bad in [
            format!("{public} "),
            STANDARD.encode([0; 32]),
            STANDARD.encode([1; 31]),
        ] {
            assert!(check(&bad, RAW, &sig).is_err());
        }
        assert_eq!(
            authenticate(None, RAW, None).unwrap_err().code,
            "manifestKeyUnconfigured"
        );
        assert_eq!(
            authenticate(Some(&public), RAW, None).unwrap_err().code,
            "manifestSignatureInvalid"
        );
        let v2 =
            String::from_utf8_lossy(RAW).replace("\"schemaVersion\": 1", "\"schemaVersion\": 2");
        assert!(check(&public, v2.as_bytes(), &sign(domain, v2.as_bytes())).is_err());
    }
}
