use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use super::{
    pin_directory, plain,
    tree::{Entries, Tree},
};
use crate::domain::contracts::RelativePath;

pub(super) const MAX_ENTRIES: usize = 4096;
const MAX_FILE: u64 = 192 << 20;
const MAX_TOTAL: u64 = 512 << 20;
const MAX_RATIO: u64 = 256;

// O pacote Temurin é ZIP clássico. Limitar o diretório central antes de
// permitir que o leitor reserve memória, inclusive para entradas repetidas.
fn archive(mut file: File) -> Result<ZipArchive<File>> {
    let len = file.metadata()?.len();
    file.seek(SeekFrom::End(-22))?;
    let mut end = [0; 22];
    file.read_exact(&mut end)?;
    ensure!(&end[..8] == b"PK\x05\x06\0\0\0\0" && end[20..] == [0; 2]);
    let entries = u16::from_le_bytes([end[10], end[11]]) as usize;
    ensure!((1..=MAX_ENTRIES).contains(&entries) && end[8..10] == end[10..12]);
    let size = u32::from_le_bytes(end[12..16].try_into()?) as u64;
    let offset = u32::from_le_bytes(end[16..20].try_into()?) as u64;
    ensure!(size <= 4 << 20 && offset + size + 22 == len);
    file.seek(SeekFrom::Start(offset))?;
    for _ in 0..entries {
        let mut header = [0; 46];
        file.read_exact(&mut header)?;
        ensure!(&header[..4] == b"PK\x01\x02");
        // Recusar tipo Unix especial mesmo se o SO indicado pelo ZIP for DOS.
        let kind = header[41] >> 4;
        ensure!(matches!(kind, 0 | 4 | 8));
        let extra: i64 = header[28..34]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i64::from(u16::from_le_bytes(*pair)))
            .sum();
        file.seek(SeekFrom::Current(extra))?;
    }
    ensure!(file.stream_position()? == len - 22);
    let zip = ZipArchive::new(file)?;
    ensure!(zip.len() == entries);
    Ok(zip)
}

pub(super) fn relative(raw: &str) -> Result<RelativePath> {
    let path = raw.strip_suffix('/').unwrap_or(raw);
    ensure!(path.len() <= 240 && path.split('/').count() <= 24);
    // Sem aliases curtos (~), caracteres não ASCII ou normalização ambígua.
    ensure!(path.is_ascii() && !path.contains('~'));
    Ok(serde_json::from_value(path.into())?)
}

fn copy_entry(
    input: impl Read,
    mut output: impl Write,
    limit: u64,
    check: &impl Fn() -> bool,
) -> Result<(u64, [u8; 32])> {
    let mut hasher = Sha256::new();
    let mut reader = input.take(limit + 1);
    let mut buffer = [0; 64 * 1024];
    let mut bytes = 0;
    loop {
        ensure!(check(), "cancelled");
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            return Ok((bytes, hasher.finalize().into()));
        }
        bytes += n as u64;
        ensure!(bytes <= limit);
        hasher.update(&buffer[..n]);
        output.write_all(&buffer[..n])?;
    }
}

// Relê o ZIP com escrita e remoção negadas. O mesmo handle, sem
// reabertura pelo caminho, alimenta ZipArchive até o final da extração.
pub(super) fn verified(
    source: &Path,
    size: u64,
    checksum: &str,
    check: impl Fn() -> bool,
) -> Result<File> {
    let mut file = plain(source)?;
    ensure!(file.metadata()?.len() == size);
    let (bytes, hash) = copy_entry(&mut file, io::sink(), size, &check)?;
    ensure!(
        bytes == size && format!("{:x}", sha2::digest::Output::<Sha256>::from(hash)) == checksum
    );
    file.rewind()?;
    Ok(file)
}

