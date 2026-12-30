//! Origem e destino são verificados antes de cada conexão, inclusive retries.
use crate::{
    domain::contracts::PublicError,
    jobs::{error, Job},
    slp::public_sockets,
};
use reqwest::{
    header::{LOCATION, RETRY_AFTER},
    Client, Response, StatusCode, Url,
};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    time::{Duration, SystemTime},
};
use tokio::{
    io::{AsyncWrite, AsyncWriteExt},
    sync::Semaphore,
    time::{sleep, timeout},
};

type Result<T> = std::result::Result<T, PublicError>;
const API:&str="https://api.adoptium.net/v3/assets/latest/21/hotspot?architecture=x64&image_type=jre&os=windows&vendor=eclipse";
const RELEASE: &str = "/adoptium/temurin21-binaries/releases/download/";
static SLOTS: Semaphore = Semaphore::const_new(8);
fn failed() -> PublicError {
    error(
        "downloadFailed",
        "Não foi possível baixar o arquivo. Verifique a conexão e tente novamente.",
    )
}
fn integrity() -> PublicError {
    error(
        "integrityFailed",
        "O arquivo recebido não passou na verificação de integridade.",
    )
}
#[derive(Copy, Clone)]
pub(crate) enum Origin {
    AdoptiumMetadata,
    AdoptiumAsset,
    Manifest,
    TucanoCdn,
    ModrinthCdn,
    PackRelease(&'static str),
}
fn url(raw: &str) -> Result<Url> {
    let tail = raw.strip_prefix("https://").ok_or_else(failed)?;
    let (authority, rest) = tail.split_once('/').ok_or_else(failed)?;
    let path = rest.split('?').next().ok_or_else(failed)?;
    if raw.len() > 8192
        || !raw.bytes().all(|b| b.is_ascii_graphic())
        || raw.contains(['\\', '#'])
        || authority.is_empty()
        || !authority
            .trim_end_matches(":443")
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
        || path
            .split('/')
            .any(|s| s.is_empty() || matches!(s, "." | ".."))
        || path
            .replace("%2B", "+")
            .replace("%2b", "+")
            .replace("%20", " ")
            .contains('%')
    {
        return Err(failed());
    }
    let u = Url::parse(raw).map_err(|_| failed())?;
    if u.port().is_some()
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err(failed());
    }
    Ok(u)
}
fn github(u: &Url) -> bool {
    u.host_str() == Some("github.com")
        && u.query().is_none()
        && u.path()
            .strip_prefix(RELEASE)
            .is_some_and(|p| p.split('/').count() == 2 && p.ends_with(".zip"))
}
impl Origin {
    fn first(self, raw: &str) -> Result<Url> {
        let u = url(raw)?;
        let valid = match self {
            Self::AdoptiumMetadata => raw == API,
            Self::AdoptiumAsset => github(&u),
            Self::PackRelease(repo) => {
                u.host_str() == Some("github.com")
                    && u.query().is_none()
                    && u.path()
                        .strip_prefix(&format!("/{repo}/releases/download/"))
                        .is_some_and(|suffix| suffix.split('/').count() == 2)
            }
            Self::Manifest | Self::TucanoCdn => {
                let base = Url::parse(&super::cdn_base_url().map_err(|_| failed())?)
                    .map_err(|_| failed())?;
                u.origin() == base.origin() && u.path().starts_with(base.path())
            }
            Self::ModrinthCdn => {
                u.host_str() == Some("cdn.modrinth.com") && u.path().starts_with("/data/")
            }
        };
        valid.then_some(u).ok_or_else(failed)
    }
    fn redirect(self, from: &Url, raw: &str) -> Result<Url> {
        let next = url(raw)?;
        if matches!(self, Self::AdoptiumAsset | Self::PackRelease(_))
            && self.first(from.as_str()).is_ok()
            && matches!(
                next.host_str(),
                Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
            )
        {
            Ok(next)
        } else {
            Err(failed())
        }
    }
}

