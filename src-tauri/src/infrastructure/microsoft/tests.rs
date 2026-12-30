use super::*;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
};

const CODE: &str = r#"{"device_code":"private-code","user_code":"ABC-123","verification_uri":"https://microsoft.com/devicelogin","interval":1,"expires_in":60}"#;
const MS: &str = r#"{"access_token":"ms-token","refresh_token":"rotated-token"}"#;
const USER: &str = r#"{"Token":"xbl-token"}"#;
const SECURITY: &str = r#"{"Token":"xsts-token","DisplayClaims":{"xui":[{"uhs":"123"}]}}"#;
const GAME: &str = r#"{"access_token":"mc-token","expires_in":86400}"#;
const OWNED: &str = r#"{"items":[{"name":"game_minecraft"}]}"#;
const PLAYER: &str = r#"{"id":"12345678901241238123456789012345","name":"Trainer"}"#;

type Step<'a> = (&'a str, u16, &'a str);
fn chain() -> Vec<Step<'static>> {
    vec![
        (TOKEN, 200, MS),
        (XBL, 200, USER),
        (XSTS, 200, SECURITY),
        (MINECRAFT, 200, GAME),
        (ENTITLEMENTS, 200, OWNED),
        (PROFILE, 200, PLAYER),
    ]
}

