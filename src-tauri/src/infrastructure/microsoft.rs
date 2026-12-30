//! Microsoft public client. Only the Rust login coordinator owns a Device or Session.
mod browser;
#[cfg(test)]
mod tests;
mod transport;

use crate::domain::contracts::{Nickname, PublicError};
pub(crate) use browser::{discord, gitbook, open};
use reqwest::StatusCode;
use serde::{Deserialize, Deserializer, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::{sleep, timeout_at, Instant};
use transport::Http;
use uuid::Uuid;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, PublicError>;
type Secret = Zeroizing<String>;
const SCOPE: &str = "XboxLive.signin offline_access";
const DEVICE: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const TOKEN: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const XBL: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MINECRAFT: &str = "https://api.minecraftservices.com/authentication/login_with_xbox";
const ENTITLEMENTS: &str = "https://api.minecraftservices.com/entitlements/mcstore";
const PROFILE: &str = "https://api.minecraftservices.com/minecraft/profile";

pub(crate) struct Device {
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
    device_code: Secret,
    deadline: Instant,
    http: Http,
}

pub(crate) struct Session {
    pub uuid: Uuid,
    pub nick: String,
    pub access_token: Secret,
    pub refresh_token: Secret,
    pub expires_at: u64,
}

fn error(code: &'static str, message: &'static str) -> PublicError {
    PublicError {
        code: code.into(),
        message: message.into(),
        retryable: false,
        job_id: None,
    }
}

fn protocol() -> PublicError {
    error(
        "MICROSOFT_PROTOCOL",
        "Resposta inválida do serviço de autenticação. Tente de novo.",
    )
}

fn unavailable() -> PublicError {
    PublicError {
        retryable: true,
        ..error(
            "MICROSOFT_UNAVAILABLE",
            "Não foi possível conectar ao serviço de autenticação. Tente novamente.",
        )
    }
}

fn reauth() -> PublicError {
    error(
        "MICROSOFT_REAUTH",
        "Sessão inválida. Entre novamente com a Microsoft.",
    )
}

fn expired() -> PublicError {
    error(
        "MICROSOFT_EXPIRED",
        "O código expirou. Inicie uma nova entrada.",
    )
}

fn xbox_error(code: u64) -> PublicError {
    match code {
        2148916233 => error("XBOX_PROFILE", "Crie um perfil no Xbox e entre novamente."),
        2148916235 => error(
            "XBOX_REGION",
            "O Xbox Live não está disponível na região desta conta.",
        ),
        2148916236 => error(
            "XBOX_ADULT_VERIFICATION",
            "Confirme a maioridade no site do Xbox para continuar.",
        ),
        2148916237 => error(
            "XBOX_AGE_VERIFICATION",
            "Conclua a verificação de idade solicitada pelo Xbox.",
        ),
        2148916238 => error(
            "XBOX_FAMILY",
            "Peça ao responsável para adicionar esta conta a um grupo familiar Microsoft.",
        ),
        _ => error(
            "XBOX_DENIED",
            "O Xbox recusou o acesso. Confira as permissões da conta.",
        ),
    }
}

fn secret<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Secret, D::Error> {
    let token = Zeroizing::new(String::deserialize(d)?);
    if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(serde::de::Error::custom("invalid credential"));
    }
    Ok(token)
}

#[derive(Deserialize)]
struct Challenge {
    #[serde(deserialize_with = "secret")]
    device_code: Secret,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: Option<u64>,
}

#[derive(Deserialize)]
struct OAuth {
    #[serde(deserialize_with = "secret")]
    access_token: Secret,
    #[serde(deserialize_with = "secret")]
    refresh_token: Secret,
}

#[derive(Deserialize)]
struct Failure {
    error: String,
}

