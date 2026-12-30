use super::*;
use crate::jobs::Registry;
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

fn fixture(paths: &[&str], bytes: &[u8]) -> Result<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for name in paths {
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )?;
        zip.write_all(bytes)?;
    }
    Ok(zip.finish()?.into_inner())
}

#[test]
fn windows_paths_are_rejected_before_extraction() -> Result<()> {
    for name in [
        "../escape",
        "j/../a",
        "/root",
        "C:/root",
        "j/d:ads",
        r"j\bin\java.exe",
        "j/CON",
        "j/CON.jar",
        "j/NUL.json",
        "j/nul.x.y",
        "j/a./b",
        "j/a /b",
        "j/a ",
        "j/PRN.txt",
        "j/lpt9.json",
        "j/bin//x",
        "j/\u{2028}x",
        "j/\u{2029}",
        "j/x\u{1f}",
    ] {
        assert!(archive::relative(name).is_err(), "{name:?}");
    }
    for paths in [
        &["j/../escape"][..],
        &["j/bin/CON.jar"],
        &["j/bin/file:ads"],
        &["j/bin/java.exe", "j/BIN/java.exe"],
        &["j/bin/a", "j/bin/a/b"],
        &["j/bin/a", "other/bin/b"],
    ] {
        let stage = tempfile::tempdir()?;
        let path = stage.path().join("jre.tmp");
        fs::write(&path, fixture(paths, b"payload")?)?;
        assert!(
            archive::extract(plain(&path)?, stage.path(), || true).is_err(),
            "{paths:?}"
        );
    }
    Ok(())
}

#[test]
fn zip_bomb_lies_about_size_and_stops_streaming() -> Result<()> {
    let mut zip = fixture(&["j/bin/a"], &vec![0; 1 << 20])?;
    let central = zip.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    for offset in [22, central + 24] {
        zip[offset..offset + 4].copy_from_slice(&1u32.to_le_bytes());
    }
    let stage = tempfile::tempdir()?;
    let path = stage.path().join("jre.tmp");
    fs::write(&path, zip)?;
    assert!(archive::extract(plain(&path)?, stage.path(), || true).is_err());
    assert!(stage.path().join("j/bin/a").metadata()?.len() < 512 << 10);
    Ok(())
}

#[test]
fn rejects_special_files_and_excessive_entry_count() -> Result<()> {
    let source = fixture(&["j/bin/java.exe"], b"test")?;
    let central = source.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    let end = source.len() - 22;
    for special in [0x10, 0x20, 0x60, 0xa0, 0xc0, 0] {
        let mut zip = source.clone();
        if special != 0 {
            zip[central + 41] = special;
        } else {
            zip[end + 8..end + 12].copy_from_slice(&[1, 16, 1, 16]);
        }
        let stage = tempfile::tempdir()?;
        let path = stage.path().join("jre.tmp");
        fs::write(&path, zip)?;
        assert!(archive::extract(plain(&path)?, stage.path(), || true).is_err());
    }
    Ok(())
}

fn record(root: &Path) -> Result<Runtime> {
    Ok(Runtime {
        schema_version: 1,
        build: Uuid::new_v4().to_string(),
        version: "21.0.1".into(),
        sha256: "a".repeat(64),
        tree_hash: tree::digest(&tree::inspect(root, || true)?.entries),
    })
}

#[test]
fn cancelled_and_failed_swap_keep_previous_runtime_then_replace() -> Result<()> {
    let stage = tempfile::tempdir()?;
    let dir = stage.path().join(HOME);
    fs::create_dir(&dir)?;
    let old = record(&dir)?;
    let previous = dir.join(&old.build);
    fs::create_dir(&previous)?;
    fs::write(previous.join("sentinel"), b"old")?;
    fs::write(dir.join(POINTER), serde_json::to_vec(&old)?)?;

    let path = stage.path().join("jre.tmp");
    fs::write(&path, fixture(&["j/bin/java.exe"], b"exe")?)?;
    assert!(archive::extract(plain(&path)?, stage.path(), || false).is_err());
    let root = archive::extract(plain(&path)?, stage.path(), || true)?.root;
    let next = record(&root)?;
    let registry = Registry::default();
    let job = registry.reserve(|_| {}).unwrap();
    registry.cancel(job.snapshot().job_id.as_str());
    assert!(publish(&dir, &root, &next, &job).is_err());
    assert!(root.exists());
    let job = Registry::default().reserve(|_| {}).unwrap();
    assert!(publish(&dir, &stage.path().join("missing"), &next, &job).is_err());
    assert_eq!(read_pointer(&dir)?.build, old.build);
    assert_eq!(fs::read(previous.join("sentinel"))?, b"old");

    let job = Registry::default().reserve(|_| {}).unwrap();
    publish(&dir, &root, &next, &job).unwrap();
    assert_eq!(read_pointer(&dir)?.build, next.build);
    assert!(!previous.exists());
    assert_eq!(fs::read(dir.join(next.build).join("bin/java.exe"))?, b"exe");
    Ok(())
}

