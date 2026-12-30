use serde::{Deserialize, Deserializer, Serialize};

use super::values::present;
pub use super::values::{
    Channel, HttpsUrl, Nickname, ProfileId, RamGiB, RelativePath, ReleaseSeq, SchemaV1, Sha256,
    Text, UInt, PROFILE_ID,
};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(remote = "Self")]
pub enum LoaderId {
    #[serde(rename = "fabric-loader")]
    Fabric,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct Loader {
    pub id: LoaderId,
    pub version: Text,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: SchemaV1,
    pub channel: Channel,
    pub profile_id: ProfileId,
    pub release_seq: ReleaseSeq,
    pub version: Text,
    pub minecraft: Text,
    pub loader: Loader,
    #[serde(deserialize_with = "manifest_files")]
    pub files: Vec<ManifestFile>,
}

fn manifest_files<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<ManifestFile>, D::Error> {
    let files = Vec::<ManifestFile>::deserialize(de)?;
    if files.is_empty() {
        return Err(serde::de::Error::custom("manifest.files vazio"));
    }
    Ok(files)
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct ManifestFile {
    pub path: RelativePath,
    pub url: HttpsUrl,
    pub size: UInt,
    pub sha256: Sha256,
}

#[derive(Clone, PartialEq, Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct Inventory {
    pub schema_version: SchemaV1,
    pub profile_id: ProfileId,
    pub channel: Channel,
    pub release_seq: ReleaseSeq,
    pub version: Text,
    pub manifest_sha256: Sha256,
    pub revision: UInt,
    pub files: Vec<InventoryFile>,
}

#[derive(Clone, PartialEq, Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct InventoryFile {
    pub path: RelativePath,
    pub size: UInt,
    pub sha256: Sha256,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct SideMods {
    pub schema_version: SchemaV1,
    pub profile_id: Text,
    pub revision: UInt,
    pub items: Vec<SideMod>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct SideMod {
    pub mod_id: Text,
    pub version: Text,
    pub origin_id: Text,
    pub path: RelativePath,
    pub sha256: Sha256,
    pub enabled: bool,
    pub dependencies: Vec<Text>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub schema_version: SchemaV1,
    pub profile_id: Text,
    pub revision: UInt,
    #[serde(rename = "ramGiB")]
    pub ram_gib: RamGiB,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub selected_account_id: Option<Text>,
    pub offline_history: Vec<Nickname>,
    pub heads_enabled: bool,
    pub quick_play: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct PublicError {
    #[serde(deserialize_with = "nonempty")]
    pub code: String,
    #[serde(deserialize_with = "nonempty")]
    pub message: String,
    pub retryable: bool,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub job_id: Option<Text>,
}

fn nonempty<'de, D: Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    Text::deserialize(de).map(|text| text.as_str().to_owned())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
pub enum LaunchStage {
    Java,
    Pack,
    Minecraft,
    Launching,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
pub enum JobPhase {
    Idle,
    Verifying,
    Downloading,
    Committing,
    Starting,
    Playing,
    Cancelling,
    Cancelled,
    Completed,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct JobSnapshot {
    pub job_id: Text,
    pub seq: UInt,
    pub phase: JobPhase,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub stage: Option<LaunchStage>,
    pub bytes_done: UInt,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub bytes_total: Option<UInt>,
    pub files_done: UInt,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub error: Option<PublicError>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileRequest {
    pub profile_id: Text,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileSnapshot {
    pub profile_id: String,
    pub minecraft: Text,
    pub loader: Loader,
    pub cobblemon: Text,
    pub revision: UInt,
    pub active_jobs: Vec<JobSnapshot>,
}

crate::strict::json_objects!(
    Loader,
    Manifest,
    ManifestFile,
    Inventory,
    InventoryFile,
    SideMods,
    SideMod,
    Settings,
    PublicError,
    JobSnapshot,
    ProfileRequest,
    ProfileSnapshot
);
crate::strict::json_strings!(LoaderId, JobPhase, LaunchStage);
crate::strict::serialize_remote!(
    Loader,
    Manifest,
    ManifestFile,
    Inventory,
    InventoryFile,
    SideMods,
    SideMod,
    Settings,
    PublicError,
    JobSnapshot,
    ProfileRequest,
    ProfileSnapshot,
    LoaderId,
    JobPhase,
    LaunchStage
);
