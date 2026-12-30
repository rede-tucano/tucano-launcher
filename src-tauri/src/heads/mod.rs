mod disk;
use crate::{adapters::tauri::payload, domain::contracts::PublicError, memory, slp};
use crate::{infrastructure::net::Avatar, memory::HeadSource};
use reqwest::{header, StatusCode};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    num::NonZeroUsize,
    sync::LazyLock,
    time::{Duration, Instant, SystemTime},
};
use tauri::{ipc::Request, Manager, WebviewWindow};
use tokio::sync::{watch, Mutex, Semaphore};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(86400);
const SIZE: usize = 32 * 32 * 4;
const LIMIT: usize = 256 * 1024;
type Pixels = Vec<u8>;
type Cache = lru::LruCache<Uuid, (Instant, Option<Pixels>)>;
static CACHE: LazyLock<Mutex<Cache>> =
    LazyLock::new(|| Mutex::new(Cache::new(NonZeroUsize::new(128).unwrap())));
static RESET: LazyLock<watch::Sender<()>> = LazyLock::new(|| watch::channel(()).0);
static RATE: Mutex<Rate> = Mutex::const_new(Rate {
    starts: VecDeque::new(),
    pause: None,
});
static SLOTS: Semaphore = Semaphore::const_new(4);
static QUEUE: Semaphore = Semaphore::const_new(64);
static KEYS: [Semaphore; 64] = [const { Semaphore::const_new(1) }; 64];
type Profiles = lru::LruCache<String, (Instant, Option<Uuid>)>;
static PROFILES: LazyLock<Mutex<Profiles>> = LazyLock::new(|| {
    Mutex::new(Profiles::new(
        NonZeroUsize::new(128).unwrap_or(NonZeroUsize::MIN),
    ))
});

struct Rate {
    starts: VecDeque<Instant>,
    pause: Option<Instant>,
}
impl Rate {
    fn delay(&mut self, now: Instant) -> Option<Duration> {
        if let Some(deadline) = self.pause.filter(|p| *p > now) {
            return Some(deadline - now);
        }
        self.starts
            .retain(|t| now.duration_since(*t) < Duration::from_secs(1));
        if self.starts.len() >= 10 {
            return Some(self.starts[0] + Duration::from_secs(1) - now);
        }
        self.starts.push_back(now);
        None
    }
    fn throttle(&mut self, value: Option<&str>) {
        let wait = value
            .and_then(|v| {
                v.parse::<u64>().ok().map(Duration::from_secs).or_else(|| {
                    httpdate::parse_http_date(v)
                        .ok()?
                        .duration_since(SystemTime::now())
                        .ok()
                })
            })
            .unwrap_or(Duration::from_secs(60));
        let now = Instant::now();
        self.pause = self.pause.max(Some(
            now.checked_add(wait)
                .unwrap_or(now + Duration::from_secs(315360000)),
        ));
    }
}

fn decode(data: &[u8]) -> Option<Pixels> {
    if data.len() > LIMIT || !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut decoder = png::Decoder::new(data);
    decoder.set_limits(png::Limits { bytes: 1024 * 1024 });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    if reader.info().size() != (32, 32) || reader.info().animation_control.is_some() {
        return None;
    }
    let mut buf = vec![0; SIZE];
    let info = reader.next_frame(&mut buf).ok()?;
    match info.color_type {
        png::ColorType::Rgba => Some(buf),
        png::ColorType::Rgb => Some(
            buf[..info.buffer_size()]
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|c| [c[0], c[1], c[2], 255])
                .collect(),
        ),
        _ => None,
    }
}

async fn throttled(response: &reqwest::Response, rate: &Mutex<Rate>) -> bool {
    if response.status() == StatusCode::TOO_MANY_REQUESTS
        || response.status() == StatusCode::SERVICE_UNAVAILABLE
    {
        rate.lock().await.throttle(
            response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok()),
        );
        return true;
    }
    false
}