async fn pinned_client(url: &Url, idle: usize) -> Result<Client> {
    let host = url.host_str().ok_or_else(failed)?;
    let ips = tokio::net::lookup_host((host, 443))
        .await
        .map_err(|_| failed())?;
    let pinned = public_sockets(ips.map(|s| s.ip()), 443).map_err(|_| failed())?;
    // Um cliente por resolução impede reuso de sockets de outra política ou IP.
    Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, &pinned)
        .pool_max_idle_per_host(idle)
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(150))
        .build()
        .map_err(|_| failed())
}
async fn request(url: &Url) -> Result<Response> {
    let client = pinned_client(url, 0).await?;
    client.get(url.clone()).send().await.map_err(|_| failed())
}

// Endereços construídos aqui, sem aceitar URL ou caminho da WebView.
pub(crate) enum Avatar<'a> {
    Profile(&'a str),
    Head(uuid::Uuid),
}
impl Avatar<'_> {
    fn endpoint(self) -> Result<Url> {
        match self {
            Self::Profile(nick)
                if (3..=16).contains(&nick.len())
                    && nick.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
            {
                url(&format!(
                    "https://api.mojang.com/users/profiles/minecraft/{nick}"
                ))
            }
            Self::Head(id)
                if id.get_version_num() == 4 && id.get_variant() == uuid::Variant::RFC4122 =>
            {
                url(&format!("https://mc-heads.net/avatar/{id}/32"))
            }
            _ => Err(failed()),
        }
    }
    pub(crate) async fn get(self) -> Option<Response> {
        let url = self.endpoint().ok()?;
        tokio::time::timeout(Duration::from_secs(6), async {
            pinned_client(&url, 0)
                .await
                .ok()?
                .get(url)
                .timeout(Duration::from_secs(5))
                .send()
                .await
                .ok()
        })
        .await
        .ok()?
    }
}
#[test]
fn avatar_routes_are_closed() {
    for bad in [
        "ab",
        "a/b",
        "nick?",
        "nick#host",
        " x ",
        "joão",
        "abcdefghijklmnopq",
    ] {
        assert!(Avatar::Profile(bad).endpoint().is_err());
    }
    assert!(Avatar::Profile("Notch").endpoint().is_ok());
    assert!(Avatar::Head(uuid::Uuid::nil()).endpoint().is_err());
}

// Cada instalação reutiliza conexões somente para objetos do mesmo CDN,
// sempre com o conjunto de IPs públicos fixado na primeira resolução.
#[derive(Default)]
pub(crate) struct GameClient {
    objects: tokio::sync::OnceCell<Client>,
}