async fn mock(steps: Vec<Step<'_>>) -> (Http, JoinHandle<Vec<Instant>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http = Http::local(listener.local_addr().unwrap());
    let steps: Vec<_> = steps
        .into_iter()
        .map(|(uri, status, body)| {
            (
                url::Url::parse(uri).unwrap().path().to_owned(),
                status,
                body.to_owned(),
            )
        })
        .collect();
    let task = tokio::spawn(async move {
        let mut times = Vec::new();
        for (path, status, reply) in steps {
            let (stream, _) = tokio::time::timeout(Duration::from_secs(15), listener.accept())
                .await
                .unwrap()
                .unwrap();
            times.push(Instant::now());
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let get = matches!(
                path.as_str(),
                "/entitlements/mcstore" | "/minecraft/profile"
            );
            let method = if get { "GET" } else { "POST" };
            assert!(line.starts_with(&format!("{method} {path} ")));
            let mut length = 0;
            let mut bearer = false;
            loop {
                line.clear();
                assert!(reader.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(n) = line.strip_prefix("content-length: ") {
                    length = n.trim().parse().unwrap();
                }
                bearer |= line.trim() == "authorization: Bearer mc-token";
            }
            assert_eq!(bearer, get);
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).await.unwrap();
            let payload = String::from_utf8(bytes).unwrap();
            match path.as_str() {
                "/consumers/oauth2/v2.0/devicecode" => assert_eq!(
                    payload,
                    "client_id=client&scope=XboxLive.signin+offline_access"
                ),
                "/consumers/oauth2/v2.0/token" => {
                    assert!(payload.contains("client_id=client"));
                    assert!(
                        payload.contains("device_code=private-code")
                            || payload.contains("refresh_token=previous-token")
                    );
                }
                "/user/authenticate" => assert!(payload.contains(r#""RpsTicket":"d=ms-token""#)),
                "/xsts/authorize" => assert!(payload.contains(r#""UserTokens":["xbl-token"]"#)),
                "/authentication/login_with_xbox" => {
                    assert!(payload.contains("XBL3.0 x=123;xsts-token"))
                }
                _ => assert!(get),
            }
            let msg = format!("HTTP/1.1 {status} mock\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            // O cliente pode fechar a conexão após ler o Content-Length excessivo.
            if let Err(err) = reader.get_mut().write_all(msg.as_bytes()).await {
                assert!(
                    reply.len() > 256 * 1024
                        && matches!(
                            err.kind(),
                            std::io::ErrorKind::ConnectionAborted
                                | std::io::ErrorKind::ConnectionReset
                                | std::io::ErrorKind::BrokenPipe
                        )
                );
            }
        }
        times
    });
    (http, task)
}

async fn login(steps: Vec<Step<'_>>) -> (Result<Session>, Vec<Instant>) {
    let (http, task) = mock(steps).await;
    let device = challenge(http, "client").await.unwrap();
    let result = complete("client", device).await;
    (result, task.await.unwrap())
}

#[tokio::test]
async fn pending_slowdown_then_java_session() {
    let mut steps = vec![
        (DEVICE, 200, CODE),
        (TOKEN, 400, r#"{"error":"authorization_pending"}"#),
        (TOKEN, 400, r#"{"error":"slow_down"}"#),
    ];
    steps.extend(chain());
    let (result, times) = login(steps).await;
    let session = result.unwrap();
    assert_eq!(session.nick, "Trainer");
    assert_eq!(session.access_token.as_str(), "mc-token");
    assert_eq!(session.refresh_token.as_str(), "rotated-token");
    assert!(times[1] - times[0] >= Duration::from_millis(970));
    assert!(times[2] - times[1] >= Duration::from_millis(970));
    assert!(times[3] - times[2] >= Duration::from_millis(5970));
}

#[tokio::test]
async fn device_errors_are_terminal_and_sanitized() {
    for (kind, expected) in [
        ("access_denied", "MICROSOFT_DENIED"),
        ("expired_token", "MICROSOFT_EXPIRED"),
    ] {
        let body = format!(r#"{{"error":"{kind}","error_description":"private-code ms-token"}}"#);
        let (reply, _) = login(vec![(DEVICE, 200, CODE), (TOKEN, 400, &body)]).await;
        let err = reply.err().unwrap();
        assert_eq!(err.code, expected);
        let rendered = format!(
            "{err:?} {} {}",
            err.message,
            serde_json::to_string(&err).unwrap()
        );
        assert!(!rendered.contains("private-code") && !rendered.contains("ms-token"));
    }
}

#[tokio::test]
async fn dropping_pending_login_cancels_polling_and_local_deadline_expires() {
    let (http, server) = mock(vec![(DEVICE, 200, CODE)]).await;
    let mut device = challenge(http, "client").await.unwrap();
    server.await.unwrap();
    let login = complete("client", device);
    assert!(tokio::time::timeout(Duration::from_millis(20), login)
        .await
        .is_err());
    let (http, server) = mock(vec![(DEVICE, 200, CODE)]).await;
    device = challenge(http, "client").await.unwrap();
    server.await.unwrap();
    device.deadline = Instant::now();
    assert_eq!(
        complete("client", device).await.err().unwrap().code,
        "MICROSOFT_EXPIRED"
    );
}

async fn rotate(steps: Vec<Step<'_>>) -> Result<Session> {
    let (http, server) = mock(steps).await;
    let reply = renew(&http, "client", "previous-token").await;
    server.await.unwrap();
    reply
}

#[tokio::test]
async fn refresh_rotates_and_rechecks_ownership_and_profile() {
    let renewed = rotate(chain()).await.unwrap();
    assert_eq!(renewed.refresh_token.as_str(), "rotated-token");
    for (index, status, body, code) in [
        (0, 400, r#"{"error":"invalid_grant"}"#, "MICROSOFT_REAUTH"),
        (4, 200, r#"{"items":[{"name":"other"}]}"#, "JAVA_NOT_OWNED"),
        (5, 404, "{}", "JAVA_PROFILE_MISSING"),
        (5, 200, "{}", "MICROSOFT_PROTOCOL"),
        (5, 503, "private-code", "MICROSOFT_UNAVAILABLE"),
    ] {
        let mut steps = chain();
        steps.truncate(index + 1);
        steps[index] = (steps[index].0, status, body);
        assert_eq!(rotate(steps).await.err().unwrap().code, code);
    }
}

#[tokio::test]
async fn xsts_known_errors_are_distinct() {
    for (n, expected) in [
        (2148916233u64, "XBOX_PROFILE"),
        (2148916235, "XBOX_REGION"),
        (2148916236, "XBOX_ADULT_VERIFICATION"),
        (2148916237, "XBOX_AGE_VERIFICATION"),
        (2148916238, "XBOX_FAMILY"),
    ] {
        let body = format!(r#"{{"XErr":{n},"Message":"xsts-token"}}"#);
        let err = rotate(vec![(TOKEN, 200, MS), (XBL, 200, USER), (XSTS, 401, &body)])
            .await
            .err()
            .unwrap();
        assert_eq!(err.code, expected);
        assert!(!format!("{err:?}").contains("xsts-token"));
    }
}

#[tokio::test]
async fn oversized_or_redirected_response_is_rejected() {
    for (status, text) in [(200, "a".repeat(262145)), (302, CODE.to_owned())] {
        let (http, task) = mock(vec![(DEVICE, status, &text)]).await;
        let err = challenge(http, "client").await.err().unwrap();
        assert_eq!(err.code, "MICROSOFT_PROTOCOL");
        task.await.unwrap();
    }
}

#[tokio::test]
async fn stalled_device_request_times_out_without_leaking_details() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http = Http::local(listener.local_addr().unwrap());
    let request = challenge(http, "client");
    let error = tokio::time::timeout(Duration::from_secs(5), request)
        .await
        .unwrap()
        .err()
        .unwrap();
    assert_eq!(error.code, "MICROSOFT_UNAVAILABLE");
    assert!(error.retryable);
    assert!(!format!("{error:?}").contains("127.0.0.1"));
}

#[tokio::test]
async fn challenge_cannot_echo_device_secret_in_public_fields() {
    for body in [
        CODE.replace("ABC-123", "private-code"),
        CODE.replace("devicelogin", "private-code"),
    ] {
        let (http, task) = mock(vec![(DEVICE, 200, &body)]).await;
        let error = challenge(http, "client").await.err().unwrap();
        assert_eq!(error.code, "MICROSOFT_PROTOCOL");
        assert!(!format!("{error:?}").contains("private-code"));
        task.await.unwrap();
    }
}

#[test]
fn only_exact_microsoft_https_hosts() {
    for host in [
        "microsoft.com",
        "www.microsoft.com",
        "login.microsoftonline.com",
        "login.live.com",
    ] {
        assert!(browser::validate(&format!("https://{host}/devicelogin")).is_ok());
    }
    for uri in [
        "http://microsoft.com",
        "https://microsoft.com.other.test",
        "https://fake.microsoft.com",
        "https://user:pass@microsoft.com",
        "https://@microsoft.com",
        "https://microsoft.com:8443",
        "https://microsoft.com\\@other.test",
        "https://microsoft.com/path\u{0}",
        "file:///windows",
    ] {
        assert!(browser::validate(uri).is_err());
    }
}