pub(crate) fn extract_natives(
    source: File,
    destination: &Path,
    check: impl Fn() -> bool,
) -> Result<()> {
    let _guard = pin_directory(destination, false)?;
    let mut zip = archive(source)?;
    let mut remaining = 64 << 20;
    let mut found = false;
    for index in 0..zip.len() {
        ensure!(check());
        let mut entry = zip.by_index(index)?;
        ensure!(entry.name_raw() == entry.name().as_bytes() && !entry.encrypted());
        let name = relative(entry.name())?;
        let mode = entry.unix_mode().unwrap_or(0) & 0o170000;
        let dir = entry.name().ends_with('/');
        ensure!(mode == 0 || mode == if dir { 0o040000 } else { 0o100000 });
        if dir || name.as_str().starts_with("META-INF/") {
            continue;
        }
        let path = name.as_str();
        if !path.to_ascii_lowercase().ends_with(".dll") {
            continue;
        }
        ensure!(path.starts_with("windows/x64/") || !path.contains('/'));
        let leaf = path
            .rsplit('/')
            .next()
            .ok_or_else(|| anyhow::anyhow!("DLL"))?;
        let size = entry.size();
        ensure!(size > 0 && size <= remaining && size <= entry.compressed_size() * MAX_RATIO);
        let mut out = File::create_new(destination.join(leaf))?;
        let (written, _) = copy_entry(&mut entry, &mut out, size, &check)?;
        ensure!(written == size);
        out.sync_all()?;
        remaining -= written;
        found = true;
    }
    ensure!(found);
    Ok(())
}

pub(super) struct Extracted {
    pub root: PathBuf,
    entries: Entries,
}

impl Extracted {
    pub fn validate(&self, check: impl Fn() -> bool) -> Result<Tree> {
        let tree = super::tree::inspect(&self.root, check)?;
        ensure!(tree.entries == self.entries);
        Ok(tree)
    }
}

pub(super) fn extract(
    source: File,
    destination: &Path,
    check: impl Fn() -> bool,
) -> Result<Extracted> {
    let _guard = pin_directory(destination, false)?;
    let mut zip = archive(source)?;
    let mut entries = Entries::new();
    let mut root = None;
    let mut remaining = MAX_TOTAL;
    let mut seen = HashMap::new();
    for i in 0..zip.len() {
        ensure!(check(), "cancelled");
        let mut entry = zip.by_index(i)?;
        ensure!(entry.name_raw() == entry.name().as_bytes() && !entry.encrypted());
        let is_dir = entry.name().ends_with('/');
        let mode = entry.unix_mode().unwrap_or(0) & 0o170000;
        ensure!(mode == 0 || mode == if is_dir { 0o040000 } else { 0o100000 });
        let name = relative(entry.name())?;
        let parts: Vec<_> = name.as_str().split('/').collect();
        ensure!(is_dir || parts.len() >= 2);
        ensure!(*root.get_or_insert_with(|| parts[0].to_owned()) == parts[0]);
        let mut path = destination.to_path_buf();
        let mut guards = Vec::new();
        let mut relative = PathBuf::new();
        for (index, part) in parts.iter().enumerate() {
            let last = index + 1 == parts.len();
            let dir = !last || is_dir;
            path.push(part);
            if index > 0 {
                relative.push(part);
            }
            let key = path.to_string_lossy().to_ascii_lowercase();
            let stored = seen
                .entry(key)
                .or_insert_with(|| (path.clone(), dir, false));
            ensure!(stored.0 == path && stored.1 == dir && !(last && stored.2));
            stored.2 |= last;
            if dir {
                guards.push(pin_directory(&path, true)?);
                entries.insert(relative.clone(), None);
            }
        }
        let declared = entry.size();
        if is_dir {
            ensure!(declared == 0);
            continue;
        }
        let limit = remaining
            .min(MAX_FILE)
            .min(entry.compressed_size().saturating_mul(MAX_RATIO));
        ensure!(declared <= limit);
        // CREATE_NEW falha se já existir um arquivo ou ponto de nova análise.
        ensure!(matches!(path.symlink_metadata(), Err(e) if e.kind()==io::ErrorKind::NotFound));
        let mut output = File::create_new(&path)?;
        let (written, hash) = copy_entry(&mut entry, &mut output, limit, &check)?;
        ensure!(written == declared);
        entries.insert(relative, Some(hash));
        remaining -= written;
    }
    Ok(Extracted {
        root: destination.join(root.ok_or_else(|| anyhow::anyhow!("empty"))?),
        entries,
    })
}
