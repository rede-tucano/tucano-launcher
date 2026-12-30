use serde::{Deserialize, Deserializer, Serialize};

// Validar uma vez na entrada e conservar a representação JSON do valor primitivo.
macro_rules! checked_value {
    ($name:ident, $raw:ty, $valid:expr) => {
        #[derive(Clone, Debug, PartialEq, Serialize)]
        #[serde(transparent)]
        pub struct $name($raw);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
                let raw = <$raw>::deserialize(de)?;
                let valid = $valid;
                if valid(&raw) {
                    Ok(Self(raw))
                } else {
                    Err(serde::de::Error::custom(concat!(
                        "invalid ",
                        stringify!($name)
                    )))
                }
            }
        }
    };
}

const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
pub const PROFILE_ID: &str = "tucano-cobblemon";

checked_value!(SchemaV1, u64, |n: &u64| *n == 1);
checked_value!(UInt, u64, |n: &u64| *n <= MAX_SAFE_INTEGER);
checked_value!(ReleaseSeq, u64, |n: &u64| (1..=MAX_SAFE_INTEGER)
    .contains(n));
checked_value!(RamGiB, u64, |n: &u64| (1..=MAX_SAFE_INTEGER).contains(n));
checked_value!(ProfileId, String, |s: &str| s == PROFILE_ID);
checked_value!(Channel, String, |s: &str| {
    (1..=64).contains(&s.len())
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
});
checked_value!(Text, String, |s: &str| !s.is_empty());
checked_value!(Nickname, String, |s: &str| (3..=16).contains(&s.len())
    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
checked_value!(Sha256, String, |s: &str| s.len() == 64
    && s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
checked_value!(RelativePath, String, valid_path);
checked_value!(HttpsUrl, String, valid_url);

impl Sha256 {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl HttpsUrl {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl UInt {
    pub fn new(n: u64) -> Option<Self> {
        (n <= MAX_SAFE_INTEGER).then_some(Self(n))
    }
    pub const ZERO: Self = Self(0);
}

impl From<u32> for UInt {
    fn from(n: u32) -> Self {
        Self(n.into())
    }
}
impl From<uuid::Uuid> for Text {
    fn from(id: uuid::Uuid) -> Self {
        Self(id.to_string())
    }
}

impl From<&UInt> for u64 {
    fn from(value: &UInt) -> Self {
        value.0
    }
}

impl From<&ReleaseSeq> for u64 {
    fn from(value: &ReleaseSeq) -> Self {
        value.0
    }
}

impl From<&RamGiB> for u64 {
    fn from(value: &RamGiB) -> Self {
        value.0
    }
}

impl ProfileId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Channel {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Nickname {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Text {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl RelativePath {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// O contrato de transporte também requer validar o destino no disco.
#[test]
fn rejects_windows_aliases() {
    for name in [
        "CON.jar",
        "nuL.json",
        "PRN",
        "aux",
        "com9.bin",
        "LPT1",
        "COM¹",
        "a.",
        "b ",
        "a:b",
        "a\\b",
        "a\u{2028}",
        "a\u{2029}",
        "a\u{85}",
    ] {
        for path in [format!("mods/{name}"), format!("{name}/demo.jar")] {
            assert!(serde_json::from_value::<RelativePath>(path.into()).is_err());
        }
    }
    assert!(valid_path("mods/com10.jar"));
}

fn valid_path(path: &str) -> bool {
    !path.contains([
        '\\', ':', '<', '>', '"', '|', '?', '*', '\u{2028}', '\u{2029}',
    ]) && !path.chars().any(char::is_control)
        && path.split('/').all(|part| {
            if part.is_empty() || part.ends_with(['.', ' ']) {
                return false;
            }
            let stem = part
                .split_once('.')
                .map_or(part, |(name, _)| name)
                .trim_end_matches(' ')
                .to_ascii_uppercase();
            !matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            ) && !stem
                .strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT"))
                .is_some_and(|n| {
                    matches!(
                        n,
                        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
        })
}

fn valid_url(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("https://") else {
        return false;
    };
    !value.contains(['#', '\\'])
        && !value.contains(char::is_whitespace)
        && rest
            .split(['/', '?'])
            .next()
            .is_some_and(|host| !host.is_empty() && !host.contains('@'))
        && url::Url::parse(value).is_ok_and(|url| url.has_host())
}

// Um campo opcional pode faltar, mas null não é um valor válido.
pub fn present<'de, D, T>(de: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(de).map(Some)
}
