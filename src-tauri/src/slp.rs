//! Server List Ping Java. Only the embedded profile may select a server.
use std::{
    collections::HashSet,
    net::{IpAddr, Ipv6Addr, SocketAddr},
    time::Duration,
};

use hickory_resolver::{config::LookupIpStrategy, system_conf, TokioAsyncResolver};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{ipc::Request, WebviewWindow};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    sync::{OnceCell, RwLock, Semaphore},
    time::{timeout_at, Instant},
};
use uuid::{Uuid, Variant, Version};

use crate::{
    adapters::tauri::{payload, Empty},
    domain::contracts::PublicError,
};

const MAX_PACKET: usize = 128 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);
const INTERVAL: Duration = Duration::from_secs(30);
const MAX_PLAYERS: usize = 50;
const JAVA_1_21_1: usize = 767;

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Status {
    Unconfigured,
    Unavailable {
        reason: Failure,
    },
    Online {
        online: Option<u32>,
        max: Option<u32>,
        ping_ms: Option<u64>,
        players: Vec<Player>,
        sample: Sample,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Failure {
    Configuration,
    Offline,
    Timeout,
    Protocol,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Player {
    name: String,
    uuid: Option<Uuid>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Sample {
    Hidden,
    Partial,
    Complete,
}

struct Snapshot {
    status: Status,
    refresh_at: Instant,
    interval: Duration,
}

struct Monitor {
    flight: Semaphore,
    cache: RwLock<Option<Snapshot>>,
}

impl Monitor {
    const fn new() -> Self {
        Self {
            flight: Semaphore::const_new(1),
            cache: RwLock::const_new(None),
        }
    }

    async fn allowed(&self, id: Uuid) -> bool {
        matches!(&*self.cache.read().await,
            Some(Snapshot { status: Status::Online { players, .. }, refresh_at, .. })
                if *refresh_at > Instant::now() && players.iter().any(|p| p.uuid == Some(id)))
    }

    async fn refresh<F>(&self, probe: impl FnOnce(Instant) -> F) -> Status
    where
        F: std::future::Future<Output = Result<Status, Failure>>,
    {
        // Only a permit, never a data lock, spans I/O. Waiters reuse the new snapshot.
        let deadline = Instant::now() + TIMEOUT;
        let Ok(Ok(_permit)) = timeout_at(deadline, self.flight.acquire()).await else {
            return Status::Unavailable {
                reason: Failure::Timeout,
            };
        };
        let previous = match &*self.cache.read().await {
            Some(s) if s.refresh_at > Instant::now() => return s.status.clone(),
            Some(s) if matches!(s.status, Status::Unavailable { .. }) => s.interval,
            _ => Duration::ZERO,
        };
        let status = timeout_at(deadline, probe(deadline))
            .await
            .unwrap_or(Err(Failure::Timeout))
            .unwrap_or_else(|reason| Status::Unavailable { reason });
        let interval = if matches!(status, Status::Unavailable { .. }) {
            (previous * 2).clamp(INTERVAL, Duration::from_secs(300))
        } else {
            INTERVAL
        };
        *self.cache.write().await = Some(Snapshot {
            status: status.clone(),
            interval,
            refresh_at: Instant::now() + interval,
        });
        status
    }
}

static MONITOR: Monitor = Monitor::new();

pub(crate) async fn reset() {
    if let Ok(_permit) = MONITOR.flight.acquire().await {
        *MONITOR.cache.write().await = None;
    }
}

pub(crate) async fn allowed(id: Uuid) -> bool {
    MONITOR.allowed(id).await
}

#[tauri::command]
pub(crate) async fn server_status(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Status, PublicError> {
    payload::<Empty>(&window, &request)?;
    Ok(MONITOR
        .refresh(|deadline| probe(include_str!("../../config/launcher.json"), deadline))
        .await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    minecraft: String,
    server_address: Option<String>,
}

async fn probe(config: &str, deadline: Instant) -> Result<Status, Failure> {
    let profile: Profile = serde_json::from_str(config).map_err(|_| Failure::Configuration)?;
    let Some(address) = profile.server_address else {
        return Ok(Status::Unconfigured);
    };
    if profile.minecraft != "1.21.1" {
        return Err(Failure::Configuration);
    }
    let target = Target::parse(&address)?;
    let sockets = target.resolve().await?;
    // Never let connect() resolve the hostname a second time.
    let mut stream = TcpStream::connect(&sockets[..])
        .await
        .map_err(|_| Failure::Offline)?;
    exchange(&mut stream, target.host, sockets[0].port(), deadline).await
}

#[derive(Debug)]
struct Target<'a> {
    host: &'a str,
    port: Option<u16>,
}

pub(crate) fn valid_address(address: &str) -> bool {
    Target::parse(address).is_ok()
}

fn domain(name: &str) -> bool {
    let Some((_, tld)) = name.rsplit_once('.') else {
        return false;
    };
    name.len() <= 253
        && tld.starts_with(|c: char| c.is_ascii_alphabetic())
        && !matches!(
            tld.to_ascii_lowercase().as_str(),
            "localhost" | "local" | "internal" | "lan" | "arpa" | "onion"
        )
        && name.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

impl<'a> Target<'a> {
    fn parse(value: &'a str) -> Result<Self, Failure> {
        let Some((host, port)) = value.rsplit_once(':') else {
            // The SRV query itself must fit the DNS name length limit.
            if !domain(value) || value.len() + "_minecraft._tcp.".len() > 253 {
                return Err(Failure::Configuration);
            }
            return Ok(Self {
                host: value,
                port: None,
            });
        };
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0 && port.bytes().all(|b| b.is_ascii_digit()))
            .ok_or(Failure::Configuration)?;
        let host = if let Some(literal) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            literal
                .parse::<Ipv6Addr>()
                .map_err(|_| Failure::Configuration)?;
            literal
        } else if domain(host) || host.parse::<std::net::Ipv4Addr>().is_ok() {
            host
        } else {
            return Err(Failure::Configuration);
        };
        Ok(Self {
            host,
            port: Some(port),
        })
    }

    async fn resolve(&self) -> Result<Vec<SocketAddr>, Failure> {
        if let (Ok(ip), Some(port)) = (self.host.parse::<IpAddr>(), self.port) {
            return public_sockets([ip], port);
        }
        // Reuse Hickory's TTL-aware SRV/A/AAAA cache. Absolute names disable search suffixes.
        static DNS: OnceCell<TokioAsyncResolver> = OnceCell::const_new();
        let dns = DNS
            .get_or_try_init(|| async {
                let (config, mut opts) = tokio::task::spawn_blocking(system_conf::read_system_conf)
                    .await
                    .map_err(|_| Failure::Offline)?
                    .map_err(|_| Failure::Offline)?;
                opts.ip_strategy = LookupIpStrategy::Ipv4AndIpv6;
                opts.timeout = Duration::from_millis(900);
                opts.attempts = 2;
                opts.num_concurrent_reqs = 4;
                Ok::<_, Failure>(TokioAsyncResolver::tokio(config, opts))
            })
            .await?;
        let (host, port) = match self.port {
            Some(p) => (self.host.to_owned(), p),
            None => {
                let records = dns
                    .srv_lookup(format!("_minecraft._tcp.{}.", self.host))
                    .await
                    .map_err(dns_failure)?;
                select_srv(
                    records
                        .iter()
                        .map(|srv| Service {
                            host: srv.target().to_ascii(),
                            port: srv.port(),
                            priority: srv.priority(),
                            weight: srv.weight(),
                        })
                        .collect(),
                )?
            }
        };
        let ips = dns
            .lookup_ip(format!("{host}."))
            .await
            .map_err(dns_failure)?;
        public_sockets(ips.iter(), port)
    }
}

fn dns_failure(error: hickory_resolver::error::ResolveError) -> Failure {
    if matches!(
        error.kind(),
        hickory_resolver::error::ResolveErrorKind::Timeout
    ) {
        Failure::Timeout
    } else {
        Failure::Offline
    }
}

struct Service {
    host: String,
    port: u16,
    priority: u16,
    weight: u16,
}

fn select_srv(mut services: Vec<Service>) -> Result<(String, u16), Failure> {
    let priority = services
        .iter()
        .map(|s| s.priority)
        .min()
        .ok_or(Failure::Offline)?;
    services.retain(|s| s.priority == priority);
    let total: u64 = services.iter().map(|s| u64::from(s.weight)).sum();
    let mut ticket = fastrand::u64(0..total.max(1));
    let index = if total == 0 {
        fastrand::usize(..services.len())
    } else {
        services
            .iter()
            .position(|s| {
                if ticket < u64::from(s.weight) {
                    return true;
                }
                ticket -= u64::from(s.weight);
                false
            })
            .ok_or(Failure::Offline)?
    };
    let service = services.swap_remove(index);
    let host = service.host.strip_suffix('.').unwrap_or(&service.host);
    if !domain(host) || service.port == 0 {
        return Err(Failure::Offline);
    }
    Ok((host.to_owned(), service.port))
}

pub(crate) fn public_sockets(
    ips: impl IntoIterator<Item = IpAddr>,
    port: u16,
) -> Result<Vec<SocketAddr>, Failure> {
    let mut sockets = Vec::new();
    for ip in ips {
        // Refuse mixed answers too. Permit only ordinary unicast, excluding special-use prefixes.
        let public = match ip {
            IpAddr::V4(v4) => !matches!(
                v4.octets(),
                [0 | 10 | 127 | 224..=255, ..]
                    | [100, 64..=127, ..]
                    | [169, 254, ..]
                    | [172, 16..=31, ..]
                    | [192, 168, ..]
                    | [192, 0, 0 | 2, _]
                    | [192, 31, 196, _]
                    | [192, 52, 193, _]
                    | [192, 88, 99, _]
                    | [192, 175, 48, _]
                    | [198, 18..=19, ..]
                    | [198, 51, 100, _]
                    | [203, 0, 113, _]
            ),
            IpAddr::V6(v6) => {
                matches!(v6.segments()[0], 0x2000..=0x3fff)
                    && !matches!(
                        v6.segments(),
                        [0x2001, 0..=0x1ff | 0xdb8, ..]
                            | [0x2002 | 0x3ffe, ..]
                            | [0x2620, 0x4f, 0x8000, ..]
                            | [0x3fff, 0..=0xfff, ..]
                    )
            }
        };
        if !public {
            return Err(Failure::Offline);
        }
        sockets.push(SocketAddr::new(ip, port));
    }
    if sockets.is_empty() {
        return Err(Failure::Offline);
    }
    Ok(sockets)
}

fn write_varint(mut n: usize, out: &mut Vec<u8>) {
    while n >= 128 {
        out.push((n as u8) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

async fn read_len(reader: &mut (impl AsyncRead + Unpin)) -> Result<usize, Failure> {
    let mut n = 0;
    // At most three bytes can encode a canonical length <= 128 KiB.
    for shift in [0, 7, 14] {
        let b = reader.read_u8().await.map_err(|_| Failure::Protocol)?;
        n |= usize::from(b & 0x7f) << shift;
        if b < 128 {
            if b == 0 || n > MAX_PACKET {
                return Err(Failure::Protocol);
            }
            return Ok(n);
        }
    }
    Err(Failure::Protocol)
}

async fn exchange(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    host: &str,
    port: u16,
    deadline: Instant,
) -> Result<Status, Failure> {
    let mut handshake = vec![0];
    write_varint(JAVA_1_21_1, &mut handshake);
    write_varint(host.len(), &mut handshake);
    handshake.extend_from_slice(host.as_bytes());
    handshake.extend_from_slice(&port.to_be_bytes());
    handshake.push(1);
    let mut request = Vec::new();
    write_varint(handshake.len(), &mut request);
    request.extend(handshake);
    request.extend([1, 0]); // Status Request
    stream
        .write_all(&request)
        .await
        .map_err(|_| Failure::Offline)?;
    let mut frame = vec![0; read_len(stream).await?];
    stream
        .read_exact(&mut frame)
        .await
        .map_err(|_| Failure::Protocol)?;
    let mut json = frame.strip_prefix(&[0]).ok_or(Failure::Protocol)?;
    if read_len(&mut json).await? != json.len() {
        return Err(Failure::Protocol);
    }
    let mut status = parse_status(json)?;

    // A missing or invalid pong cannot provide an RTT; keep valid player data.
    let mut ping = [0; 10];
    ping[..2].copy_from_slice(&[9, 1]);
    ping[2..].copy_from_slice(&fastrand::i64(..).to_be_bytes());
    let mut pong = [0; 10];
    let start = Instant::now();
    let pong_deadline = deadline.min(start + Duration::from_secs(1));
    let matched = timeout_at(pong_deadline, async {
        stream.write_all(&ping).await.is_ok()
            && stream.read_exact(&mut pong).await.is_ok()
            && ping == pong
    })
    .await
    .unwrap_or(false);
    if matched {
        if let Status::Online { ping_ms, .. } = &mut status {
            *ping_ms = Some(start.elapsed().as_millis() as u64);
        }
    }
    Ok(status)
}

fn parse_status(json: &[u8]) -> Result<Status, Failure> {
    let data: Value = serde_json::from_slice(json).map_err(|_| Failure::Protocol)?;
    let counts = &data["players"];
    if !data.is_object()
        || !(counts.is_object()
            || (counts.is_null()
                && (data["version"].is_object() || !data["description"].is_null())))
    {
        return Err(Failure::Protocol);
    }
    let count = |key: &str| match &counts[key] {
        Value::Null => Ok(None),
        v => v
            .as_u64()
            .filter(|&n| n <= i32::MAX as u64)
            .map(|n| Some(n as u32))
            .ok_or(Failure::Protocol),
    };
    let online = count("online")?;
    let max = count("max")?;
    let entries = counts["sample"].as_array();
    let mut players = Vec::new();
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    for player in entries.into_iter().flatten() {
        if players.len() == MAX_PLAYERS || Some(players.len() as u32) == online {
            break;
        }
        let Some(name) = player["name"].as_str() else {
            continue;
        };
        if !(1..=16).contains(&name.len())
            || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || !names.insert(name.to_ascii_lowercase())
        {
            continue;
        }
        let uuid = player["id"]
            .as_str()
            .filter(|s| s.len() == 36)
            .and_then(|s| Uuid::parse_str(s).ok())
            .filter(|id| {
                id.get_version() == Some(Version::Random) && id.get_variant() == Variant::RFC4122
            });
        if uuid.is_some_and(|id| !ids.insert(id)) {
            continue;
        }
        players.push(Player {
            name: name.into(),
            uuid,
        });
    }
    let sample = if entries.is_none() || (players.is_empty() && online != Some(0)) {
        Sample::Hidden
    } else if online == Some(players.len() as u32)
        && entries.is_some_and(|list| list.len() == players.len())
    {
        Sample::Complete
    } else {
        Sample::Partial
    };
    Ok(Status::Online {
        online,
        max,
        ping_ms: None,
        players,
        sample,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "12345678-1111-4444-8111-123456789abc";

    #[tokio::test]
    #[ignore = "Requer DNS SRV e TCP do servidor oficial"]
    async fn official_slp() -> Result<(), Failure> {
        let start = Instant::now();
        let deadline = start + TIMEOUT;
        let status = timeout_at(
            deadline,
            probe(include_str!("../../config/launcher.json"), deadline),
        )
        .await
        .map_err(|_| Failure::Timeout)??;
        let Status::Online {
            ping_ms: Some(ping),
            ..
        } = status
        else {
            return Err(Failure::Protocol);
        };
        println!("SLP {ping} ms");
        Ok(())
    }

    #[tokio::test]
    async fn no_default_address_and_only_tcp_or_srv_targets() {
        assert!(matches!(
            probe(
                r#"{"minecraft":"1.21.1","serverAddress":null}"#,
                Instant::now() + TIMEOUT
            )
            .await,
            Ok(Status::Unconfigured)
        ));
        for address in [
            "https://mc.example",
            "user@mc.example:80",
            "mc.example/path",
            "mc.example:0",
            "mc.example:65536",
            "mc.example:+80",
            "mc..example",
            "localhost",
        ] {
            assert!(Target::parse(address).is_err(), "{address}");
        }
        assert_eq!(Target::parse("mc.example").unwrap().port, None);
        assert_eq!(Target::parse("mc.example:65535").unwrap().port, Some(65535));
    }

    #[test]
    fn invalid_srv_or_non_public_answer_fails_closed() {
        let service = |host: &str, port, priority| Service {
            host: host.to_owned(),
            port,
            priority,
            weight: 0,
        };
        for (host, port) in [(".", 1), ("bad.local.", 1), ("mc.example.", 0)] {
            assert!(select_srv(vec![service(host, port, 0)]).is_err());
        }
        assert_eq!(
            select_srv(vec![
                service("other.example.", 1, 5),
                service("mc.example.", 25565, 0)
            ]),
            Ok(("mc.example".to_owned(), 25565))
        );
        let public = "8.8.8.8".parse().unwrap();
        assert!(public_sockets([public], 25565).is_ok());
        for ip in [
            "127.0.0.1",
            "192.168.1.2",
            "10.0.0.1",
            "172.16.0.1",
            "100.64.1.1",
            "169.254.169.254",
            "192.0.2.1",
            "224.0.0.1",
            "::1",
            "fc00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "2001:db8::1",
        ] {
            assert!(
                public_sockets([public, ip.parse().unwrap()], 25565).is_err(),
                "{ip}"
            );
        }
    }

    #[tokio::test]
    async fn handshake_status_and_matching_pong() -> std::io::Result<()> {
        for valid in [true, false] {
            let (mut client, mut server) = tokio::io::duplex(256);
            let reply = async move {
                let mut request = [0; 20];
                server.read_exact(&mut request).await?;
                // 1.21.1 protocol 767, logical host, big-endian port 25565 and Status Request.
                assert_eq!(
                    &request,
                    b"\x11\x00\xff\x05\x0amc.example\x63\xdd\x01\x01\x00"
                );
                let data = br#"{"players":{"online":5,"max":20}}"#;
                server
                    .write_all(&[data.len() as u8 + 2, 0, data.len() as u8])
                    .await?;
                server.write_all(data).await?;
                let mut ping = [0; 10];
                server.read_exact(&mut ping).await?;
                assert_eq!(&ping[..2], &[9, 1]);
                if !valid {
                    ping[9] ^= 1;
                }
                server.write_all(&ping).await
            };
            let (status, sent) = tokio::time::timeout(Duration::from_secs(1), async {
                tokio::join!(
                    exchange(&mut client, "mc.example", 25565, Instant::now() + TIMEOUT),
                    reply
                )
            })
            .await?;
            sent?;
            assert!(
                matches!(status, Ok(Status::Online { online: Some(5), max: Some(20), ping_ms, .. }) if ping_ms.is_some() == valid)
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn silent_pong_keeps_players_within_remaining_budget() -> std::io::Result<()> {
        for budget in [Duration::from_millis(50), TIMEOUT] {
            let (mut client, mut server) = tokio::io::duplex(256);
            let data = br#"{"players":{"online":7,"max":30}}"#;
            server
                .write_all(&[data.len() as u8 + 2, 0, data.len() as u8])
                .await?;
            server.write_all(data).await?;
            // Leave the server open without ever sending the pong.
            let start = Instant::now();
            let expected = budget.min(Duration::from_secs(1));
            let status = timeout_at(
                start + expected + Duration::from_millis(500),
                exchange(&mut client, "mc.example", 25565, start + budget),
            )
            .await?;
            assert!(start.elapsed() >= expected);
            assert!(matches!(
                status,
                Ok(Status::Online {
                    online: Some(7),
                    max: Some(30),
                    ping_ms: None,
                    ..
                })
            ));
        }
        Ok(())
    }

    #[tokio::test]
    async fn rejects_large_or_malformed_frames_before_reading_body() {
        assert_eq!(read_len(&mut &[0x80, 0x80, 8][..]).await, Ok(128 * 1024));
        for mut header in [&[0x81, 0x80, 8][..], &[0x80, 0x80, 0x80, 1], &[0]] {
            assert_eq!(read_len(&mut header).await, Err(Failure::Protocol));
        }
    }

    #[test]
    fn hidden_and_truncated_samples_preserve_counts() {
        for data in [json!({"online":91}), json!({"online":91,"sample":[]})] {
            let status = parse_status(json!({"players": data}).to_string().as_bytes());
            assert!(matches!(
                status,
                Ok(Status::Online {
                    online: Some(91),
                    sample: Sample::Hidden,
                    ..
                })
            ));
        }
        let sample: Vec<_> = (0..60)
            .map(|i| json!({"name":format!("Player{i}")}))
            .collect();
        let data = json!({"players":{"online":91,"sample":sample}});
        assert!(matches!(parse_status(data.to_string().as_bytes()),
            Ok(Status::Online { online:Some(91), sample:Sample::Partial, players, .. }) if players.len() == 50));
        assert!(parse_status(br#"{"players":{"online":-1}}"#).is_err());
    }

    #[tokio::test]
    async fn avatar_permission_is_limited_to_fresh_sample_and_public_uuid() {
        let monitor = Monitor::new();
        let data = json!({"players":{"online":6,"sample":[
            {"name":"Alex","id": ID}, {"name":"alex"}, {"name":"Other","id":ID},
            {"name":"Offline","id":"12345678-1111-3444-8111-123456789abc"},
            {"name":"Invalid","id":"bad"}, {"name":"<script>"}
        ]}});
        let status = monitor
            .refresh(|_| async { parse_status(data.to_string().as_bytes()) })
            .await;
        let Status::Online { players, .. } = status else {
            panic!("expected online")
        };
        assert_eq!(players.len(), 3);
        assert!(players[1..].iter().all(|p| p.uuid.is_none()));
        let id = Uuid::parse_str(ID).unwrap();
        assert!(monitor.allowed(id).await);
        assert!(!monitor.allowed(Uuid::nil()).await);
        monitor.cache.write().await.as_mut().unwrap().refresh_at = Instant::now();
        assert!(!monitor.allowed(id).await);
    }

    #[tokio::test]
    async fn timeout_is_cached_then_backoff_doubles_after_next_failure() {
        let monitor = Monitor::new();
        assert_eq!(TIMEOUT, Duration::from_secs(5));
        let status = monitor.refresh(|_| std::future::pending()).await;
        assert_eq!(
            serde_json::to_value(status).unwrap(),
            json!({"kind":"unavailable","reason":"timeout"})
        );
        let cached = monitor
            .refresh(|_| async { panic!("unexpected probe") })
            .await;
        assert!(matches!(
            cached,
            Status::Unavailable {
                reason: Failure::Timeout
            }
        ));
        {
            let mut cache = monitor.cache.write().await;
            let snapshot = cache.as_mut().unwrap();
            assert_eq!(snapshot.interval, Duration::from_secs(30));
            snapshot.refresh_at = Instant::now();
        }
        monitor.refresh(|_| async { Err(Failure::Offline) }).await;
        assert_eq!(
            monitor.cache.read().await.as_ref().unwrap().interval,
            Duration::from_secs(60)
        );
    }
}
