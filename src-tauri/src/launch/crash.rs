use crate::infrastructure::store::{open_profile_file, pin_directory};
use serde::Serialize;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Clone, Serialize)]
pub(crate) struct Crash {
    cause: &'static str,
    message: &'static str,
    report: String,
}
fn tail(mut file: File) -> Option<String> {
    const LIMIT: u64 = 65536;
    let start = file.metadata().ok()?.len().saturating_sub(LIMIT);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(LIMIT).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).to_ascii_lowercase())
}
fn latest(dir: &Path) -> Option<String> {
    let _pin = pin_directory(dir, false).ok()?;
    let (_, file) = dir
        .read_dir()
        .ok()?
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension()? != "txt" || !e.file_name().to_str()?.starts_with("crash-") {
                return None;
            }
            let file = open_profile_file(&path, false).ok()?;
            Some((file.metadata().ok()?.modified().ok()?, file))
        })
        .max_by_key(|v| v.0)?;
    tail(file)
}
fn log(dir: &Path) -> Option<String> {
    let _pin = pin_directory(dir, false).ok()?;
    tail(open_profile_file(&dir.join("latest.log"), false).ok()?)
}
pub(super) fn diagnose(instance: &Path, code: Option<i32>) -> Crash {
    let log = log(&instance.join("logs")).unwrap_or_default();
    let report = latest(&instance.join("crash-reports")).unwrap_or_default();
    classify(&format!("{log}\n{report}"), code)
}

// Apenas diagnóstico de catálogo e código numérico cruzam o IPC. Mesmo campos
// que parecem inofensivos podem conter credenciais, caminhos ou sequências ANSI.
fn classify(text: &str, code: Option<i32>) -> Crash {
    let has = |keys: &[&str]| keys.iter().any(|k| text.contains(k));
    let (cause, message) = if has(&[
        "outofmemory",
        "java heap space",
        "could not reserve enough space",
        "insufficient memory",
        "gc overhead limit",
    ]) {
        (
            "ram",
            "O jogo ficou sem memória. Feche outros programas ou aumente a RAM nos ajustes.",
        )
    } else if has(&[
        "glfw error",
        "opengl error",
        "failed to create window",
        "pixel format",
        "wgl:",
    ]) {
        (
            "graphics",
            "Falha ao iniciar os gráficos. Atualize o driver de vídeo e tente de novo.",
        )
    } else if has(&[
        "unsupportedclassversionerror",
        "could not create the java virtual machine",
        "fatal error has been detected by the java runtime",
        "unrecognized vm option",
    ]) {
        (
            "java",
            "Falha no Java 21. Verifique a instalação do Java gerenciado.",
        )
    } else if has(&[
        "mixinapplyerror",
        "mixintransformererror",
        "mixin apply",
        "incompatible mods",
        "modresolutionexception",
        "could not execute entrypoint",
        "mod loading",
        "invalidmixin",
    ]) {
        (
            "mod",
            "Falha ao carregar os mods. Verifique os mods locais e sincronize o pacote.",
        )
    } else {
        (
            "other",
            "O Minecraft fechou de forma inesperada. Abra os logs para investigar.",
        )
    };
    let exit = code.map_or_else(|| "indisponível".to_owned(), |n| n.to_string());
    Crash {
        cause,
        message,
        report: format!(
            "Tucano Cobblemon {} | Minecraft 1.21.1 Fabric | saída {exit}\n{message}",
            env!("CARGO_PKG_VERSION")
        ),
    }
}
#[test]
fn only_catalog_text_can_leave_the_game() {
    for (pattern, cause) in [
        ("outofmemoryerror", "ram"),
        ("glfw error", "graphics"),
        ("mixinapplyerror", "mod"),
        ("unsupportedclassversionerror", "java"),
        ("", "other"),
    ] {
        let c = classify(
            &format!(
                "{pattern} X:\\Profiles\\privado\\ --accessToken privado Bearer xxx.yyy.zzz \x1b[31m"
            ),
            Some(-1),
        );
        assert_eq!(c.cause, cause);
        assert!(
            !c.report.contains(['\\', '\x1b'])
                && !c.report.contains("privado")
                && !c.report.contains("xxx")
        );
    }
}