#[derive(Deserialize)]
struct XboxFailure {
    #[serde(rename = "XErr")]
    code: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct XboxRequest<T> {
    properties: T,
    relying_party: &'static str,
    token_type: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct XboxProperties<'a> {
    auth_method: &'static str,
    site_name: &'static str,
    rps_ticket: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct XstsProperties<'a> {
    sandbox_id: &'static str,
    user_tokens: [&'a str; 1],
}

#[derive(Deserialize)]
struct Xbox {
    #[serde(rename = "Token", deserialize_with = "secret")]
    token: Secret,
}

#[derive(Deserialize)]
struct Xsts {
    #[serde(rename = "Token", deserialize_with = "secret")]
    token: Secret,
    #[serde(rename = "DisplayClaims")]
    claims: Claims,
}

#[derive(Deserialize)]
struct Claims {
    xui: Vec<Xui>,
}

#[derive(Deserialize)]
struct Xui {
    #[serde(deserialize_with = "secret")]
    uhs: Secret,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Identity<'a> {
    identity_token: &'a str,
}

#[derive(Deserialize)]
struct Minecraft {
    #[serde(deserialize_with = "secret")]
    access_token: Secret,
    expires_in: u64,
}

#[derive(Deserialize)]
struct Entitlements {
    items: Vec<Entitlement>,
}
#[derive(Deserialize)]
struct Entitlement {
    name: String,
}
#[derive(Deserialize)]
struct Profile {
    id: Uuid,
    name: Nickname,
}

pub(crate) async fn start(client_id: &str) -> Result<Device> {
    challenge(Http::new()?, client_id).await
}

async fn challenge(http: Http, client_id: &str) -> Result<Device> {
    let response = http
        .form(DEVICE, &[("client_id", client_id), ("scope", SCOPE)])
        .await?;
    let data: Challenge = response.success()?;
    let interval = data.interval.unwrap_or(5);
    if !(1..=3600).contains(&data.expires_in)
        || !(1..=data.expires_in).contains(&interval)
        || !(4..=32).contains(&data.user_code.len())
        || !data
            .user_code
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        || data.user_code.contains(data.device_code.as_str())
        || data.verification_uri.contains(data.device_code.as_str())
    {
        return Err(protocol());
    }
    Ok(Device {
        user_code: data.user_code,
        verification_uri: browser::validate(&data.verification_uri)?.into(),
        expires_in: data.expires_in,
        deadline: Instant::now() + Duration::from_secs(data.expires_in),
        interval,
        device_code: data.device_code,
        http,
    })
}

async fn poll(client_id: &str, device: &Device) -> Result<OAuth> {
    let mut interval = device.interval;
    loop {
        sleep(Duration::from_secs(interval)).await;
        if Instant::now() >= device.deadline {
            return Err(expired());
        }
        let reply = device
            .http
            .form(
                TOKEN,
                &[
                    ("client_id", client_id),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("device_code", &device.device_code),
                ],
            )
            .await?;
        if reply.status.is_success() {
            return reply.decode();
        }
        match reply.decode::<Failure>()?.error.as_str() {
            "authorization_pending" => (),
            "slow_down" => interval += 5,
            "expired_token" | "code_expired" => return Err(expired()),
            "authorization_declined" | "access_denied" => {
                return Err(error(
                    "MICROSOFT_DENIED",
                    "A entrada com a Microsoft foi recusada.",
                ))
            }
            "invalid_grant" | "bad_verification_code" => return Err(reauth()),
            _ => return Err(protocol()),
        }
    }
}

pub(crate) async fn complete(client_id: &str, device: Device) -> Result<Session> {
    // Dropping this future also cancels every outstanding sleep or request.
    let oauth = timeout_at(device.deadline, poll(client_id, &device))
        .await
        .map_err(|_| expired())??;
    exchange(&device.http, oauth).await
}

pub(crate) async fn refresh(client_id: &str, refresh_token: &str) -> Result<Session> {
    renew(&Http::new()?, client_id, refresh_token).await
}

async fn renew(http: &Http, client_id: &str, refresh_token: &str) -> Result<Session> {
    let reply = http
        .form(
            TOKEN,
            &[
                ("client_id", client_id),
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
                ("scope", SCOPE),
            ],
        )
        .await?;
    if !reply.status.is_success() && reply.decode::<Failure>()?.error == "invalid_grant" {
        return Err(reauth());
    }
    exchange(http, reply.success()?).await
}

async fn xbox<T: Serialize, R: serde::de::DeserializeOwned>(
    http: &Http,
    endpoint: &str,
    body: T,
) -> Result<R> {
    let reply = http.json(endpoint, &body).await?;
    if !reply.status.is_success() {
        if let Ok(failure) = reply.decode::<XboxFailure>() {
            return Err(xbox_error(failure.code));
        }
    }
    reply.success()
}

async fn exchange(http: &Http, oauth: OAuth) -> Result<Session> {
    let ticket = Zeroizing::new(format!("d={}", oauth.access_token.as_str()));
    let xbl: Xbox = xbox(
        http,
        XBL,
        XboxRequest {
            properties: XboxProperties {
                auth_method: "RPS",
                site_name: "user.auth.xboxlive.com",
                rps_ticket: &ticket,
            },
            relying_party: "http://auth.xboxlive.com",
            token_type: "JWT",
        },
    )
    .await?;
    let xsts: Xsts = xbox(
        http,
        XSTS,
        XboxRequest {
            properties: XstsProperties {
                sandbox_id: "RETAIL",
                user_tokens: [&xbl.token],
            },
            relying_party: "rp://api.minecraftservices.com/",
            token_type: "JWT",
        },
    )
    .await?;
    let uhs = &xsts.claims.xui.first().ok_or_else(protocol)?.uhs;
    if !uhs.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err(protocol());
    }
    let identity = Zeroizing::new(format!("XBL3.0 x={};{}", uhs.as_str(), xsts.token.as_str()));
    let issued_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| protocol())?
        .as_secs();
    let game: Minecraft = http
        .json(
            MINECRAFT,
            &Identity {
                identity_token: &identity,
            },
        )
        .await?
        .success()?;
    if !(1..=604800).contains(&game.expires_in) {
        return Err(protocol());
    }
    let licenses: Entitlements = http
        .get(ENTITLEMENTS, &game.access_token)
        .await?
        .success()?;
    if !licenses
        .items
        .iter()
        .any(|item| matches!(item.name.as_str(), "game_minecraft" | "product_minecraft"))
    {
        return Err(error(
            "JAVA_NOT_OWNED",
            "Esta conta não possui uma licença ativa de Minecraft Java.",
        ));
    }
    let profile = http.get(PROFILE, &game.access_token).await?;
    if profile.status == StatusCode::NOT_FOUND {
        return Err(error(
            "JAVA_PROFILE_MISSING",
            "Crie seu perfil Java no launcher oficial do Minecraft e entre novamente.",
        ));
    }
    let profile: Profile = profile.success()?;
    if profile.id.get_variant() != uuid::Variant::RFC4122 {
        return Err(protocol());
    }
    Ok(Session {
        uuid: profile.id,
        nick: profile.name.as_str().to_owned(),
        access_token: game.access_token,
        refresh_token: oauth.refresh_token,
        expires_at: issued_at + game.expires_in,
    })
}
