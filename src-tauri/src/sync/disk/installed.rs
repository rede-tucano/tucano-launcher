//! Consulta local. Somente o inventário define propriedade e o hash define integridade.
mod fabric;
use super::{
    exists, failed, failure, index, inventory, matches_handle, pin_directory, plain, require,
    target, Result, JOURNAL, PROFILE_ID,
};
use serde::Serialize;
use std::{fs, path::Path};

const MAX_ITEMS: usize = 10_000;
const MAX_JARS: usize = 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstalledMods {
    schema_version: u8,
    items: Vec<Item>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    kind: &'static str,
    category: &'static str,
    path: String,
    size_bytes: u64,
    verified: bool,
    name: String,
    id: String,
    version: String,
    description: String,
    authors: Vec<String>,
}

fn item(
    path: String,
    mut file: fs::File,
    official: Option<&super::InventoryFile>,
    budget: &mut fabric::Budget,
) -> Result<Item> {
    let size_bytes = file.metadata().map_err(failed)?.len();
    require(size_bytes < 1 << 53)?;
    let verified = match official {
        Some(entry) => matches_handle(&mut file, entry, None)?,
        None => false,
    };
    let filename = path.rsplit('/').next().ok_or_else(failure)?;
    let category = match path.split_once('/').ok_or_else(failure)?.0 {
        "mods" if filename.to_ascii_lowercase().ends_with(".jar") => "mod",
        "config" | "defaultconfigs" => "config",
        "resourcepacks" => "resourcepack",
        _ => "other",
    };
    let mut name = filename;
    let mut metadata = fabric::Metadata::default();
    if category == "mod" && filename.len() > 4 {
        name = &filename[..filename.len() - 4];
        metadata = fabric::read(file, size_bytes, budget).unwrap_or_default();
    }
    Ok(Item {
        kind: if official.is_some() {
            "official"
        } else {
            "optional"
        },
        category,
        size_bytes,
        verified,
        name: if metadata.name.is_empty() {
            name.to_owned()
        } else {
            metadata.name
        },
        path,
        id: metadata.id,
        version: metadata.version,
        description: metadata.description,
        authors: metadata.authors,
    })
}

pub(crate) fn list(data: &Path) -> Result<InstalledMods> {
    let mut result = InstalledMods {
        schema_version: 1,
        items: Vec::new(),
    };
    if !exists(data)? {
        return Ok(result);
    }
    let _data = pin_directory(data, false).map_err(failed)?;
    require(!exists(&data.join(JOURNAL))?)?;
    let files = inventory(data)?.map(|inv| inv.files).unwrap_or_default();
    let mut budget = fabric::Budget::default();
    for entry in &files {
        if let Some(dest) = target(data, entry, false)? {
            if exists(&dest.path)? {
                let handle = plain(&dest.path).map_err(failed)?;
                result.items.push(item(
                    entry.path.as_str().to_owned(),
                    handle,
                    Some(entry),
                    &mut budget,
                )?);
            }
        }
    }

    // A busca pessoal só percorre filhos imediatos de mods. Os ancestrais
    // permanecem fixados até terminar a leitura do último JAR.
    let mut dir = data.to_owned();
    let mut pins = Vec::new();
    for part in ["instances", PROFILE_ID, "mods"] {
        dir.push(part);
        if !exists(&dir)? {
            return Ok(result);
        }
        pins.push(pin_directory(&dir, false).map_err(failed)?);
    }
    let official = index(&files);
    for (i, entry) in fs::read_dir(dir).map_err(failed)?.enumerate() {
        require(i < MAX_ITEMS)?;
        let entry = entry.map_err(failed)?;
        let Ok(filename) = entry.file_name().into_string() else {
            continue;
        };
        let path = format!("mods/{filename}");
        if !filename.to_ascii_lowercase().ends_with(".jar")
            || path.len() > 260
            || path.chars().any(char::is_control)
            || path.contains(['\\', ':'])
            || official.contains_key(&path.to_ascii_lowercase())
            || !entry.file_type().map_err(failed)?.is_file()
        {
            continue;
        }
        require(result.items.len() < MAX_ITEMS)?;
        if let Ok(handle) = plain(&entry.path()) {
            result.items.push(item(path, handle, None, &mut budget)?);
        }
    }
    result.items.sort_by_cached_key(|m| m.name.to_lowercase());
    Ok(result)
}
