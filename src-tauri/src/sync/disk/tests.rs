use super::*;
use crate::jobs::Registry;
use serde_json::json;

fn job() -> Job {
    Registry::default().reserve(|_| {}).unwrap()
}
fn fixture(revision: u32, files: &[(&str, &str)]) -> Inventory {
    let mut files = files.to_vec();
    files.sort_unstable();
    let files:Vec<_> = files.iter().map(|(path,bytes)|json!({
        "path":path, "size":bytes.len(), "sha256":format!("{:x}",Sha256::digest(bytes.as_bytes()))
    })).collect();
    serde_json::from_value(json!({
        "schemaVersion":1,"profileId":PROFILE_ID,"channel":"stable","releaseSeq":revision,
        "version":revision.to_string(),"revision":revision,
        "manifestSha256":format!("{revision:064x}"), "files":files
    }))
    .unwrap()
}
fn instance(data: &Path) -> PathBuf {
    data.join("instances").join(PROFILE_ID)
}
fn install(data: &Path, revision: u32, files: &[(&str, &str)]) {
    let job = job();
    let p = plan(data, fixture(revision, files), &job).unwrap();
    let dir = p.stage().unwrap();
    for (i, file) in p.missing.iter().enumerate() {
        let bytes = files
            .iter()
            .find(|(path, _)| *path == file.path.as_str())
            .unwrap()
            .1;
        fs::write(dir.join(i.to_string()), bytes).unwrap();
    }
    p.commit(&job).unwrap();
}

#[test]
fn second_run_skips_intact_files_without_claiming_personal_copies() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let root = instance(data);
    fs::create_dir_all(root.join("mods")).unwrap();
    let personal = root.join("mods/local.jar");
    fs::write(&personal, "same").unwrap();
    let files = [("mods/pack.jar", "pack"), ("mods/local.jar", "same")];
    install(data, 1, &files);
    assert_eq!(inventory(data).unwrap().unwrap().files.len(), 1);
    let mut next = fixture(1, &files);
    next.revision = 2.into();
    let p = plan(data, next, &job()).unwrap();
    assert!(p.missing.is_empty() && !p.changed);
    install(data, 2, &[("mods/new.jar", "new")]);
    assert!(!root.join("mods/pack.jar").exists());
    purge(data).unwrap();
    assert_eq!(fs::read(personal).unwrap(), b"same");
    assert!(!data.join(INVENTORY).exists());
}

#[test]
fn edited_orphans_and_private_files_survive_update_and_reset() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let root = instance(data);
    install(
        data,
        1,
        &[
            ("config/test.json", "config"),
            ("shaderpacks/test.zip", "shader"),
            ("mods/edited.jar", "old"),
            ("resourcepacks/test.zip", "old"),
        ],
    );
    let protected = [
        "saves/test",
        "options.txt",
        "screenshots/pic",
        "servers.dat",
        "mods/side.jar",
        "mods/edited.jar",
    ];
    for name in protected {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "new").unwrap();
    }
    assert!(plan(data, fixture(2, &[("mods/edited.jar", "old")]), &job()).is_err());
    install(data, 2, &[("mods/new.jar", "new")]);
    assert!(!root.join("resourcepacks/test.zip").exists());
    purge(data).unwrap();
    assert!(!root.join("mods/new.jar").exists());
    assert_eq!(fs::read(root.join("config/test.json")).unwrap(), b"config");
    assert_eq!(
        fs::read(root.join("shaderpacks/test.zip")).unwrap(),
        b"shader"
    );
    for name in protected {
        assert_eq!(fs::read(root.join(name)).unwrap(), b"new");
    }
}

#[test]
fn purge_removes_known_instance_only() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    install(
        data,
        1,
        &[
            ("mods/test.jar", "a"),
            ("resourcepacks/sub/test.zip", "b"),
            ("config/test.json", "x"),
            ("defaultconfigs/a", "d"),
            ("kubejs/b", "k"),
        ],
    );
    purge(data).unwrap();
    assert!(!data.join("instances").exists());
    assert!(!data.join(INVENTORY).exists());
    purge(data).unwrap();
}

#[test]
fn recover_interrupted_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let paths = [JOURNAL, INVENTORY, "other"].map(|name| {
        crate::infrastructure::store::temporary(data, name)
            .unwrap()
            .keep()
            .unwrap()
            .1
    });
    recover(data).unwrap();
    assert!(!paths[0].exists() && !paths[1].exists() && paths[2].exists());
}