async fn consume(mut response: reqwest::Response, rate: &Mutex<Rate>) -> Option<Pixels> {
    if throttled(&response, rate).await
        || response.status() != StatusCode::OK
        || response.content_length().is_some_and(|s| s > LIMIT as u64)
        || response
            .headers()
            .get(header::CONTENT_TYPE)?
            .to_str()
            .ok()?
            .split(';')
            .next()?
            != "image/png"
    {
        return None;
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > LIMIT - data.len() {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    decode(&data)
}

async fn resolve(
    profiles: &Mutex<Profiles>,
    nick: &str,
    generation: &watch::Receiver<()>,
    get: impl AsyncFnOnce() -> Option<reqwest::Response>,
) -> Option<Uuid> {
    let key = nick.to_ascii_lowercase();
    if let Some((_, hit)) = profiles
        .lock()
        .await
        .get(&key)
        .filter(|(until, _)| *until > Instant::now())
    {
        return *hit;
    }
    let mut reply = get().await?;
    if throttled(&reply, &RATE).await {
        return None;
    }
    let (id, ttl) = match reply.status() {
        StatusCode::NO_CONTENT | StatusCode::NOT_FOUND => (None, Duration::from_secs(900)),
        StatusCode::OK => {
            #[derive(Deserialize)]
            struct Profile {
                id: String,
                name: String,
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = reply.chunk().await.ok()? {
                if chunk.len() > 4096 - bytes.len() {
                    return None;
                }
                bytes.extend_from_slice(&chunk);
            }
            let profile: Profile = serde_json::from_slice(&bytes).ok()?;
            let id = Uuid::parse_str(&profile.id).ok()?;
            if !profile.name.eq_ignore_ascii_case(nick)
                || profile.id != id.simple().to_string()
                || id.get_version_num() != 4
                || id.get_variant() != uuid::Variant::RFC4122
            {
                return None;
            }
            (Some(id), TTL)
        }
        _ => return None,
    };
    let mut cache = profiles.lock().await;
    if generation.has_changed().ok()? {
        return None;
    }
    cache.put(key, (Instant::now() + ttl, id));
    id
}

async fn authorized(app: &tauri::AppHandle, id: Uuid) -> Option<HeadSource> {
    memory::authorized(app, id, slp::allowed(id).await).await
}

pub(crate) fn startup(app: &tauri::AppHandle) {
    use crate::infrastructure::store::Paths;
    let root = app.path().app_cache_dir();
    let paths = Paths::app(app);
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(root) = root else {
            return;
        };
        if !disk::present(&root) {
            return;
        }
        let enabled = paths.and_then(|p| p.with(|store| Ok(store.settings.heads_enabled)));
        let _guard = CACHE.blocking_lock();
        if disk::purge(&root, matches!(enabled, Ok(false))).is_err() {
            eprintln!("Não foi possível remover avatares antigos.");
        }
    });
}

pub(crate) async fn clear(app: &tauri::AppHandle) -> Result<(), PublicError> {
    clear_cache(app.path().app_cache_dir().ok()).await
}

async fn clear_cache(root: Option<std::path::PathBuf>) -> Result<(), PublicError> {
    let failure = || PublicError {
        code: "cacheUnavailable".into(),
        message: "Não foi possível limpar todo o cache de avatares. Tente novamente.".into(),
        retryable: true,
        job_id: None,
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mut cache = CACHE.blocking_lock();
        RESET.send_replace(());
        cache.clear();
        PROFILES.blocking_lock().clear();
        disk::purge(&root.ok_or_else(failure)?, true).map_err(|_| failure())
    })
    .await
    .map_err(|_| failure())?
}

// Confere a geração já sob a mesma trava da limpeza. Um spawn_blocking iniciado
// antes da revogação pode continuar vivo mesmo após o cancelamento do seu Future.
fn current(generation: &watch::Receiver<()>) -> Option<tokio::sync::MutexGuard<'static, Cache>> {
    let cache = CACHE.blocking_lock();
    (!generation.has_changed().ok()?).then_some(cache)
}

async fn lookup(app: &tauri::AppHandle, id: Uuid) -> Option<Pixels> {
    let mut cancelled = RESET.subscribe();
    let generation = cancelled.clone();
    tokio::select! {
        biased;
        _ = cancelled.changed() => None,
        result = fetch(app, id, generation) => result,
    }
}

async fn permit(app: &tauri::AppHandle, id: Uuid, generation: &watch::Receiver<()>) -> Option<()> {
    loop {
        authorized(app, id).await?;
        let delay = RATE.lock().await.delay(Instant::now());
        match delay {
            Some(wait) if wait > Duration::from_secs(1) => return None,
            Some(wait) => tokio::time::sleep(wait).await,
            None => break,
        }
    }
    if generation.has_changed().ok()? {
        return None;
    }
    Some(())
}