#[test]
fn pointer_is_bounded_and_never_selects_an_external_build() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let value = serde_json::to_value(record(temp.path())?)?;
    for (key, invalid) in [
        ("schemaVersion", serde_json::json!(2)),
        ("build", "..".into()),
        ("build", r"C:\outside".into()),
        ("version", "22".into()),
        ("version", "21.x".into()),
        ("unexpected", true.into()),
        ("sha256", "abcd".into()),
    ] {
        let mut altered = value.clone();
        altered[key] = invalid;
        fs::write(temp.path().join(POINTER), serde_json::to_vec(&altered)?)?;
        assert!(read_pointer(temp.path()).is_err());
    }
    let mut oversized = serde_json::to_vec(&value)?;
    oversized.resize(4097, b' ');
    fs::write(temp.path().join(POINTER), oversized)?;
    assert!(read_pointer(temp.path()).is_err());
    Ok(())
}

#[test]
fn lock_integrity_links_and_scoped_reset() -> Result<()> {
    let data = tempfile::tempdir()?;
    let dir = data.path().join("runtimes");
    fs::create_dir(&dir)?;
    let _lock = writer(data.path())?;
    assert!(writer(data.path()).is_err());
    assert!(purge(data.path()).is_err());
    drop(_lock);
    fs::write(dir.join("jvm.dll"), b"ok")?;
    let original = record(&dir)?;
    fs::write(dir.join("jvm.dll"), b"no")?;
    assert_ne!(original.tree_hash, record(&dir)?.tree_hash);
    let outside = data.path().join("other");
    fs::write(&outside, b"protected")?;
    let link = dir.join("alias");
    fs::hard_link(&outside, &link)?;
    assert!(record(&dir).is_err());
    assert!(purge(data.path()).is_err());
    fs::remove_file(&link)?;
    purge(data.path())?;
    assert!(!dir.exists());
    assert_eq!(fs::read(outside)?, b"protected");
    Ok(())
}

#[test]
fn replaced_zip_is_rejected_and_verified_handle_is_pinned() -> Result<()> {
    use sha2::{Digest, Sha256};
    let stage = tempfile::tempdir()?;
    let source = stage.path().join("jre.tmp");
    let mut zip = fixture(&["j/bin/java.exe"], b"first")?;
    let hash = format!("{:x}", Sha256::digest(&zip));
    let size = zip.len() as u64;
    zip[0] ^= 1;
    fs::write(&source, &zip)?;
    assert!(archive::verified(&source, size, &hash, || true).is_err());
    zip[0] ^= 1;
    fs::write(&source, &zip)?;
    assert!(archive::verified(&source, size + 1, &hash, || true).is_err());
    assert!(archive::verified(&source, size, &hash, || false).is_err());
    let pinned = archive::verified(&source, size, &hash, || true)?;
    #[cfg(windows)]
    assert!(fs::write(&source, b"replace").is_err());
    let extracted = archive::extract(pinned, stage.path(), || true)?;
    extracted.validate(|| true)?;
    Ok(())
}

#[test]
fn zip_inventory_rejects_replacement_and_injected_dll_before_probe() -> Result<()> {
    let stage = tempfile::tempdir()?;
    let source = stage.path().join("jre.tmp");
    fs::write(
        &source,
        fixture(&["jdk/bin/java.exe", "jdk/lib/modules"], b"known")?,
    )?;
    let extracted = archive::extract(plain(&source)?, stage.path(), || true)?;
    let java = extracted.root.join("bin/java.exe");
    let pinned = extracted.validate(|| true)?;
    #[cfg(windows)]
    assert!(fs::write(&java, b"other").is_err());
    drop(pinned);
    fs::write(&java, b"other")?;
    assert!(extracted.validate(|| true).is_err());
    fs::write(&java, b"known")?;
    fs::write(extracted.root.join("bin/extra.dll"), b"other")?;
    assert!(extracted.validate(|| true).is_err());
    Ok(())
}

#[test]
fn publish_rechecks_moved_tree_before_replacing_pointer() -> Result<()> {
    let stage = tempfile::tempdir()?;
    let dir = stage.path().join(HOME);
    fs::create_dir(&dir)?;
    let old = record(&dir)?;
    fs::write(dir.join(POINTER), serde_json::to_vec(&old)?)?;
    let candidate = stage.path().join("candidate");
    fs::create_dir(&candidate)?;
    fs::write(candidate.join("java.exe"), b"tested")?;
    let next = record(&candidate)?;
    fs::write(candidate.join("extra.dll"), b"unexpected")?;
    let job = Registry::default().reserve(|_| {}).unwrap();
    assert!(publish(&dir, &candidate, &next, &job).is_err());
    assert_eq!(read_pointer(&dir)?.build, old.build);
    assert!(!dir.join(next.build).exists());
    Ok(())
}
