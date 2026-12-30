use super::{invalid, Result};
use crate::{infrastructure::net::GameClient, jobs::Job};
use serde::{de::DeserializeOwned, Deserialize};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;

const PISTON: &str = "https://piston-meta.mojang.com";
const MAVEN: &str = "https://maven.fabricmc.net/";

#[derive(Deserialize)]
struct Manifest {
    versions: Vec<Version>,
}
#[derive(Deserialize)]
struct Version {
    id: String,
    url: String,
    sha1: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Game {
    id: String,
    asset_index: Index,
    downloads: Client,
    libraries: Vec<Library>,
}
#[derive(Deserialize)]
struct Client {
    client: Artifact,
}
#[derive(Deserialize)]
struct Index {
    id: String,
    #[serde(flatten)]
    download: Artifact,
}
#[derive(Clone, Deserialize)]
pub(super) struct Artifact {
    pub url: String,
    pub size: u64,
    pub sha1: String,
}
#[derive(Deserialize)]
pub(super) struct Library {
    name: String,
    downloads: Downloads,
    rules: Option<Vec<Rule>>,
}
#[derive(Deserialize)]
struct Downloads {
    artifact: Artifact,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    action: String,
    os: Option<Os>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Os {
    name: Option<String>,
    arch: Option<String>,
    version: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    id: String,
    inherits_from: String,
    main_class: String,
    libraries: Vec<FabricLibrary>,
}
#[derive(Deserialize)]
struct FabricLibrary {
    name: String,
    url: String,
    size: Option<u64>,
    sha1: Option<String>,
}
#[derive(Deserialize)]
struct Assets {
    objects: BTreeMap<String, Object>,
}
#[derive(Deserialize)]
struct Object {
    hash: String,
    size: u64,
}

pub(super) struct Plan {
    pub version: String,
    pub main_class: String,
    pub index: String,
    pub index_bytes: Vec<u8>,
    pub classpath: Vec<Artifact>,
    pub natives: Vec<Artifact>,
    pub objects: BTreeMap<String, u64>,
}

pub(super) fn digest(raw: &str) -> bool {
    raw.len() == 40
        && raw
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(super) fn windows(library: &Library) -> Result<bool> {
    let mut allowed = library.rules.is_none();
    for rule in library.rules.iter().flatten() {
        if let Some(os) = &rule.os {
            if os.name.as_deref().is_some_and(|n| n != "windows")
                || os
                    .arch
                    .as_deref()
                    .is_some_and(|a| !matches!(a, "amd64" | "x86_64" | "x64"))
            {
                continue;
            }
            if os.version.is_some() {
                return Err(invalid());
            }
        }
        allowed = match rule.action.as_str() {
            "allow" => true,
            "disallow" => false,
            _ => return Err(invalid()),
        };
    }
    let classifier = library.name.split(':').nth(3).unwrap_or_default();
    Ok(allowed
        && (!classifier.starts_with("natives-") || classifier == "natives-windows")
        && !classifier.starts_with("linux-"))
}

fn fabric(lib: FabricLibrary, mc: &str, loader: &str) -> Result<Artifact> {
    let fields: Vec<_> = lib.name.split(':').collect();
    let [group, artifact, version] = fields.as_slice() else {
        return Err(invalid());
    };
    if lib.url != MAVEN
        || fields.iter().any(|s| {
            s.is_empty()
                || s.contains("..")
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-+".contains(&c))
        })
    {
        return Err(invalid());
    }
    // O profile/json omite os dois checksums. Pares conferidos nos .jar.sha1
    // do Maven oficial e nos respectivos JARs. Falhar fechado ao trocar a versão.
    let (size, sha1) = match (*group, *artifact, *version) {
        ("net.fabricmc", "intermediary", "1.21.1") if *version == mc => (
            657725,
            "4b96f58657aa282efa6bb8ae9369c2d42cf96e8c".to_owned(),
        ),
        ("net.fabricmc", "fabric-loader", "0.20.1") if *version == loader => (
            1988880,
            "7c7f9831e9f27b303d5d08decb5f4258a9f03296".to_owned(),
        ),
        ("net.fabricmc", "intermediary" | "fabric-loader", _) => return Err(invalid()),
        _ => (lib.size.ok_or_else(invalid)?, lib.sha1.ok_or_else(invalid)?),
    };
    let group = group.replace('.', "/");
    Ok(Artifact {
        url: format!("{MAVEN}{group}/{artifact}/{version}/{artifact}-{version}.jar"),
        size,
        sha1,
    })
}

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|_| invalid())
}

async fn json(
    client: &GameClient,
    job: &Job,
    url: &str,
    expected: Option<(u64, &str)>,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    client
        .fetch(job, url, &mut bytes, 4 << 20, expected, false)
        .await?;
    Ok(bytes)
}

pub(super) async fn cached_json(
    client: &GameClient,
    job: &Job,
    dir: &std::path::Path,
    url: &str,
    hash: &str,
    size: Option<u64>,
) -> Result<Vec<u8>> {
    use super::{plain, storage};
    use std::io::{Read, Write};
    if !digest(hash) || size.is_some_and(|s| s > 4 << 20) {
        return Err(invalid());
    }
    let path = dir.join(format!("{hash}.json"));
    if path.try_exists().map_err(storage)? {
        let mut data = Vec::new();
        plain(&path)
            .map_err(storage)?
            .take((4 << 20) + 1)
            .read_to_end(&mut data)
            .map_err(storage)?;
        if data.len() <= 4 << 20
            && size.is_none_or(|s| s == data.len() as u64)
            && format!("{:x}", Sha1::digest(&data)) == hash
        {
            return Ok(data);
        }
    }
    let bytes = json(client, job, url, size.map(|n| (n, hash))).await?;
    if format!("{:x}", Sha1::digest(&bytes)) != hash {
        return Err(invalid());
    }
    let mut stage = tempfile::NamedTempFile::new_in(dir).map_err(storage)?;
    stage.write_all(&bytes).map_err(storage)?;
    stage.as_file().sync_all().map_err(storage)?;
    job.check()?;
    stage.into_temp_path().persist(&path).map_err(storage)?;
    Ok(bytes)
}

pub(super) async fn resolve(
    client: &GameClient,
    job: &Job,
    cache: &std::path::Path,
    mc: &str,
    loader: &str,
) -> Result<Plan> {
    let manifest: Manifest = parse(
        &json(
            client,
            job,
            &format!("{PISTON}/mc/game/version_manifest_v2.json"),
            None,
        )
        .await?,
    )?;
    let v = manifest
        .versions
        .into_iter()
        .find(|v| v.id == mc)
        .ok_or_else(invalid)?;
    if !digest(&v.sha1) || v.url != format!("{PISTON}/v1/packages/{}/{mc}.json", v.sha1) {
        return Err(invalid());
    }
    let bytes = cached_json(client, job, cache, &v.url, &v.sha1, None).await?;
    let game: Game = parse(&bytes)?;
    let index = game.asset_index;
    let a = index.download;
    let jar = game.downloads.client;
    if game.id != mc
        || index.id.is_empty()
        || !index.id.bytes().all(|b| b.is_ascii_digit())
        || a.url != format!("{PISTON}/v1/packages/{}/{}.json", a.sha1, index.id)
        || jar.url
            != format!(
                "https://piston-data.mojang.com/v1/objects/{}/client.jar",
                jar.sha1
            )
    {
        return Err(invalid());
    }
    let index_bytes = cached_json(client, job, cache, &a.url, &a.sha1, Some(a.size)).await?;
    let assets: Assets = parse(&index_bytes)?;
    let mut objects = BTreeMap::new();
    for obj in assets.objects.into_values() {
        if !digest(&obj.hash)
            || objects
                .insert(obj.hash, obj.size)
                .is_some_and(|size| size != obj.size)
        {
            return Err(invalid());
        }
    }
    let url = format!("https://meta.fabricmc.net/v2/versions/loader/{mc}/{loader}/profile/json");
    let profile: Profile = parse(&json(client, job, &url, None).await?)?;
    if profile.inherits_from != mc
        || profile.id != format!("fabric-loader-{loader}-{mc}")
        || profile.main_class != "net.fabricmc.loader.impl.launch.knot.KnotClient"
        || !profile
            .libraries
            .iter()
            .any(|l| l.name == format!("net.fabricmc:fabric-loader:{loader}"))
        || !profile
            .libraries
            .iter()
            .any(|l| l.name == format!("net.fabricmc:intermediary:{mc}"))
    {
        return Err(invalid());
    }
    let mut classpath = Vec::new();
    let mut natives = Vec::new();
    for l in profile.libraries {
        classpath.push(fabric(l, mc, loader)?);
    }
    for lib in game.libraries {
        if !windows(&lib)? {
            continue;
        }
        let artifact = lib.downloads.artifact;
        if !artifact.url.starts_with("https://libraries.minecraft.net/")
            || !artifact.url.ends_with(".jar")
        {
            return Err(invalid());
        }
        if lib.name.ends_with(":natives-windows") {
            natives.push(artifact);
        } else {
            classpath.push(artifact);
        }
    }
    if natives.is_empty() || objects.is_empty() {
        return Err(invalid());
    }
    classpath.push(jar);
    Ok(Plan {
        version: profile.id,
        main_class: profile.main_class,
        index: index.id,
        index_bytes,
        classpath,
        natives,
        objects,
    })
}