#[test]
fn recover_partial_before_journal() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let stage = data.join(STAGE);
    fs::create_dir(&stage).unwrap();
    for name in ["0", "part-0aBCD1.tmp"] {
        fs::write(stage.join(name), b"x").unwrap();
    }
    recover(data).unwrap();
    assert!(!stage.exists());
    fs::create_dir(&stage).unwrap();
    let unknown = stage.join("part-user.tmp");
    fs::write(&unknown, b"x").unwrap();
    assert!(recover(data).is_err());
    assert!(unknown.exists());
    fs::remove_file(unknown).unwrap();
    let outside = data.join("outside");
    fs::write(&outside, b"x").unwrap();
    fs::hard_link(&outside, stage.join("part-ABC123.tmp")).unwrap();
    assert!(recover(data).is_err());
    assert!(outside.exists());
}

#[test]
#[cfg(windows)]
fn delete_guard_blocks_replacement() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("file");
    let other = tmp.path().join("other");
    fs::write(&path, b"x").unwrap();
    fs::write(&other, b"user").unwrap();
    let guard = crate::runtime::tree::open_plain(&path, true).unwrap();
    assert!(fs::rename(&other, &path).is_err());
    assert!(fs::write(&path, b"bad").is_err());
    drop(guard);
    fs::rename(&other, &path).unwrap();
}

#[test]
fn protect_modified_config_and_shaders() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    install(
        data,
        1,
        &[("config/test.json", "a"), ("shaderpacks/test.zip", "b")],
    );
    assert!(plan(data, fixture(2, &[("shaderpacks/test.zip", "new")]), &job()).is_err());
    let root = instance(data);
    fs::write(root.join("config/test.json"), "user").unwrap();
    purge(data).unwrap();
    assert_eq!(fs::read(root.join("config/test.json")).unwrap(), b"user");
    assert_eq!(fs::read(root.join("shaderpacks/test.zip")).unwrap(), b"b");
}

#[test]
fn invalid_stage_aborts_before_journal() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    for corrupt in ["bad", "xx", "long"] {
        let p = plan(data, fixture(1, &[("mods/file.jar", "new")]), &job()).unwrap();
        fs::write(p.stage().unwrap().join("0"), corrupt).unwrap();
        assert!(p.commit(&job()).is_err());
        for name in [JOURNAL, STAGE, INVENTORY, "instances"] {
            assert!(!data.join(name).exists());
        }
    }
}

#[test]
fn concurrent_destination_causes_rollback_after_first_promotion() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let root = instance(data);
    install(data, 1, &[("mods/one.jar", "old")]);
    let prior = fs::read(data.join(INVENTORY)).unwrap();
    let p = plan(
        data,
        fixture(2, &[("mods/one.jar", "new"), ("mods/two.jar", "two")]),
        &job(),
    )
    .unwrap();
    let stage = p.stage().unwrap();
    fs::write(stage.join("0"), "new").unwrap();
    fs::write(stage.join("1"), "two").unwrap();
    fs::write(root.join("mods/two.jar"), "personal").unwrap();
    assert!(p.commit(&job()).is_err());
    assert_eq!(fs::read(root.join("mods/one.jar")).unwrap(), b"old");
    assert_eq!(fs::read(root.join("mods/two.jar")).unwrap(), b"personal");
    assert_eq!(fs::read(data.join(INVENTORY)).unwrap(), prior);
    assert!(!data.join(JOURNAL).exists());
}

#[test]
fn interrupted_rollback_preserves_unknown_bytes_on_each_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let p = plan(data, fixture(1, &[("mods/one.jar", "new")]), &job()).unwrap();
    let part = p.stage().unwrap().join("0");
    fs::write(data.join(JOURNAL), serde_json::to_vec(&p.journal).unwrap()).unwrap();
    fs::write(&part, "personal").unwrap();
    drop(p);
    for _ in 0..2 {
        assert!(recover(data).is_err());
        assert_eq!(fs::read(&part).unwrap(), b"personal");
        assert!(data.join(JOURNAL).exists());
    }
}

#[test]
fn crash_on_either_side_of_inventory_rename() {
    for committed in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path();
        let file = instance(data).join("mods/one.jar");
        install(data, 1, &[("mods/one.jar", "old")]);
        let p = plan(data, fixture(2, &[("mods/one.jar", "new")]), &job()).unwrap();
        let stage = p.stage().unwrap();
        fs::write(data.join(JOURNAL), serde_json::to_vec(&p.journal).unwrap()).unwrap();
        fs::rename(&file, stage.join("old-0")).unwrap();
        fs::write(&file, "new").unwrap();
        if committed {
            fs::write(
                data.join(INVENTORY),
                serde_json::to_vec(&p.journal.after).unwrap(),
            )
            .unwrap();
        }
        drop(p);
        recover(data).unwrap();
        recover(data).unwrap();
        assert_eq!(
            fs::read(file).unwrap(),
            if committed { b"new" } else { b"old" }
        );
        assert!(!data.join(JOURNAL).exists() && !stage.exists());
    }
}

