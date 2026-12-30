use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{ensure, Context, Result};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

use super::{pin_directory, plain};

fn parse(output: &[u8]) -> Option<String> {
    let first = std::str::from_utf8(output).ok()?.lines().next()?;
    let value = first
        .strip_prefix("openjdk version \"")
        .or_else(|| first.strip_prefix("java version \""))?
        .split_once('"')?
        .0;
    valid_version(value).then(|| value.to_owned())
}

pub(super) fn valid_version(value: &str) -> bool {
    let mut numbers = value.split('.');
    value.len() <= 32
        && numbers.next() == Some("21")
        && numbers.all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

fn x64(mut file: &File) -> Result<()> {
    let mut header = [0; 64];
    file.read_exact(&mut header)?;
    ensure!(&header[..2] == b"MZ");
    let offset = u32::from_le_bytes(header[60..64].try_into()?);
    ensure!((64..=1_048_576).contains(&offset));
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut machine = [0; 6];
    file.read_exact(&mut machine)?;
    ensure!(&machine == b"PE\0\0\x64\x86");
    Ok(())
}

pub(super) async fn version(home: &Path) -> Result<String> {
    ensure!(home.is_absolute());
    let bin = home.join("bin");
    let _bin = pin_directory(&bin, false)?;
    let java_exe = bin.join("java.exe");
    let handle = plain(&java_exe)?;
    x64(&handle)?;
    let mut cmd = Command::new(&java_exe);
    cmd.args(["-version"])
        .current_dir(&bin)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    if let Some(root) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", root);
    }
    let mut child = cmd.spawn()?;
    let mut stdout = child.stdout.take().context("stdout")?.take(8193);
    let mut stderr = child.stderr.take().context("stderr")?.take(8193);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let result = timeout(Duration::from_secs(4), async {
        tokio::try_join!(
            child.wait(),
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err)
        )
    })
    .await;
    let Ok(Ok((status, _, _))) = result else {
        let _ = child.kill().await;
        anyhow::bail!("probe failed")
    };
    ensure!(status.success() && out.len() <= 8192 && err.len() <= 8192);
    parse(&err).or_else(|| parse(&out)).context("not Java 21")
}

// Consultar JAVA_HOME/PATH apenas para priorizar instalações conhecidas.
// Nunca executar um binário em uma pasta arbitrária ou em um caminho relativo.
fn candidates() -> Vec<PathBuf> {
    let program_files = Path::new(r"C:\Program Files");
    let java_home = std::env::var_os("JAVA_HOME").map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut list = Vec::new();
    for vendor in [
        "Eclipse Adoptium",
        "Java",
        "Microsoft",
        "Amazon Corretto",
        "Zulu",
    ] {
        let parent = program_files.join(vendor);
        let Ok(_vendor) = pin_directory(&parent, false) else {
            continue;
        };
        let Ok(children) = parent.read_dir() else {
            continue;
        };
        for child in children.take(128).flatten() {
            let name = child.file_name().to_string_lossy().to_ascii_lowercase();
            if (name.starts_with("jdk") || name.starts_with("jre") || name.starts_with("zulu"))
                && name.contains("21")
            {
                list.push(child.path());
            }
        }
    }
    list.sort_by_key(|home| {
        if Some(home) == java_home.as_ref() {
            0
        } else if std::env::split_paths(&path).any(|p| p == home.join("bin")) {
            1
        } else {
            2
        }
    });
    list
}

pub(super) async fn system() -> Option<String> {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return None;
    }
    let list = tokio::task::spawn_blocking(candidates).await.ok()?;
    for home in list.into_iter().take(3) {
        let Ok(_home) = pin_directory(&home, false) else {
            continue;
        };
        if let Ok(version) = version(&home).await {
            return Some(version);
        }
    }
    None
}

#[test]
fn parses_only_java_21() {
    for valid in [
        "openjdk version \"21.0.10\" 2026-01-20 LTS\r\nOpenJDK Runtime Environment",
        "java version \"21\"",
    ] {
        assert!(parse(valid.as_bytes()).is_some());
    }
    for invalid in [
        "1.8.0_404",
        "8",
        "17.0.1",
        "22",
        "210",
        "21.",
        "21/path",
        "21..9",
        "21-ea",
    ] {
        assert!(parse(format!("openjdk version \"{invalid}\"").as_bytes()).is_none());
    }
}
