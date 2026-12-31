//! Personal APNs sandbox provider. Only the explicit CLI actions may prompt for
//! Keychain access. Neither the signing key nor the device URL belongs in errors.
use super::server::keychain;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use reqwest::header::{HeaderValue, AUTHORIZATION};
use reqwest::{Client, Request, StatusCode};
use serde::Serialize;
use serde_json::json;
use std::future::Future;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_rustls::rustls::pki_types::{pem::PemObject, PrivatePkcs8KeyDer};
use zeroize::Zeroizing;

const ACCOUNT: &str = "apns_sandbox";
const ENDPOINT: &str = "https://api.sandbox.push.apple.com/3/device/";
const TOPIC: &str = "dev.haste.iphone";
const ID_LEN: usize = 10;
const INVALID_KEY: &str = "Expected an Apple APNs .p8 signing key (P-256 PKCS#8).";
const INVALID_IDS: &str = "Apple key ID and team ID must each be 10 uppercase letters or digits.";

fn guard_preview() -> Result<(), &'static str> {
    if std::env::var_os("HASTE_PREVIEW").is_some() {
        return Err("Push credentials are disabled in preview mode.");
    }
    Ok(())
}

fn validate_id(id: &str) -> Result<(), &'static str> {
    if id.len() != ID_LEN
        || !id
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Err(INVALID_IDS);
    }
    Ok(())
}

fn signing_key(der: &[u8]) -> Result<EcdsaKeyPair, &'static str> {
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, der).map_err(|_| INVALID_KEY)
}

// Replace one Keychain item atomically: two fixed-width Apple IDs, then DER.
// Never persist the path, surrounding PEM text, or an unvalidated key.
fn record(
    file: impl Read,
    key_id: &str,
    team_id: &str,
) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    validate_id(key_id)?;
    validate_id(team_id)?;
    let der = Zeroizing::new(
        PrivatePkcs8KeyDer::from_pem_reader(file.take(4096)).map_err(|_| INVALID_KEY)?,
    );
    let der = der.secret_pkcs8_der();
    signing_key(der)?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(2 * ID_LEN + der.len()));
    bytes.extend_from_slice(key_id.as_bytes());
    bytes.extend_from_slice(team_id.as_bytes());
    bytes.extend_from_slice(der);
    Ok(bytes)
}

pub async fn configure(path: &Path, key_id: &str, team_id: &str) -> Result<(), &'static str> {
    guard_preview()?;
    let file = std::fs::File::open(path).map_err(|_| "Could not open the APNs .p8 file.")?;
    let secret = record(file, key_id, team_id)?;
    keychain(ACCOUNT, false, move |entry| entry.set_secret(&secret)).await
}

pub async fn clear() -> Result<(), &'static str> {
    guard_preview()?;
    keychain(ACCOUNT, false, |entry| match entry.delete_credential() {
        Err(keyring::Error::NoEntry) => Ok(()),
        result => result,
    })
    .await
}

pub async fn configured() -> Result<bool, &'static str> {
    Ok(credentials(false).await?.is_some())
}

async fn credentials(silent: bool) -> Result<Option<Credentials>, &'static str> {
    guard_preview()?;
    let secret = keychain(ACCOUNT, silent, |entry| match entry.get_secret() {
        Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(error),
    })
    .await
    .map_err(|_| "Cannot access the APNs key. Run haste push status with this build.")?;
    secret.map(|bytes| Credentials::decode(&bytes)).transpose()
}

struct Credentials {
    key_id: String,
    team_id: String,
    key: EcdsaKeyPair,
}

impl Credentials {
    fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        let (ids, der) = bytes.split_at_checked(2 * ID_LEN).ok_or(INVALID_KEY)?;
        let (key_id, team_id) = ids.split_at(ID_LEN);
        let key_id = std::str::from_utf8(key_id).map_err(|_| INVALID_IDS)?;
        let team_id = std::str::from_utf8(team_id).map_err(|_| INVALID_IDS)?;
        validate_id(key_id)?;
        validate_id(team_id)?;
        Ok(Self {
            key_id: key_id.into(),
            team_id: team_id.into(),
            key: signing_key(der)?,
        })
    }

    fn authorization(&self, now: u64) -> Result<HeaderValue, SendError> {
        let header = format!(r#"{{"alg":"ES256","kid":"{}"}}"#, self.key_id);
        let claims = format!(r#"{{"iss":"{}","iat":{now}}}"#, self.team_id);
        let input = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header),
            URL_SAFE_NO_PAD.encode(claims)
        );
        let signature = self
            .key
            .sign(&SystemRandom::new(), input.as_bytes())
            .map_err(|_| SendError::Unavailable)?;
        let signature = URL_SAFE_NO_PAD.encode(signature.as_ref());
        let mut value = HeaderValue::from_str(&format!("bearer {input}.{signature}"))
            .map_err(|_| SendError::Unavailable)?;
        value.set_sensitive(true);
        Ok(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    InvalidToken,
    Unavailable,
}

// Keep the provider boundary closed: no feed strings, even as a fallback.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Category {
    Plan,
    Question,
    Mac,
    Failed,
    Finished,
    FollowUp,
    Workers,
}

