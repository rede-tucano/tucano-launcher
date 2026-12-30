use serde_json::Value;
use std::{
    cell::Cell,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
};
use zip::ZipArchive;

const MAX_JSON: u64 = 128 << 10;
const MAX_DIRECTORY: u64 = 8 << 20;
// O JAR oficial do Cobblemon 1.8.4 contém 42.888 entradas, incluindo assets.
const MAX_ENTRIES: u16 = 49_152;

pub(super) struct Budget {
    jars: usize,
    directory: u64,
    decompressed: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            jars: super::MAX_JARS,
            directory: 256 << 20,
            decompressed: 32 << 20,
        }
    }
}

#[derive(Default)]
pub(super) struct Metadata {
    pub name: String,
    pub id: String,
    pub version: String,
    pub description: String,
    pub authors: Vec<String>,
}

fn text(value: &Value, max: usize) -> String {
    let s = value.as_str().unwrap_or_default().trim();
    if s.contains(['\\', '/'])
        || s.chars()
            .any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return String::new();
    }
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

fn parse(bytes: &[u8]) -> Option<Metadata> {
    let json = serde_json::from_slice::<Value>(bytes).ok()?;
    let authors = json["authors"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| text(a.get("name").unwrap_or(a), 80))
        .filter(|s| !s.is_empty())
        .take(8)
        .collect();
    Some(Metadata {
        name: text(&json["name"], 260),
        id: text(&json["id"], 128),
        version: text(&json["version"], 128),
        description: text(&json["description"], 512),
        authors,
    })
}

// Durante a indexação, o leitor ZIP pode voltar atrás procurando outro
// rodapé ao encontrar uma entrada inválida. Só expor o diretório limitado
// e seu único EOCD clássico. Liberar o corpo após carregar o índice.
struct Jar<'a> {
    reader: File,
    start: &'a Cell<u64>,
}

impl Seek for Jar<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.reader.seek(to)
    }
}

impl Read for Jar<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let gap = self
            .start
            .get()
            .saturating_sub(self.reader.stream_position()?);
        if gap > 65_536 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let skip = buf.len().min(gap as usize);
        if skip > 0 {
            self.reader.seek(SeekFrom::Current(skip as i64))?;
            buf[..skip].fill(0);
            return Ok(skip);
        }
        self.reader.read(buf)
    }
}

pub(super) fn read(mut file: File, size: u64, budget: &mut Budget) -> Option<Metadata> {
    budget.jars = budget.jars.checked_sub(1)?;
    if !(22..=512 << 20).contains(&size) {
        return None;
    }
    file.seek(SeekFrom::End(-22)).ok()?;
    let mut end = [0; 22];
    file.read_exact(&mut end).ok()?;
    let entries = u16::from_le_bytes([end[10], end[11]]);
    let len = u64::from(u32::from_le_bytes(end[12..16].try_into().ok()?));
    let offset = u64::from(u32::from_le_bytes(end[16..20].try_into().ok()?));
    if &end[..8] != b"PK\x05\x06\0\0\0\0"
        || end[20..] != [0; 2]
        || end[8..10] != end[10..12]
        || !(1..=MAX_ENTRIES).contains(&entries)
        || len > MAX_DIRECTORY
        || offset + len + 22 != size
    {
        return None;
    }
    budget.directory = budget.directory.checked_sub(len)?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut directory = vec![0; len as usize];
    file.read_exact(&mut directory).ok()?;
    if directory.windows(4).any(|w| w == b"PK\x05\x06") {
        return None;
    }
    let start = Cell::new(offset);
    let mut zip = ZipArchive::new(BufReader::new(Jar {
        reader: file,
        start: &start,
    }))
    .ok()?;
    if zip.len() != usize::from(entries) || zip.central_directory_start() != offset {
        return None;
    }
    start.set(0);
    let mut entry = zip.by_name("fabric.mod.json").ok()?;
    if !entry.is_file()
        || entry.encrypted()
        || entry.size() > MAX_JSON
        || entry.compressed_size() > MAX_JSON * 2
    {
        return None;
    }
    let mut bytes = Vec::new();
    let limit = budget.decompressed.min(MAX_JSON);
    let n = entry.by_ref().take(limit + 1).read_to_end(&mut bytes);
    budget.decompressed = budget.decompressed.saturating_sub(bytes.len() as u64);
    if n.ok()? as u64 != entry.size() || bytes.len() as u64 > limit {
        return None;
    }
    parse(&bytes)
}
