use super::*;
use crate::jobs::Registry;

#[test]
fn os_and_architecture_filters() {
    let fixture = |name: &str, rules: &str| {
        let value = format!(
            r#"{{"name":"{name}","downloads":{{"artifact":{{"url":"x","size":1,"sha1":"abc"}}}},"rules":{rules}}}"#
        );
        metadata::windows(&serde_json::from_str(&value).unwrap()).unwrap()
    };
    let allow = r#"[{"action":"allow","os":{"name":"windows"}}]"#;
    assert!(fixture("org.lwjgl:lwjgl:3:natives-windows", allow));
    assert!(!fixture("org.lwjgl:lwjgl:3:natives-windows-x86", allow));
    assert!(!fixture("org.lwjgl:lwjgl:3:natives-windows-arm64", allow));
    assert!(!fixture(
        "org.lwjgl:lwjgl:3",
        r#"[{"action":"allow"},{"action":"disallow","os":{"arch":"x86_64"}}]"#
    ));
    assert!(!fixture(
        "org.lwjgl:lwjgl:3",
        r#"[{"action":"allow","os":{"name":"linux"}}]"#
    ));
}

#[tokio::test]
async fn cache_reuse_corruption_rollback_and_cancellation() {
    let registry = Registry::default();
    let job = registry.reserve(|_| {}).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("cache.jar");
    let artifact = Artifact {
        url: "https://invalid.example/x".into(),
        size: 3,
        sha1: format!("{:x}", Sha1::digest(b"abc")),
    };
    let client = GameClient::default();
    std::fs::write(&path, b"abc").unwrap();
    ensure(&client, &job, &artifact, &path).await.unwrap();
    for bad in [b"abd".as_slice(), b"ab"] {
        std::fs::write(&path, bad).unwrap();
        assert!(ensure(&client, &job, &artifact, &path).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bad);
        assert_eq!(temp.path().read_dir().unwrap().count(), 1);
    }
    registry.cancel(job.snapshot().job_id.as_str());
    assert!(ensure(&client, &job, &artifact, &path).await.is_err());
}

#[cfg(windows)]
#[tokio::test]
async fn replaced_download_is_rejected_and_verified_handle_blocks_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("promoted.jar");
    let job = Registry::default().reserve(|_| {}).unwrap();
    let file = Artifact {
        url: "https://invalid.example/x".into(),
        size: 3,
        sha1: format!("{:x}", Sha1::digest(b"abc")),
    };
    std::fs::write(&path, b"abc").unwrap();
    std::fs::write(&path, b"xyz").unwrap();
    assert!(checked_handle(&path, &file, &job).await.unwrap().is_none());
    std::fs::write(&path, b"abc").unwrap();
    let handle = checked_handle(&path, &file, &job).await.unwrap().unwrap();
    assert!(std::fs::write(&path, b"xyz").is_err());
    drop(handle);
    std::fs::write(&path, b"xyz").unwrap();
}

#[tokio::test]
async fn cached_metadata_requires_exact_digest_and_size() {
    let data = tempfile::tempdir().unwrap();
    let job = Registry::default().reserve(|_| {}).unwrap();
    let client = GameClient::default();
    let hash = format!("{:x}", Sha1::digest(b"{}"));
    let path = data.path().join(format!("{hash}.json"));
    let read = |size| {
        metadata::cached_json(
            &client,
            &job,
            data.path(),
            "https://invalid.example/x",
            &hash,
            size,
        )
    };
    std::fs::write(&path, b"{}").unwrap();
    assert_eq!(read(Some(2)).await.unwrap(), b"{}");
    assert!(read(Some(1)).await.is_err());
    std::fs::write(&path, b"[]").unwrap();
    assert!(read(None).await.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"[]");
}

#[test]
fn native_zip_rejects_windows_aliases_and_traversal() {
    use std::io::Write;
    for name in [
        "../escape.dll",
        "C:/x.dll",
        "a.dll:stream",
        "CON.dll",
        "NUL",
        "bad. ",
        "windows/x64/org/lwjgl/lwjgl.dll",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut zip = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"fixture").unwrap();
        let result = extract_natives(zip.finish().unwrap(), dir.path(), || true);
        assert_eq!(result.is_ok(), name.ends_with("lwjgl.dll"), "{name}");
    }
}

#[tokio::test]
#[ignore = "Baixa o cliente, bibliotecas e assets oficiais em diretório temporário"]
async fn official_install_twice() {
    let data = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        let registry = Registry::default();
        let job = registry.reserve(|_| {}).unwrap();
        let installed = install(data.path(), &job).await.unwrap();
        assert!(installed.natives.join("lwjgl.dll").is_file());
        assert!(installed
            .assets
            .join("indexes")
            .join(format!("{}.json", installed.asset_index))
            .is_file());
        assert!(std::env::split_paths(&installed.classpath).count() > 10);
        let snapshot = job.snapshot();
        assert_eq!(
            snapshot.bytes_total.as_ref().map(u64::from),
            Some(u64::from(&snapshot.bytes_done))
        );
    }
}