impl Category {
    fn alert(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Plan => (
                "HASTE_PLAN",
                "Plan ready",
                "Unlock to review the steps and decide.",
            ),
            Self::Question => (
                "HASTE_QUESTION",
                "Your agent has a question",
                "Unlock to choose an answer.",
            ),
            Self::Mac => (
                "HASTE_MAC",
                "Your Mac needs you",
                "Review the request on your Mac to continue.",
            ),
            Self::Failed => (
                "HASTE_FAILED",
                "Task failed",
                "Unlock to see what went wrong.",
            ),
            Self::Finished => (
                "HASTE_FINISHED",
                "Task finished",
                "Unlock to review the result.",
            ),
            Self::FollowUp => (
                "HASTE_FOLLOW_UP",
                "Your agent finished",
                "Unlock to review the result or ask a follow-up.",
            ),
            Self::Workers => (
                "HASTE_WORKERS",
                "Workers finished",
                "Unlock to check the main task.",
            ),
        }
    }
}

#[derive(Clone, Copy, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub(super) enum Phase {
    Working,
    Waiting,
    Finished,
    Failed,
    Cancelled,
    Unavailable,
}

#[derive(Serialize, PartialEq, Eq, Debug)]
pub(super) struct Progress {
    pub phase: Phase,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub plan: bool,
    pub reference: Option<String>,
    pub steps: usize,
    pub workers: usize,
    pub passed: Option<u32>,
    pub failed: Option<u32>,
}

impl Progress {
    pub fn terminal(&self) -> bool {
        !matches!(self.phase, Phase::Working | Phase::Waiting)
    }

    pub fn unavailable() -> Self {
        Self {
            phase: Phase::Unavailable,
            plan: false,
            reference: None,
            steps: 0,
            workers: 0,
            passed: None,
            failed: None,
        }
    }
}

pub(super) enum Payload<'a> {
    Alert {
        reference: &'a str,
        group: &'a str,
        category: Category,
    },
    Live(&'a Progress),
}

fn locator(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub struct Provider {
    client: Client,
    credentials: Credentials,
    authorization: Option<(u64, HeaderValue)>,
}

impl Provider {
    pub async fn load() -> Result<Option<Self>, &'static str> {
        credentials(true).await?.map(Self::new).transpose()
    }

    fn new(credentials: Credentials) -> Result<Self, &'static str> {
        let client = Client::builder()
            .no_proxy()
            .https_only(true)
            .tls_version_min(reqwest::tls::Version::TLS_1_2)
            .http2_prior_knowledge()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| "Could not initialize the secure APNs connection.")?;
        Ok(Self {
            client,
            credentials,
            authorization: None,
        })
    }

    fn authorization(&mut self, now: u64) -> Result<HeaderValue, SendError> {
        // Apple limits rotations to once per 20 minutes and rejects tokens
        // older than an hour. Never reuse a future iat after a clock change.
        if let Some((issued, value)) = &self.authorization {
            if now >= *issued && now - issued < 45 * 60 {
                return Ok(value.clone());
            }
        }
        let value = self.credentials.authorization(now)?;
        self.authorization = Some((now, value.clone()));
        Ok(value)
    }

    fn request(
        &mut self,
        token: &str,
        payload: Payload<'_>,
        now: u64,
    ) -> Result<Request, SendError> {
        // APNs device tokens are variable-length data, not fixed-size digests.
        if token.is_empty()
            || token.len() > 1024
            || !token.len().is_multiple_of(2)
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(SendError::InvalidToken);
        }
        let request = self
            .client
            .post(format!("{ENDPOINT}{token}"))
            .version(reqwest::Version::HTTP_2)
            .header(AUTHORIZATION, self.authorization(now)?);
        let request = match payload {
            Payload::Alert {
                reference,
                group,
                category,
            } => {
                if !locator(reference) || !locator(group) {
                    return Err(SendError::Unavailable);
                }
                let (category, title, body) = category.alert();
                request
                    .header("apns-topic", TOPIC)
                    .header("apns-push-type", "alert")
                    .header("apns-priority", "10")
                    .header("apns-expiration", "0")
                    .header("apns-collapse-id", group)
                    .json(&json!({
                        "aps": {"alert": {"title": title, "body": body},
                                "thread-id":group, "category":category},
                        "haste": reference,
                    }))
            }
            Payload::Live(state) => {
                if state.reference.as_deref().is_some_and(|key| !locator(key)) || state.steps > 4 {
                    return Err(SendError::Unavailable);
                }
                let mut aps = json!({"timestamp":now, "content-state":state});
                let urgent = state.terminal() || state.phase == Phase::Waiting;
                if state.terminal() {
                    aps["event"] = "end".into();
                    aps["dismissal-date"] = if state.phase == Phase::Unavailable {
                        now.saturating_sub(1).into()
                    } else {
                        (now + 90).into()
                    };
                } else {
                    aps["event"] = "update".into();
                    aps["stale-date"] = (now + 300).into();
                }
                request
                    .header("apns-topic", "dev.haste.iphone.push-type.liveactivity")
                    .header("apns-push-type", "liveactivity")
                    .header("apns-priority", if urgent { "10" } else { "5" })
                    .header(
                        "apns-expiration",
                        (now + if state.terminal() { 300 } else { 60 }).to_string(),
                    )
                    .json(&json!({"aps":aps}))
            }
        };
        request.build().map_err(|_| SendError::Unavailable)
    }

    // A delivery owns only the prepared HTTP request. The owner can cancel a
    // superseded token without dropping the cached signing credentials.
    pub(super) fn send(
        &mut self,
        token: &str,
        payload: Payload<'_>,
    ) -> impl Future<Output = Result<(), SendError>> + Send + 'static {
        let request = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| SendError::Unavailable)
            .and_then(|now| self.request(token, payload, now.as_secs()));
        let client = self.client.clone();
        async move {
            let response = client
                .execute(request?)
                .await
                .map_err(|_| SendError::Unavailable)?;
            let status = response.status();
            let rejection = if status == StatusCode::BAD_REQUEST {
                response.json::<Rejection>().await.ok()
            } else {
                None
            };
            delivery(status, rejection.as_ref().map(|r| r.reason.as_str()))
        }
    }
}