async fn fetch(
    app: &tauri::AppHandle,
    id: Uuid,
    generation: watch::Receiver<()>,
) -> Option<Pixels> {
    let _queue = QUEUE.try_acquire().ok()?;
    let _key = KEYS[fasthash(id)].acquire().await.ok()?;
    let source = id;
    // O UUID v3 identifica apenas a conta local. Só o nick do registro ativo
    // pode sair para a Mojang e só um UUID v4 chega ao provedor de imagens.
    let id = match authorized(app, source).await? {
        HeadSource::Official => source,
        HeadSource::Offline(nick) => {
            resolve(&PROFILES, nick.as_str(), &generation, async || {
                let _slot = SLOTS.acquire().await.ok()?;
                permit(app, source, &generation).await?;
                Avatar::Profile(nick.as_str()).get().await
            })
            .await?
        }
    };
    let root = app.path().app_cache_dir().ok()?;
    let dir = root.clone();
    let reader = generation.clone();
    if let Some(hit) = tokio::task::spawn_blocking(move || {
        let mut cache = current(&reader)?;
        if let Some((_, pixels)) = cache
            .get(&id)
            .filter(|(expires, _)| *expires > Instant::now())
        {
            return Some(pixels.clone());
        }
        let (pixels, left) = disk::read(&dir, id)?;
        cache.put(id, (Instant::now() + left, Some(pixels.clone())));
        Some(Some(pixels))
    })
    .await
    .ok()?
    {
        return hit;
    }
    let _slot = SLOTS.acquire().await.ok()?;
    permit(app, source, &generation).await?;
    let pixels = match Avatar::Head(id).get().await {
        Some(response) => consume(response, &RATE).await,
        None => None,
    };
    authorized(app, source).await?;
    tokio::task::spawn_blocking(move || {
        let mut cache = current(&generation)?;
        let ttl = if let Some(data) = &pixels {
            if disk::save(&root, id, data).is_err() {
                eprintln!("Não foi possível persistir o avatar.");
            }
            TTL
        } else {
            Duration::from_secs(300)
        };
        cache.put(id, (Instant::now() + ttl, pixels.clone()));
        pixels
    })
    .await
    .ok()?
}
// Serializa repetições do mesmo UUID sem criar uma tabela ilimitada de locks.
fn fasthash(id: Uuid) -> usize {
    usize::from(id.as_bytes()[0]) % KEYS.len()
}

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Head {
    uuid: String,
}
#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Envelope {
    request: Head,
}
crate::strict::json_objects!(Head, Envelope);

#[tauri::command]
pub(crate) async fn player_head(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Option<Pixels>, PublicError> {
    let raw = payload::<Envelope>(&window, &request)?.request.uuid;
    let Ok(id) = Uuid::parse_str(&raw) else {
        return Ok(None);
    };
    if !matches!(id.get_version_num(), 3 | 4)
        || id.get_variant() != uuid::Variant::RFC4122
        || id.to_string() != raw
    {
        return Ok(None);
    }
    Ok(lookup(window.app_handle(), id).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn clear_cache_resets_memory_disk_and_invalidates_live_requests() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let id = Uuid::new_v4();
        let generation = RESET.subscribe();
        let pixels = vec![5; SIZE];
        disk::save(temp.path(), id, &pixels)?;
        CACHE
            .lock()
            .await
            .put(id, (Instant::now() + TTL, Some(pixels)));
        for _ in 0..2 {
            assert!(clear_cache(Some(temp.path().to_owned())).await.is_ok());
            assert!(CACHE.lock().await.is_empty());
            assert!(!temp
                .path()
                .join("heads-v1")
                .join(id.to_string())
                .try_exists()?);
        }
        tokio::task::spawn_blocking(move || {
            assert!(current(&generation).is_none());
            assert!(current(&RESET.subscribe()).is_some());
        })
        .await?;
        Ok(())
    }

    #[tokio::test]
    async fn profile_lookup_caches_success_and_absence() -> anyhow::Result<()> {
        let id = Uuid::new_v4();
        for (status, expected) in [(200, Some(id)), (204, None), (404, None)] {
            let cache = Mutex::new(Profiles::new(NonZeroUsize::MIN));
            let generation = watch::channel(()).0;
            let body = serde_json::to_vec(
                &serde_json::json!({"id":id.simple().to_string(),"name":"Steve"}),
            )?;
            let mock = http::Response::builder().status(status).body(body)?;
            assert_eq!(
                resolve(&cache, "Steve", &generation.subscribe(), async || Some(
                    mock.into()
                ))
                .await,
                expected
            );
            assert_eq!(
                resolve(&cache, "steve", &generation.subscribe(), async || panic!(
                    "cache miss"
                ))
                .await,
                expected
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn missing_and_rate_limit() {
        let rate = Mutex::new(Rate {
            starts: VecDeque::new(),
            pause: None,
        });
        let now = Instant::now();
        for _ in 0..10 {
            assert!(rate.lock().await.delay(now).is_none())
        }
        assert_eq!(rate.lock().await.delay(now), Some(Duration::from_secs(1)));
        for status in [404, 429] {
            let mock = http::Response::builder()
                .status(status)
                .header("retry-after", "120")
                .body(Vec::<u8>::new())
                .unwrap();
            assert!(consume(mock.into(), &rate).await.is_none());
        }
        assert!(rate.lock().await.delay(Instant::now()).unwrap().as_secs() >= 119);
    }
    #[test]
    fn image_bounds() {
        assert!(decode(&[0; 12]).is_none());
        assert!(decode(&vec![0; LIMIT + 1]).is_none());
        for width in [32, 33] {
            let mut bytes = Vec::new();
            let mut enc = png::Encoder::new(&mut bytes, width, 32);
            enc.set_color(png::ColorType::Rgba);
            enc.write_header()
                .unwrap()
                .write_image_data(&vec![1; width as usize * 128])
                .unwrap();
            assert_eq!(decode(&bytes).is_some(), width == 32);
        }
    }
}
