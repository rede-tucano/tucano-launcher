pub(crate) mod manifest_sig;
pub(crate) mod microsoft;
pub(crate) mod net;
pub(crate) mod store;
pub(crate) mod vault;
use anyhow::Context;
use serde::Deserialize;

use crate::domain::contracts::{Loader, ProfileSnapshot, Text, UInt};

#[derive(Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LauncherConfig {
    pub(crate) minecraft: Text,
    pub(crate) loader: Loader,
    cobblemon: Text,
    azure_client_id: Option<String>,
    #[serde(rename = "serverAddress")]
    pub(crate) server_address: Option<Text>,
    discord_url: String,
    #[serde(rename = "cdnBaseUrl")]
    cdn_base_url: String,
    manifest_public_key: Option<String>,
}

crate::strict::json_objects!(LauncherConfig);

#[test]
fn config_rejects_positional_fields() {
    let raw = r#"["1",{"id":"fabric-loader","version":"1"},"1",null,null,null]"#;
    assert!(serde_json::from_str::<LauncherConfig>(raw).is_err());
}

pub(crate) use crate::domain::contracts::PROFILE_ID;

pub(crate) fn config() -> anyhow::Result<LauncherConfig> {
    let config: LauncherConfig =
        serde_json::from_str(include_str!("../../../config/launcher.json"))
            .context("Configuração local do launcher inválida.")?;
    validate_base(&config.cdn_base_url)?;
    Ok(config)
}

fn validate_base(raw: &str) -> anyhow::Result<()> {
    let url = url::Url::parse(raw)?;
    anyhow::ensure!(
        url.scheme() == "https"
            && url.has_host()
            && raw.ends_with('/')
            && !raw.contains('@')
            && url.query().is_none()
            && url.fragment().is_none()
            && url.as_str() == raw,
        "Base CDN inválida."
    );
    Ok(())
}

#[test]
fn rejects_ambiguous_base_urls() {
    for raw in [
        "http://x/",
        "https://x",
        "https://x/?q=/",
        "https://x/#/",
        "https://a:b@x/",
        "https://@x/",
    ] {
        assert!(validate_base(raw).is_err());
    }
    assert!(validate_base("https://example.org/pack/").is_ok());
}

pub(crate) fn cdn_base_url() -> anyhow::Result<String> {
    Ok(config()?.cdn_base_url)
}

pub(crate) fn discord_url() -> anyhow::Result<String> {
    Ok(config()?.discord_url)
}

pub(crate) fn client_id() -> Option<String> {
    config()
        .ok()?
        .azure_client_id
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty())
}

pub(crate) fn load_profile() -> anyhow::Result<ProfileSnapshot> {
    let config = config()?;
    Ok(ProfileSnapshot {
        profile_id: PROFILE_ID.into(),
        minecraft: config.minecraft,
        loader: config.loader,
        cobblemon: config.cobblemon,
        revision: UInt::ZERO,
        active_jobs: Vec::new(),
    })
}
