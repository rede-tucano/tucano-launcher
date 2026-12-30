use super::{error, Result};
use url::Url;

pub(super) fn validate(uri: &str) -> Result<Url> {
    let invalid = || {
        error(
            "INVALID_VERIFICATION_URI",
            "Link de verificação da Microsoft inválido.",
        )
    };
    let url = Url::parse(uri).map_err(|_| invalid())?;
    if !uri.starts_with("https://")
        || uri.len() > 2048
        || !uri.bytes().all(|c| c.is_ascii_graphic())
        || uri.contains(['@', '\\', '"'])
        || url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(
            url.host_str(),
            Some(
                "microsoft.com"
                    | "www.microsoft.com"
                    | "login.microsoftonline.com"
                    | "login.live.com"
            )
        )
    {
        return Err(invalid());
    }
    Ok(url)
}

pub(crate) fn open(uri: &str) -> Result<()> {
    launch(validate(uri)?)
}

const DISCORD: &str = "https://discord.gg/XRfkPp4RxX";
const GUIDE: &str = "https://tucanomc.gitbook.io/cobblemon";

fn community_link(uri: &str) -> Result<Url> {
    matches!(uri, DISCORD | GUIDE)
        .then(|| Url::parse(uri).ok())
        .flatten()
        .ok_or_else(|| error("invalidLink", "Link da comunidade inválido."))
}

pub(crate) fn discord() -> Result<()> {
    let uri = crate::infrastructure::discord_url()
        .map_err(|_| error("invalidInvite", "Convite inválido."))?;
    if uri != DISCORD {
        return Err(error("invalidInvite", "Convite inválido."));
    }
    launch(community_link(&uri)?)
}

pub(crate) fn gitbook() -> Result<()> {
    launch(community_link(GUIDE)?)
}

#[test]
fn exact_community_links() {
    for valid in [DISCORD, GUIDE] {
        assert!(community_link(valid).is_ok());
    }
    for bad in [
        "https://discord.gg/other",
        "https://discord.gg.evil/test",
        "https://tucanomc.gitbook.io/cobblemon?redirect=bad",
        "https://tucanomc.gitbook.io.evil/cobblemon",
        "https://tucanomc.gitbook.io/cobblemon/",
        "http://discord.gg/XRfkPp4RxX",
    ] {
        assert!(community_link(bad).is_err());
    }
}

fn launch(url: Url) -> Result<()> {
    #[cfg(windows)]
    {
        use std::ptr::null;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let verb = windows_sys::core::w!("open");
        let target: Vec<u16> = url.as_str().encode_utf16().chain([0]).collect();
        // SAFETY: both UTF-16 strings are NUL-terminated and live through the call.
        // No HWND, extra arguments or working directory are provided.
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb,
                target.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize > 32 {
            return Ok(());
        }
    }
    #[cfg(not(windows))]
    let _ = url;
    Err(error(
        "BROWSER_UNAVAILABLE",
        "Não foi possível abrir o navegador padrão.",
    ))
}