impl GameClient {
    pub async fn fetch(
        &self,
        job: &Job,
        raw: &str,
        writer: impl AsyncWrite + Unpin,
        max: u64,
        expected: Option<(u64, &str)>,
        progress: bool,
    ) -> Result<()> {
        let u = url(raw)?;
        let host = u.host_str().ok_or_else(failed)?;
        if u.query().is_some()
            || !matches!(
                host,
                "piston-meta.mojang.com"
                    | "piston-data.mojang.com"
                    | "libraries.minecraft.net"
                    | "resources.download.minecraft.net"
                    | "meta.fabricmc.net"
                    | "maven.fabricmc.net"
            )
        {
            return Err(failed());
        }
        let work = async {
            let _permit = SLOTS.acquire().await.map_err(|_| failed())?;
            for attempt in 0..=2 {
                let res = if host == "resources.download.minecraft.net" {
                    let client = self
                        .objects
                        .get_or_try_init(|| pinned_client(&u, 8))
                        .await?;
                    client.get(u.clone()).send().await.map_err(|_| failed())?
                } else {
                    request(&u).await?
                };
                if res.status() == StatusCode::OK {
                    return stream(job, res, writer, Limits { max, expected }, progress, true)
                        .await;
                }
                let after = res.headers().get(RETRY_AFTER).and_then(|s| s.to_str().ok());
                let delay = retry(res.status(), after, attempt).ok_or_else(failed)?;
                drop(res);
                sleep(delay).await;
            }
            Err(failed())
        };
        tokio::select! {
            biased;
            _ = job.cancelled() => job.check(),
            result = timeout(Duration::from_secs(180),work) => result.map_err(|_|failed())?,
        }
    }
}
fn retry(status: StatusCode, after: Option<&str>, attempt: u32) -> Option<Duration> {
    if attempt >= 2
        || !matches!(
            status,
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
        )
    {
        return None;
    }
    let delay = after
        .and_then(|s| {
            s.parse::<u64>().ok().map(Duration::from_secs).or_else(|| {
                httpdate::parse_http_date(s)
                    .ok()
                    .map(|t| t.duration_since(SystemTime::now()).unwrap_or_default())
            })
        })
        .unwrap_or_default();
    // Nunca repetir antes de Retry-After. Devolver o controle se exceder o orçamento.
    (delay <= Duration::from_secs(5)).then(|| delay.max(Duration::from_millis(250 << attempt)))
}
fn status_error(origin: Origin, status: StatusCode) -> PublicError {
    if matches!(origin, Origin::Manifest) && status == StatusCode::NOT_FOUND {
        error("manifestUnavailable", "Pack ainda não publicado.")
    } else {
        failed()
    }
}

async fn response(origin: Origin, mut u: Url) -> Result<Response> {
    // No máximo um redirect: GitHub para o CDN de assets.
    for hop in 0..=1 {
        for attempt in 0..=2 {
            let res = request(&u).await?;
            let status = res.status();
            if status == StatusCode::OK {
                return Ok(res);
            }
            if let Some(delay) = retry(
                status,
                res.headers().get(RETRY_AFTER).and_then(|s| s.to_str().ok()),
                attempt,
            ) {
                drop(res);
                sleep(delay).await;
                continue;
            }
            if hop == 0 && matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                let to = res
                    .headers()
                    .get(LOCATION)
                    .and_then(|s| s.to_str().ok())
                    .ok_or_else(failed)?;
                u = origin.redirect(&u, to)?;
                break;
            }
            return Err(status_error(origin, status));
        }
    }
    Err(failed())
}
struct Limits<'a> {
    max: u64,
    expected: Option<(u64, &'a str)>,
}
async fn stream(
    job: &Job,
    mut res: Response,
    mut writer: impl AsyncWrite + Unpin,
    limits: Limits<'_>,
    pack: bool,
    game: bool,
) -> Result<()> {
    let expected = limits.expected.map(|(size, _)| size);
    if res
        .content_length()
        .is_some_and(|n| n > limits.max || expected.is_some_and(|e| e != n))
    {
        return Err(integrity());
    }
    let mut digest = Sha256::new();
    let mut official = sha1::Sha1::new();
    let mut done = 0u64;
    if let Some(size) = expected.filter(|_| !pack && !game) {
        job.downloading(0, size as u32)
    }
    while let Some(chunk) = res.chunk().await.map_err(|_| failed())? {
        job.check()?;
        done = done.checked_add(chunk.len() as u64).ok_or_else(integrity)?;
        if done > limits.max || expected.is_some_and(|size| done > size) {
            return Err(integrity());
        }
        if game {
            official.update(&chunk);
        } else {
            digest.update(&chunk);
        }
        writer.write_all(&chunk).await.map_err(|_| failed())?;
        if pack {
            job.pack_progress(chunk.len() as u64, 0)
        } else if let Some(size) = expected.filter(|_| !game) {
            job.downloading(done as u32, size as u32)
        }
    }
    if let Some((size, hash)) = limits.expected {
        let actual = if game {
            format!("{:x}", official.finalize())
        } else {
            format!("{:x}", digest.finalize())
        };
        if size != done || actual != hash {
            return Err(integrity());
        }
    }
    writer.flush().await.map_err(|_| failed())
}
async fn transfer(
    job: &Job,
    origin: Origin,
    raw: &str,
    writer: impl AsyncWrite + Unpin,
    limits: Limits<'_>,
) -> Result<()> {
    let u = origin.first(raw)?;
    let work = async {
        let _permit = SLOTS.acquire().await.map_err(|_| failed())?;
        let res = response(origin, u).await?;
        stream(
            job,
            res,
            writer,
            limits,
            !matches!(
                origin,
                Origin::AdoptiumAsset | Origin::AdoptiumMetadata | Origin::Manifest
            ),
            false,
        )
        .await
    };
    tokio::select! {
        biased;
        _=job.cancelled()=>job.check(),
        r=timeout(Duration::from_secs(180),work)=>r.map_err(|_|failed())?,
    }
}
// Ativar somente após confirmação de um repositório público específico (organização/repositório).
const PACK_REPOSITORY: Option<&str> = None;
fn pack_origin(raw: &str) -> Result<Origin> {
    [
        Some(Origin::TucanoCdn),
        Some(Origin::ModrinthCdn),
        PACK_REPOSITORY.map(Origin::PackRelease),
    ]
    .into_iter()
    .flatten()
    .find(|o| o.first(raw).is_ok() && !raw.contains('?'))
    .ok_or_else(|| PublicError::permanent("packOriginDenied", "Origem do arquivo não autorizada."))
}

