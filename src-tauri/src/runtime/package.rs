use anyhow::{ensure, Result};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(remote = "Self")]
struct Release {
    vendor: String,
    release_name: String,
    binary: Binary,
}

#[derive(Deserialize)]
#[serde(remote = "Self")]
struct Binary {
    architecture: String,
    image_type: String,
    jvm_impl: String,
    os: String,
    package: Package,
}

#[derive(Deserialize)]
#[serde(remote = "Self")]
pub(super) struct Package {
    pub link: String,
    pub size: u64,
    pub checksum: String,
}

crate::strict::json_objects!(Release, Binary, Package);

pub(super) fn parse(json: &[u8]) -> Result<Package> {
    let [release]: [Release; 1] = serde_json::from_slice(json)?;
    let binary = release.binary;
    ensure!(
        release.vendor == "eclipse"
            && binary.architecture == "x64"
            && binary.image_type == "jre"
            && binary.jvm_impl == "hotspot"
            && binary.os == "windows"
    );
    let tag = release.release_name;
    let suffix = tag.strip_prefix("jdk-").and_then(|s| s.split_once('+'));
    ensure!(suffix.is_some_and(|(version, build)| {
        let mut parts = version.split('.');
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
        parts.next() == Some("21") && parts.all(digits) && digits(build)
    }));
    let mut package = binary.package;
    ensure!((1..=128 * 1024 * 1024).contains(&package.size));
    ensure!(
        package.checksum.len() == 64 && package.checksum.bytes().all(|c| c.is_ascii_hexdigit())
    );
    package.checksum.make_ascii_lowercase();
    let filename = format!(
        "OpenJDK21U-jre_x64_windows_hotspot_{}.zip",
        tag[4..].replace('+', "_")
    );
    let prefix = "https://github.com/adoptium/temurin21-binaries/releases/download";
    ensure!(
        package.link == format!("{prefix}/{tag}/{filename}")
            || package.link == format!("{prefix}/{}/{filename}", tag.replace('+', "%2B"))
    );
    Ok(package)
}

#[test]
fn only_accepts_official_jre() {
    let json = serde_json::json!([{
        "vendor":"eclipse", "release_name":"jdk-21.0.10+7",
        "binary": {
            "architecture":"x64", "image_type":"jre", "jvm_impl":"hotspot", "os":"windows",
            "package":{
                "link":"https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.10%2B7/OpenJDK21U-jre_x64_windows_hotspot_21.0.10_7.zip",
                "size":12345, "checksum":"a".repeat(64)
            }
        }
    }]).to_string();
    assert!(parse(json.as_bytes()).is_ok());
    for (from, to) in [
        ("jre", "jdk"),
        ("x64", "aarch64"),
        ("github.com", "github.com.evil"),
        ("12345", "0"),
        ("aaaa", "zzzz"),
        ("21.0", "22.0"),
    ] {
        assert!(parse(json.replace(from, to).as_bytes()).is_err());
    }
}
