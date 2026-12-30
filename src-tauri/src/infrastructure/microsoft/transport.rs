use super::{protocol, reauth, unavailable, Result};
use bytes::Bytes;
use reqwest::{header, redirect::Policy, Client, RequestBuilder, StatusCode};
use serde::{de::DeserializeOwned, Serialize};
use std::time::Duration;
use zeroize::{Zeroize, Zeroizing};

const LIMIT: usize = 256 * 1024;

pub(super) struct Http {
    client: Client,
    #[cfg(test)]
    pub(super) mock: Option<String>,
}

pub(super) struct Reply {
    pub status: StatusCode,
    body: Zeroizing<Vec<u8>>,
}

impl Reply {
    pub fn decode<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(&self.body).map_err(|_| protocol())
    }

    pub fn success<T: DeserializeOwned>(&self) -> Result<T> {
        match self.status {
            StatusCode::OK => self.decode(),
            StatusCode::UNAUTHORIZED => Err(reauth()),
            _ => Err(protocol()),
        }
    }
}

impl Http {
    pub fn new() -> Result<Self> {
        Ok(Self {
            client: Client::builder()
                .no_proxy()
                .https_only(true)
                .redirect(Policy::none())
                .timeout(Duration::from_secs(15))
                .build()
                .map_err(|_| unavailable())?,
            #[cfg(test)]
            mock: None,
        })
    }

    #[cfg(test)]
    pub(super) fn local(addr: std::net::SocketAddr) -> Self {
        assert!(addr.ip().is_loopback());
        Self {
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap(),
            mock: Some(format!("http://{addr}")),
        }
    }

    fn endpoint(&self, uri: &str) -> String {
        #[cfg(test)]
        if let Some(mock) = &self.mock {
            return format!("{mock}{}", url::Url::parse(uri).unwrap().path());
        }
        uri.to_owned()
    }

    pub async fn get(&self, uri: &str, bearer: &str) -> Result<Reply> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(7 + bearer.len()));
        bytes.extend_from_slice(b"Bearer ");
        bytes.extend_from_slice(bearer.as_bytes());
        let mut value = header::HeaderValue::from_maybe_shared(Bytes::from_owner(bytes))
            .map_err(|_| protocol())?;
        value.set_sensitive(true);
        send(
            self.client
                .get(self.endpoint(uri))
                .header(header::AUTHORIZATION, value),
        )
        .await
    }

    pub async fn form(&self, uri: &str, data: &[(&str, &str)]) -> Result<Reply> {
        // Cada byte pode ocupar até três caracteres na codificação percentual.
        let capacity = data.iter().map(|(k, v)| 3 * (k.len() + v.len()) + 2).sum();
        let mut body = Zeroizing::new(String::with_capacity(capacity));
        url::form_urlencoded::Serializer::new(&mut *body)
            .extend_pairs(data.iter().copied())
            .finish();
        self.post(
            uri,
            "application/x-www-form-urlencoded",
            Zeroizing::new(std::mem::take(&mut *body).into_bytes()),
        )
        .await
    }

    pub async fn json<T: Serialize>(&self, uri: &str, value: &T) -> Result<Reply> {
        let mut body = Zeroizing::new(Vec::with_capacity(LIMIT));
        serde_json::to_writer(&mut *body, value).map_err(|_| protocol())?;
        self.post(uri, "application/json", body).await
    }

    async fn post(&self, uri: &str, mime: &str, body: Zeroizing<Vec<u8>>) -> Result<Reply> {
        // Bytes keeps the zeroizing owner alive through the final transport clone.
        send(
            self.client
                .post(self.endpoint(uri))
                .header(header::CONTENT_TYPE, mime)
                .body(Bytes::from_owner(body)),
        )
        .await
    }
}

async fn send(request: RequestBuilder) -> Result<Reply> {
    let mut response = request.send().await.map_err(|_| unavailable())?;
    let status = response.status();
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return Err(unavailable());
    }
    if status.is_redirection() || response.content_length().is_some_and(|n| n > LIMIT as u64) {
        return Err(protocol());
    }
    let mut body = Zeroizing::new(Vec::with_capacity(LIMIT));
    while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
        let oversized = chunk.len() > LIMIT - body.len();
        if !oversized {
            body.extend_from_slice(&chunk);
        }
        // Buffers compartilhados com o transporte não permitem escrita exclusiva.
        if let Ok(mut owned) = chunk.try_into_mut() {
            owned.as_mut().zeroize();
        }
        if oversized {
            return Err(protocol());
        }
    }
    Ok(Reply { status, body })
}