#[derive(serde::Deserialize)]
struct Rejection {
    reason: String,
}

fn delivery(status: StatusCode, reason: Option<&str>) -> Result<(), SendError> {
    match (status, reason) {
        (StatusCode::OK, _) => Ok(()),
        (StatusCode::GONE, _)
        | (StatusCode::BAD_REQUEST, Some("BadDeviceToken" | "DeviceTokenNotForTopic")) => {
            Err(SendError::InvalidToken)
        }
        _ => Err(SendError::Unavailable),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use aws_lc_rs::signature::{KeyPair, UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};
    use base64::engine::general_purpose::STANDARD;

    pub(in crate::remote) fn provider() -> Provider {
        let der =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .unwrap();
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\r\n{}\r\n-----END PRIVATE KEY-----\r\n",
            STANDARD.encode(der.as_ref())
        );
        let secret = record(pem.as_bytes(), "ABCDE12345", "12345ABCDE").unwrap();
        Provider::new(Credentials::decode(&secret).unwrap()).unwrap()
    }

    #[test]
    fn credentials_reject_truncation_injection_and_invalid_private_keys() {
        assert!(Credentials::decode(b"ABCDE12345").is_err());
        assert!(Credentials::decode(b"ABCDE1234512345ABCDEinvalid").is_err());
        assert!(validate_id("ABCDE1234\n").is_err());
        assert!(validate_id("ABCDE123456").is_err());
        assert!(record(&b"not a key"[..], "ABCDE12345", "12345ABCDE").is_err());
    }

    #[test]
    fn signed_token_is_reused_then_rotated_before_expiration() {
        let mut provider = provider();
        let first = provider.authorization(10_000).unwrap();
        assert!(first.is_sensitive());
        let token = first.to_str().unwrap().strip_prefix("bearer ").unwrap();
        let (input, signature) = token.rsplit_once('.').unwrap();
        let (header, claims) = input.split_once('.').unwrap();
        let decode = |part: &str| {
            serde_json::from_slice::<serde_json::Value>(&URL_SAFE_NO_PAD.decode(part).unwrap())
                .unwrap()
        };
        assert_eq!(decode(header), json!({"alg":"ES256","kid":"ABCDE12345"}));
        assert_eq!(decode(claims), json!({"iss":"12345ABCDE","iat":10000}));
        UnparsedPublicKey::new(
            &ECDSA_P256_SHA256_FIXED,
            provider.credentials.key.public_key(),
        )
        .verify(
            input.as_bytes(),
            &URL_SAFE_NO_PAD.decode(signature).unwrap(),
        )
        .unwrap();
        assert_eq!(provider.authorization(11_199).unwrap(), first);
        assert_ne!(provider.authorization(13_599).unwrap(), first);
    }

    #[test]
    fn sandbox_alert_groups_by_task_and_never_interpolates_feed_text() {
        let mut provider = provider();
        let reference = "a1".repeat(32);
        let collapse = "b2".repeat(32);
        let token = "cd".repeat(36);
        fn alert<'a>(reference: &'a str, group: &'a str) -> Payload<'a> {
            Payload::Alert {
                reference,
                group,
                category: Category::FollowUp,
            }
        }
        let request = provider
            .request(&token, alert(&reference, &collapse), 10)
            .unwrap();
        assert_eq!(request.url().host_str(), Some("api.sandbox.push.apple.com"));
        assert_eq!(request.url().scheme(), "https");
        assert_eq!(request.version(), reqwest::Version::HTTP_2);
        assert_eq!(request.headers()["apns-topic"], "dev.haste.iphone");
        assert_eq!(request.headers()["apns-collapse-id"], collapse.as_str());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(
                request.body().unwrap().as_bytes().unwrap()
            )
            .unwrap(),
            json!({"aps":{"alert":{"title":"Your agent finished","body":"Unlock to review the result or ask a follow-up."},
                "thread-id":collapse,"category":"HASTE_FOLLOW_UP"},"haste":reference})
        );
        let plan = provider
            .request(
                &token,
                Payload::Alert {
                    reference: &reference,
                    group: &collapse,
                    category: Category::Plan,
                },
                11,
            )
            .unwrap();
        let body: serde_json::Value =
            serde_json::from_slice(plan.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(
            body,
            json!({"aps":{"alert":{"title":"Plan ready","body":"Unlock to review the steps and decide."},
                "thread-id":collapse,"category":"HASTE_PLAN"},"haste":reference})
        );
        assert!(matches!(
            provider.request("ab?c", alert(&reference, &collapse), 10),
            Err(SendError::InvalidToken)
        ));
        assert!(provider
            .request(&token, alert("task name", &collapse), 10)
            .is_err());
        assert!(provider
            .request(&token, alert(&reference, &"A".repeat(64)), 10)
            .is_err());
    }

    #[test]
    fn live_updates_expire_and_end_without_alert_or_private_fields() {
        let mut provider = provider();
        let token = "cd".repeat(48);
        let mut state = Progress {
            phase: Phase::Working,
            plan: false,
            reference: Some("raw ID".into()),
            steps: 2,
            workers: 3,
            passed: Some(7),
            failed: Some(0),
        };
        assert!(provider
            .request(&token, Payload::Live(&state), 100)
            .is_err());
        state.reference = Some("ab".repeat(32));
        let request = provider
            .request(&token, Payload::Live(&state), 100)
            .unwrap();
        assert_eq!(
            request.headers()["apns-topic"],
            "dev.haste.iphone.push-type.liveactivity"
        );
        assert_eq!(request.headers()["apns-push-type"], "liveactivity");
        assert_eq!(request.headers()["apns-priority"], "5");
        let body = |request: &Request| {
            serde_json::from_slice::<serde_json::Value>(request.body().unwrap().as_bytes().unwrap())
                .unwrap()
        };
        assert_eq!(
            body(&request),
            json!({"aps":{"event":"update","timestamp":100,
            "stale-date":400, "content-state":{"phase":"working","reference":"ab".repeat(32),
                "steps":2,"workers":3,"passed":7,"failed":0}}})
        );
        state.phase = Phase::Finished;
        let request = provider
            .request(&token, Payload::Live(&state), 101)
            .unwrap();
        assert_eq!(body(&request)["aps"]["event"], "end");
        assert_eq!(body(&request)["aps"]["dismissal-date"], 191);
        let end = provider
            .request(&token, Payload::Live(&Progress::unavailable()), 102)
            .unwrap();
        assert_eq!(body(&end)["aps"]["dismissal-date"], 101);
        assert!(body(&end)["aps"]["content-state"]["reference"].is_null());
    }

    #[test]
    fn only_device_rejections_retire_the_registration() {
        assert_eq!(
            delivery(StatusCode::GONE, None),
            Err(SendError::InvalidToken)
        );
        for reason in ["BadDeviceToken", "DeviceTokenNotForTopic"] {
            assert_eq!(
                delivery(StatusCode::BAD_REQUEST, Some(reason)),
                Err(SendError::InvalidToken)
            );
        }
        for (status, reason) in [
            (StatusCode::BAD_REQUEST, Some("BadTopic")),
            (StatusCode::BAD_REQUEST, None),
            (StatusCode::FORBIDDEN, Some("InvalidProviderToken")),
            (StatusCode::TOO_MANY_REQUESTS, None),
        ] {
            assert_eq!(delivery(status, reason), Err(SendError::Unavailable));
        }
    }
}
