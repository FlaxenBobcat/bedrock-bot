//! Questions to the web services we need for signing in.

use std::sync::OnceLock;
use std::time::Duration;

use http_body_util::{BodyExt, Full, Limited};
use hyper::Request;
use hyper::body::Bytes;
use hyper::header::SET_COOKIE;
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::Failure;

const PATIENCE: Duration = Duration::from_secs(20);
const LONGEST: usize = 1 << 20;
/// Pictures are small, and a page is waiting for them.
const LITTLE_PATIENCE: Duration = Duration::from_secs(8);

/// Something posted to an address.
#[derive(Clone, Debug)]
pub struct Ask {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

impl Ask {
    pub fn json(url: &str, body: &Value) -> Ask {
        Ask { url: url.into(), headers: vec![("Content-Type", "application/json".into())], body: body.to_string() }
    }

    pub fn form(url: impl Into<String>, body: String) -> Ask {
        Ask { url: url.into(), headers: vec![("Content-Type", "application/x-www-form-urlencoded".into())], body }
    }

    pub fn with(mut self, name: &'static str, value: &str) -> Ask {
        self.headers.push((name, value.into()));
        self
    }
}

pub struct Reply {
    pub host: String,
    pub status: u16,
    /// The way they are sent back.
    pub cookies: String,
    pub body: String,
}

impl Reply {
    /// Null if it isn't any.
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_default()
    }

    pub fn read<T: DeserializeOwned>(&self) -> Result<T, Failure> {
        serde_json::from_str(&self.body).map_err(|e| format!("The answer of {} makes no sense: {e}", self.host).into())
    }
}

pub trait Web {
    async fn post(&self, ask: Ask) -> Result<Reply, Failure>;
}

type Caller = Client<HttpsConnector<HttpConnector>, Full<Bytes>>;

/// The real one.
pub struct Https(Caller);

impl Https {
    pub fn new() -> Https {
        static TLS: OnceLock<rustls::ClientConfig> = OnceLock::new();
        let tls = TLS.get_or_init(|| {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            rustls::ClientConfig::builder_with_provider(rustls::crypto::aws_lc_rs::default_provider().into())
                .with_safe_default_protocol_versions()
                .expect("the provider knows today's versions")
                .with_root_certificates(roots)
                .with_no_client_auth()
        });
        let connector = HttpsConnectorBuilder::new().with_tls_config(tls.clone()).https_only().enable_http1().build();
        Https(Client::builder(TokioExecutor::new()).build(connector))
    }

    /// What's at an address.
    pub async fn get(&self, url: &str) -> Result<Bytes, Failure> {
        let exchange = async {
            let response = self.0.request(Request::get(url).body(Full::default())?).await?;
            if !response.status().is_success() {
                return Err(format!("{url}: {}", response.status()).into());
            }
            Ok::<_, Failure>(Limited::new(response.into_body(), LONGEST).collect().await?.to_bytes())
        };
        tokio::time::timeout(LITTLE_PATIENCE, exchange).await.map_err(|_| format!("{url}: no answer"))?
    }
}

impl Web for Https {
    async fn post(&self, ask: Ask) -> Result<Reply, Failure> {
        let mut request = Request::post(&ask.url);
        for (name, value) in &ask.headers {
            request = request.header(*name, value);
        }
        let request = request.body(Full::from(ask.body))?;
        let host = request.uri().host().unwrap_or_default().to_string();
        let exchange = async {
            let response = self.0.request(request).await?;
            let status = response.status().as_u16();
            let cookies = response.headers().get_all(SET_COOKIE).iter().filter_map(|c| c.to_str().ok()?.split(';').next());
            let cookies = cookies.collect::<Vec<_>>().join("; ");
            let body = Limited::new(response.into_body(), LONGEST).collect().await?.to_bytes();
            Ok::<_, Failure>(Reply { host: host.clone(), status, cookies, body: String::from_utf8_lossy(&body).into_owned() })
        };
        match tokio::time::timeout(PATIENCE, exchange).await {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(why)) => Err(format!("Microsoft's sign-in can't be asked ({host}): {}", root_of(why.as_ref())).into()),
            Err(_) => Err(format!("Microsoft's sign-in does not answer ({host}).").into()),
        }
    }
}

/// What it comes down to. The errors around it only say that something went wrong.
fn root_of(mut why: &(dyn std::error::Error + 'static)) -> String {
    while let Some(deeper) = why.source() {
        why = deeper;
    }
    why.to_string()
}
