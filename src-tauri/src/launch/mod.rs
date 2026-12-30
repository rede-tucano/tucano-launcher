mod crash;
pub(crate) mod install;
mod options;
pub(crate) mod runner;
mod servers;

use crate::{
    domain::contracts::{PublicError, SchemaV1},
    infrastructure::store::{self, unavailable, Store},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
pub(crate) enum OnLaunch {
    Stay,
    Minimize,
    Close,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
pub(crate) enum Preset {
    Standard,
    CobblemonOptimized,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
pub(crate) enum Resolution {
    Default,
    #[serde(rename = "1280x720")]
    Hd,
    #[serde(rename = "1920x1080")]
    FullHd,
    Fullscreen,
}
#[derive(Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
struct FilePrefs {
    schema_version: SchemaV1,
    on_launch: OnLaunch,
    jvm_preset: Preset,
    resolution: Resolution,
}
crate::strict::json_strings!(OnLaunch, Preset, Resolution);
crate::strict::json_objects!(FilePrefs);
crate::strict::serialize_remote!(OnLaunch, Preset, Resolution, FilePrefs);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preferences {
    pub on_launch: OnLaunch,
    pub jvm_preset: Preset,
    pub resolution: Resolution,
    pub quick_play: bool,
}
impl Preferences {
    pub fn load(store: &mut Store) -> Result<Self, PublicError> {
        let file = match store::read(&store.dir.join("launch.json"), 4096)? {
            Some(bytes) => serde_json::from_slice(&bytes).map_err(unavailable)?,
            None => FilePrefs {
                schema_version: store.settings.schema_version.clone(),
                on_launch: OnLaunch::Minimize,
                jvm_preset: Preset::CobblemonOptimized,
                resolution: Resolution::Default,
            },
        };
        Ok(Self {
            on_launch: file.on_launch,
            jvm_preset: file.jvm_preset,
            resolution: file.resolution,
            quick_play: store.settings.quick_play,
        })
    }
    pub fn save(self, store: &mut Store) -> Result<Self, PublicError> {
        let file = FilePrefs {
            schema_version: store.settings.schema_version.clone(),
            on_launch: self.on_launch,
            jvm_preset: self.jvm_preset,
            resolution: self.resolution,
        };
        store::atomic(
            &store.dir,
            "launch.json",
            &serde_json::to_vec(&file).map_err(unavailable)?,
        )?;
        if store.settings.quick_play != self.quick_play {
            store.settings.quick_play = self.quick_play;
            store.save_preferences()?;
        }
        Ok(self)
    }
}

#[test]
fn launch_file_is_versioned_and_closed() {
    let json =
        r#"{"schemaVersion":1,"onLaunch":"stay","jvmPreset":"standard","resolution":"1280x720"}"#;
    assert!(serde_json::from_str::<FilePrefs>(json).is_ok());
    for bad in [
        json.replace(":1,", ":2,"),
        json.replace("stay", "exit"),
        json.replace("standard", "-javaagent:bad"),
        json.replace("1280x720", "800x600"),
        json.replace("{", r#"{"java":"x","#),
    ] {
        assert!(serde_json::from_str::<FilePrefs>(&bad).is_err());
    }
}
