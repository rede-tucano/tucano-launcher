//! Java Edition salva servers.dat em NBT sem compressão, em big endian.
//! Mantemos os bytes originais (inclusive strings em UTF-8 modificado).
use crate::{domain::contracts::PublicError, infrastructure::store, jobs::error};
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;

const MAX: usize = 4 * 1024 * 1024;
struct Input<'a> {
    bytes: &'a [u8],
    pos: usize,
}
impl<'a> Input<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).context("tamanho")?;
        let v = self.bytes.get(self.pos..end).context("NBT truncado")?;
        self.pos = end;
        Ok(v)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn count(&mut self) -> Result<usize> {
        let n = i32::from_be_bytes(self.take(4)?.try_into()?) as usize;
        ensure!(n <= MAX);
        Ok(n)
    }
    fn string(&mut self) -> Result<&'a [u8]> {
        let n = u16::from_be_bytes(self.take(2)?.try_into()?);
        self.take(n.into())
    }
    fn skip(&mut self, t: u8, d: u8) -> Result<()> {
        ensure!(d <= 32);
        match t {
            1..=6 => {
                self.take([0, 1, 2, 4, 8, 4, 8][t as usize])?;
            }
            7 | 11 | 12 => {
                let n = self.count()?;
                self.take(
                    n * match t {
                        7 => 1,
                        11 => 4,
                        _ => 8,
                    },
                )?;
            }
            8 => {
                self.string()?;
            }
            9 => {
                let kind = self.byte()?;
                let n = self.count()?;
                ensure!(kind <= 12 && (kind != 0 || n == 0));
                for _ in 0..n {
                    self.skip(kind, d + 1)?;
                }
            }
            10 => loop {
                let kind = self.byte()?;
                if kind == 0 {
                    break;
                }
                self.string()?;
                self.skip(kind, d + 1)?;
            },
            _ => bail!("tag inválida"),
        }
        Ok(())
    }
    fn server(&mut self, addr: &str) -> Result<bool> {
        let mut found = false;
        loop {
            let t = self.byte()?;
            if t == 0 {
                return Ok(found);
            }
            if self.string()? == b"ip" && t == 8 {
                found = self.string()?.eq_ignore_ascii_case(addr.as_bytes());
            } else {
                self.skip(t, 1)?;
            }
        }
    }
}
fn update(bytes: &[u8], addr: &str) -> Result<Option<Vec<u8>>> {
    ensure!(crate::slp::valid_address(addr));
    let mut r = Input { bytes, pos: 0 };
    ensure!(r.byte()? == 10);
    r.string()?;
    let mut list = None;
    let mut found = false;
    loop {
        let tag = r.byte()?;
        if tag == 0 {
            break;
        }
        if r.string()? != b"servers" {
            r.skip(tag, 1)?;
            continue;
        }
        ensure!(list.is_none() && tag == 9);
        let start = r.pos;
        let kind = r.byte()?;
        let count = r.count()?;
        ensure!((kind == 10 || (kind == 0 && count == 0)) && count <= 65535);
        for _ in 0..count {
            found |= r.server(addr)?;
        }
        list = Some((start, count, r.pos));
    }
    ensure!(r.pos == bytes.len());
    if found {
        return Ok(None);
    }
    let mut out = bytes.to_vec();
    let (start, n, end) = list.unwrap_or_else(|| {
        out.pop();
        out.extend_from_slice(b"\x09\0\x07servers\x0a\0\0\0\0");
        let end = out.len();
        out.push(0);
        (end - 5, 0, end)
    });
    out[start] = 10;
    out[start + 1..start + 5].copy_from_slice(&((n + 1) as u32).to_be_bytes());
    let mut entry = b"\x08\0\x04name\0\x0bRede Tucano\x08\0\x02ip".to_vec();
    entry.extend_from_slice(&u16::try_from(addr.len())?.to_be_bytes());
    entry.extend_from_slice(addr.as_bytes());
    entry.push(0);
    out.splice(end..end, entry);
    ensure!(out.len() <= MAX);
    Ok(Some(out))
}

pub(super) fn register(dir: &Path, addr: &str) -> Result<(), PublicError> {
    let bytes = store::read(&dir.join("servers.dat"), MAX as u64)?;
    if let Some(contents) =
        update(bytes.as_deref().unwrap_or(b"\x0a\0\0\0"), addr).map_err(|_| {
            error(
                "invalidServers",
                "Não foi possível atualizar servers.dat com segurança. O arquivo foi preservado.",
            )
        })?
    {
        store::atomic(dir, "servers.dat", &contents)?;
    }
    Ok(())
}

#[test]
fn nbt_roundtrip_keeps_custom_servers_and_extra_tags() -> Result<()> {
    let empty = b"\x0a\0\0\x03\0\x04test\0\0\0\x01\0";
    let first = update(empty, "example.org")?.context("first")?;
    let both = update(&first, "tucanomc.com.br")?.context("second")?;
    assert!(update(&both, "example.org")?.is_none());
    assert!(update(&both, "TUCANOMC.COM.BR")?.is_none());
    assert!(both.starts_with(&empty[..empty.len() - 1]));
    for n in 0..both.len() {
        assert!(update(&both[..n], "a.com").is_err());
    }
    assert!(update(b"\x0a\0\0\x09\0\x07servers\x0a\xff\xff\xff\xff\0", "a.com").is_err());
    Ok(())
}