pub(crate) fn validate_pack_url(raw: &str) -> Result<()> {
    pack_origin(raw).map(drop)
}

// Mesmas travas de DNS, HTTPS e redirecionamento do manifesto. O plugin
// verifica a assinatura e a versão antes de executar o instalador.
pub(crate) async fn updater_bytes(raw: &str, max: u64) -> Result<Vec<u8>> {
    let url = Origin::TucanoCdn.first(raw)?;
    let mut response = response(Origin::TucanoCdn, url).await?;
    if response.content_length().is_some_and(|n| n > max) {
        return Err(integrity());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| failed())? {
        if (bytes.len() + chunk.len()) as u64 > max {
            return Err(integrity());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(crate) async fn manifest(job: &Job, signature: bool) -> Result<Vec<u8>> {
    let base = super::cdn_base_url().map_err(|_| failed())?;
    let (suffix, max) = if signature {
        ("manifest.json.sig", 1024)
    } else {
        ("manifest.json", super::manifest_sig::wire::LIMIT as u64)
    };
    let mut data = Vec::new();
    transfer(
        job,
        Origin::Manifest,
        &format!("{base}{suffix}"),
        &mut data,
        Limits {
            max,
            expected: None,
        },
    )
    .await?;
    Ok(data)
}

pub(crate) async fn pack_file(
    job: &Job,
    raw: &str,
    path: &Path,
    size: u64,
    hash: &str,
) -> Result<()> {
    let origin = pack_origin(raw)?;
    staged(path, "part-", |mut file| async move {
        transfer(
            job,
            origin,
            raw,
            &mut file,
            Limits {
                max: size,
                expected: Some((size, hash)),
            },
        )
        .await?;
        file.sync_all().await.map_err(|_| failed())
    })
    .await?;
    job.pack_progress(0, 1);
    Ok(())
}

pub(crate) async fn metadata(job: &Job) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    transfer(
        job,
        Origin::AdoptiumMetadata,
        API,
        &mut data,
        Limits {
            max: 512 * 1024,
            expected: None,
        },
    )
    .await?;
    Ok(data)
}
async fn staged<F, Fut>(path: &Path, prefix: &str, write: F) -> Result<()>
where
    F: FnOnce(tokio::fs::File) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let dir = path.parent().ok_or_else(failed)?;
    let _pin = super::store::pin_directory(dir, false).map_err(|_| failed())?;
    let (file, temp) = tempfile::Builder::new()
        .prefix(prefix)
        .rand_bytes(6)
        .suffix(".tmp")
        .tempfile_in(dir)
        .map_err(|_| failed())?
        .into_parts();
    write(tokio::fs::File::from_std(file)).await?;
    temp.persist_noclobber(path).map_err(|_| failed())?;
    Ok(())
}
pub(crate) async fn download(
    job: &Job,
    raw: &str,
    path: &Path,
    size: u64,
    hash: &str,
) -> Result<()> {
    const MAX: u64 = 128 * 1024 * 1024;
    if !(1..=MAX).contains(&size) {
        return Err(integrity());
    }
    staged(path, ".tmp", |writer| {
        transfer(
            job,
            Origin::AdoptiumAsset,
            raw,
            writer,
            Limits {
                max: MAX,
                expected: Some((size, hash)),
            },
        )
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::Registry;
    const ZIP: &str =
        "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21%2B9/jre.zip";
    const CDN: &str = "https://release-assets.githubusercontent.com/assets/id?signature=abc";
    #[test]
    fn pack_policy_and_missing_manifest() {
        let gh = Origin::PackRelease("example-owner/fixture");
        let raw = "https://github.com/example-owner/fixture/releases/download/v1/a.jar";
        let first = gh.first(raw).unwrap();
        assert!(pack_origin(raw).is_err());
        for forged in [
            raw.replace("fixture", "other"),
            raw.replace("example-owner", "other"),
            raw.replace("github.com", "github.com.evil"),
        ] {
            assert!(gh.first(&forged).is_err());
            assert!(gh
                .redirect(
                    &Url::parse(&forged).unwrap(),
                    "https://objects.githubusercontent.com/a"
                )
                .is_err());
        }
        for host in [
            "objects.githubusercontent.com",
            "release-assets.githubusercontent.com",
        ] {
            let asset = format!("https://{host}/a?token=fixture");
            assert!(gh.redirect(&first, &asset).is_ok());
            assert!(pack_origin(&asset).is_err());
        }
        assert!(gh
            .redirect(&first, "https://objects.githubusercontent.com.evil/a")
            .is_err());
        assert!(pack_origin("https://cdn.modrinth.com/data/a/b%20c.jar").is_ok());
        assert!(pack_origin("https://cdn.modrinth.com/data2/a").is_err());
        assert_eq!(
            status_error(Origin::Manifest, StatusCode::NOT_FOUND).code,
            "manifestUnavailable"
        );
        assert_ne!(
            status_error(Origin::TucanoCdn, StatusCode::NOT_FOUND).code,
            "manifestUnavailable"
        );
    }
    #[test]
    fn enforce_origins_at_each_hop() {
        let policy = Origin::AdoptiumAsset;
        let start = policy.first(ZIP).unwrap();
        for bad in [
            ZIP.replace("https:", "http:"),
            ZIP.replace("github.com", "github.com:444"),
            ZIP.replace("github.com", "user@github.com"),
            ZIP.replace("github.com", "github.com.evil.org"),
            ZIP.replace("adoptium", "another"),
            ZIP.replace("temurin21", "temurin17"),
            ZIP.replace("jdk-", "../jdk-"),
            ZIP.replace("jdk-", "%2e%2e/jdk-"),
            ZIP.replace("jdk-", "jdk-\n"),
            ZIP.replace("jdk-", "jdk-\0"),
            CDN.to_owned(),
        ] {
            assert!(policy.first(&bad).is_err())
        }
        let next = policy.redirect(&start, CDN).unwrap();
        assert!(policy.redirect(&next, CDN).is_err());
        assert!(policy.redirect(&start, ZIP).is_err());
        assert!(policy
            .redirect(&start, &CDN.replace("release-assets", "objects"))
            .is_ok());
        assert!(policy
            .redirect(&start, &CDN.replace(".com", ".com.fake.org"))
            .is_err());
        assert!(Origin::AdoptiumMetadata.first(API).is_ok());
        assert!(Origin::AdoptiumMetadata
            .first(&API.replace("/21/", "/22/"))
            .is_err());
        assert!(Origin::ModrinthCdn
            .first("https://cdn.modrinth.com/data/file")
            .is_ok());
        assert!(Origin::TucanoCdn
            .first("https://cdn.modrinth.com/data/file")
            .is_err());
    }
    #[test]
    fn deny_mixed_dns_answers() {
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "::ffff:8.8.8.8",
            "::1",
            "fe80::1",
            "224.0.0.1",
            "0.0.0.0",
        ] {
            assert!(public_sockets(["8.8.8.8".parse().unwrap(), ip.parse().unwrap()], 443).is_err())
        }
    }
    #[test]
    fn retry_after_is_bounded() {
        let limited = StatusCode::TOO_MANY_REQUESTS;
        assert_eq!(retry(limited, Some("2"), 0), Some(Duration::from_secs(2)));
        assert_eq!(retry(limited, Some("300"), 1), None);
        let future = httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(60));
        assert_eq!(retry(limited, Some(&future), 0), None);
        assert_eq!(
            retry(StatusCode::SERVICE_UNAVAILABLE, None, 1),
            Some(Duration::from_millis(500))
        );
        assert!(retry(limited, None, 2).is_none());
        assert!(retry(StatusCode::FORBIDDEN, None, 0).is_none());
    }
    #[tokio::test]
    async fn stop_on_excess_before_end_of_chunked_stream() {
        use tokio::{io::AsyncReadExt, net::TcpListener};
        for expected in [None, Some((2, ""))] {
            let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = server.local_addr().unwrap();
            let task = tokio::spawn(async move {
                let (mut socket, _) = server.accept().await.unwrap();
                let mut request = [0; 1024];
                assert!(socket.read(&mut request).await.unwrap() > 0);
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n")
                    .await
                    .unwrap();
                std::future::pending::<()>().await;
            });
            let res = Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(4))
                .build()
                .unwrap()
                .get(format!("http://{addr}/"))
                .send()
                .await
                .unwrap();
            let job = Registry::default().reserve(|_| {}).unwrap();
            let mut data = vec![];
            let limits = Limits {
                max: if expected.is_some() { 10 } else { 2 },
                expected,
            };
            let err = timeout(
                Duration::from_secs(2),
                stream(&job, res, &mut data, limits, true, false),
            )
            .await
            .unwrap()
            .unwrap_err();
            task.abort();
            assert_eq!(err.code.as_str(), "integrityFailed");
            assert!(data.is_empty());
        }
    }
    #[tokio::test]
    async fn temporary_file_survives_only_verified_transfer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("zip");
        let registry = Registry::default();
        let job = registry.reserve(|_| {}).unwrap();
        let hash = format!("{:x}", Sha256::digest(b"abc"));
        for (size, digest) in [(3, "bad"), (4, hash.as_str()), (3, hash.as_str())] {
            let res = Response::from(http::Response::new(reqwest::Body::from("abc")));
            let result = staged(&path, ".tmp", |file| {
                stream(
                    &job,
                    res,
                    file,
                    Limits {
                        max: 5,
                        expected: Some((size, digest)),
                    },
                    true,
                    false,
                )
            })
            .await;
            if size == 3 && digest == hash {
                result.unwrap();
                assert_eq!(std::fs::read(&path).unwrap(), b"abc");
            } else {
                assert!(result.is_err());
                assert_eq!(dir.path().read_dir().unwrap().count(), 0);
            }
        }
        registry.cancel(job.snapshot().job_id.as_str());
        assert!(download(&job, ZIP, &dir.path().join("other"), 3, &hash)
            .await
            .is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}