#[test]
fn hard_links_and_invalid_inventory_fail_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let root = instance(data);
    let external = data.join("sentinel");
    fs::write(&external, "safe").unwrap();
    fs::create_dir_all(root.join("mods")).unwrap();
    fs::hard_link(&external, root.join("mods/link.jar")).unwrap();
    assert!(plan(data, fixture(1, &[("mods/link.jar", "safe")]), &job()).is_err());
    let forged = fixture(1, &[("saves/sentinel", "safe")]);
    fs::write(data.join(INVENTORY), serde_json::to_vec(&forged).unwrap()).unwrap();
    assert!(purge(data).is_err());
    assert_eq!(fs::read(external).unwrap(), b"safe");
}

fn jar(bytes: &[u8]) -> Vec<u8> {
    use std::io::Cursor;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            "fabric.mod.json",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
    writer.write_all(bytes).unwrap();
    writer.finish().unwrap().into_inner()
}

#[test]
fn installed_mods_checks_the_handle_and_only_reports_relative_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let root = instance(data);
    let empty = serde_json::to_value(installed::list(data).unwrap()).unwrap();
    assert_eq!(empty, json!({"schemaVersion":1,"items":[]}));
    install(
        data,
        1,
        &[("mods/pack.jar", "same"), ("config/client.toml", "ok")],
    );
    let mods = root.join("mods");
    let local = jar(br#"{"name":"Local","id":"demo","version":"2","description":"X:\\Profiles\\private\\data","authors":["Ana",{"name":"Bia"}]}"#);
    fs::write(mods.join("custom.JAR"), &local).unwrap();
    fs::write(mods.join("ignored.jar.disabled"), b"x").unwrap();
    let view = serde_json::to_value(installed::list(data).unwrap()).unwrap();
    assert_eq!(view["schemaVersion"], 1);
    let items = view["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let get = |path: &str| items.iter().find(|i| i["path"] == path).unwrap();
    let official = get("mods/pack.jar");
    assert_eq!(official["kind"], "official");
    assert_eq!(official["name"], "pack");
    assert_eq!(official["verified"], true);
    assert_eq!(get("config/client.toml")["category"], "config");
    let personal = get("mods/custom.JAR");
    assert_eq!(personal["kind"], "optional");
    assert_eq!(personal["category"], "mod");
    assert_eq!(personal["name"], "Local");
    assert_eq!(personal["id"], "demo");
    assert_eq!(personal["version"], "2");
    assert_eq!(personal["description"], "");
    assert_eq!(personal["authors"], json!(["Ana", "Bia"]));
    assert_eq!(personal["sizeBytes"], local.len());
    assert_eq!(personal["verified"], false);
    assert!(!view.to_string().contains("Profiles"));
    assert!(!view
        .to_string()
        .contains(&data.to_string_lossy().replace('\\', "\\\\")));

    fs::write(mods.join("pack.jar"), "edit").unwrap();
    let changed = serde_json::to_value(installed::list(data).unwrap()).unwrap();
    assert!(changed["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["verified"] == false || m["category"] == "config"));
    assert_eq!(fs::read(mods.join("custom.JAR")).unwrap(), local);
}

#[test]
fn installed_mods_limits_forged_compressed_metadata_and_rejects_linked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let mods = instance(data).join("mods");
    fs::create_dir_all(&mods).unwrap();
    let json = format!(
        r#"{{"name":"large","description":"{}"}}"#,
        "x".repeat(1 << 20)
    );
    let mut bomb = jar(json.as_bytes());
    let central = bomb.windows(4).position(|s| s == b"PK\x01\x02").unwrap();
    bomb[central + 24..central + 28].copy_from_slice(&40u32.to_le_bytes());
    fs::write(mods.join("bomb.jar"), &bomb).unwrap();
    let end = bomb.len() - 22;
    bomb[end + 8..end + 12].fill(255);
    fs::write(mods.join("bad-directory.jar"), &bomb).unwrap();
    let external = data.join("outside");
    fs::write(&external, jar(br#"{"name":"outside"}"#)).unwrap();
    fs::hard_link(&external, mods.join("link.jar")).unwrap();
    let view = serde_json::to_value(installed::list(data).unwrap()).unwrap();
    let names: Vec<_> = view["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["bad-directory", "bomb"]);
}
