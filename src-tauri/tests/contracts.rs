use std::{fs, path::Path};

use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use tucano_launcher::domain::accounts::Registry;
use tucano_launcher::domain::contracts::{Inventory, JobSnapshot, Manifest, Settings, SideMods};

fn roundtrip<T: DeserializeOwned + Serialize>(raw: &str) -> serde_json::Result<Value> {
    serde_json::to_value(serde_json::from_str::<T>(raw)?)
}

fn check_examples(folder: &str, valid: bool) -> anyhow::Result<()> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/v1/fixtures")
        .join(folder);
    let mut covered = std::collections::BTreeSet::new();
    for entry in fs::read_dir(fixtures)? {
        let path = entry?.path();
        if path.extension() != Some(std::ffi::OsStr::new("json")) {
            continue;
        }
        let raw = fs::read_to_string(&path)?;
        let expected: Value = serde_json::from_str(&raw)?;
        let filename = path.file_name().expect("nome da fixture").to_string_lossy();
        let (schema, _) = filename.split_once('.').expect("prefixo de schema");
        let result = match schema {
            "accounts" => roundtrip::<Registry>(&raw),
            "manifest" => roundtrip::<Manifest>(&raw),
            "inventory" => roundtrip::<Inventory>(&raw),
            "sidemods" => roundtrip::<SideMods>(&raw),
            "settings" => roundtrip::<Settings>(&raw),
            _ => anyhow::bail!("Fixture sem schema conhecido: {filename}"),
        };
        covered.insert(schema.to_owned());
        if valid {
            assert_eq!(result?, expected, "{filename}");
        } else {
            assert!(result.is_err(), "Fixture aceita indevidamente: {filename}");
        }
    }
    assert_eq!(covered.len(), 5, "Cobertura incompleta em {folder}");
    Ok(())
}

#[test]
fn valid_fixtures_roundtrip() -> anyhow::Result<()> {
    check_examples("valid", true)
}

#[test]
fn invalid_fixtures_fail() -> anyhow::Result<()> {
    check_examples("invalid", false)
}

#[test]
fn job_and_public_error_are_closed() -> serde_json::Result<()> {
    let job = json!({
        "jobId": "test", "seq": 1, "phase": "failed", "bytesDone": 5, "filesDone": 0,
        "error": {"code": "FAILED", "message": "Falha.", "retryable": true}
    });
    assert_eq!(roundtrip::<JobSnapshot>(&job.to_string())?, job);
    for key in ["token", "jobId", "message"] {
        let mut invalid = job.clone();
        invalid["error"][key] = Value::Null;
        assert!(serde_json::from_value::<JobSnapshot>(invalid).is_err());
    }
    for (key, value) in [
        ("phase", json!("unknown")),
        ("phase", json!({"failed":null})),
        ("error", json!(["FAILED", "Falha.", true, "job"])),
        ("bytesTotal", Value::Null),
        ("seq", json!(9_007_199_254_740_992_u64)),
        ("extra", json!(true)),
    ] {
        let mut invalid = job.clone();
        invalid[key] = value;
        assert!(serde_json::from_value::<JobSnapshot>(invalid).is_err());
    }
    Ok(())
}
