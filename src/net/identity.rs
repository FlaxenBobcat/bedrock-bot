//! Who we say we are: the key, and the signed papers the server asks for.

use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use md5::{Digest, Md5};
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use p384::pkcs8::EncodePublicKey;
use rand::Rng;
use serde_json::{Map, Value, json};

use super::Failure;

pub const GAME_VERSION: &str = "1.26.70";

pub fn b64(bytes: impl AsRef<[u8]>) -> String {
    STANDARD.encode(bytes)
}

pub fn from_b64(text: &str) -> Option<Vec<u8>> {
    STANDARD.decode(text).ok()
}

/// The key this bot signs with. A new one for every start of the program.
pub struct Key {
    secret: SigningKey,
    public: String,
}

impl Default for Key {
    /// A new one.
    fn default() -> Key {
        loop {
            let bytes: [u8; 48] = rand::rng().random();
            if let Ok(secret) = SigningKey::from_slice(&bytes) {
                let der = secret.verifying_key().to_public_key_der().expect("a P-384 key has this form");
                return Key { secret, public: b64(der) };
            }
        }
    }
}

impl Key {
    /// The public half, the way the game writes it.
    pub fn public(&self) -> &str {
        &self.public
    }

    fn sign(&self, header: &Value, payload: &[u8]) -> (String, String, String) {
        let header = URL_SAFE_NO_PAD.encode(header.to_string());
        let payload = URL_SAFE_NO_PAD.encode(payload);
        let signature: Signature = self.secret.sign(format!("{header}.{payload}").as_bytes());
        (header, payload, URL_SAFE_NO_PAD.encode(signature.to_bytes()))
    }

    pub fn token(&self, claims: &Value) -> String {
        let (header, payload, signature) = self.sign(&json!({ "alg": "ES384", "x5u": self.public }), claims.to_string().as_bytes());
        format!("{header}.{payload}.{signature}")
    }

    /// The line that goes with our offer to connect. It ties the connection's own certificate to who we are.
    pub fn sign_offer(&self, offer: &str, token: &str) -> Result<String, Failure> {
        let prints: Vec<Value> = offer
            .lines()
            .filter_map(|line| line.strip_prefix("a=fingerprint:")?.split_once(' '))
            .map(|(algorithm, digest)| json!({ "algorithm": algorithm, "digest": digest.trim() }))
            .collect();
        if prints.is_empty() {
            return Err("the connection offer has no fingerprint".into());
        }
        let (header, _, signature) = self.sign(&json!({ "alg": "ES384" }), json!({ "fingerprint": prints }).to_string().as_bytes());
        let assertion = json!({ "fingerprints": format!("{header}..{signature}"), "token": token }).to_string();
        Ok(b64(json!({ "assertion": assertion, "idp": { "domain": "", "protocol": "default" } }).to_string()))
    }
}

/// The same id every time for the same text, so the server knows us again.
pub fn steady_id(text: &str) -> String {
    const NAMESPACE: [u8; 16] = [0x6b, 0xa7, 0xb8, 0x11, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30, 0xc8];
    let mut h = Md5::new().chain_update(NAMESPACE).chain_update(text).finalize();
    h[6] = h[6] & 0x0f | 0x30;
    h[8] = h[8] & 0x3f | 0x80;
    let hex: String = h.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

pub fn unix_time() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs())
}

/// The key a server that wants a Microsoft account expects our first paper to be about. It belongs to the game's old service.
const GAME_KEY: &str = "MHYwEAYHKoZIzj0CAQYFK4EEACIDYgAECRXueJeTDqNRRgJi/vlRufByu/2G0i2Ebt6YMar5QX/R0DIIyrJMcUpruK4QveTfJSTp3Shlq4Gk34cD/4GUWwkv0DVuzeuB+tXija7HBxii03NHDbPAD0AKnLr2wdAp";

/// What the server gets to know a player by.
pub struct Papers {
    /// The name in the game.
    pub name: String,
    /// Signed by Microsoft's servers; empty for a server that doesn't ask them.
    pub chain: Vec<String>,
    /// Signed by the game's sign-in service, or by ourselves.
    pub token: String,
    pub offline: bool,
    /// Until when the server takes them, in seconds since 1970.
    pub good_until: u64,
}

/// Papers, and the key they were made out for.
pub struct Passport {
    pub key: Key,
    pub papers: Papers,
}

impl Papers {
    /// For a server that takes our word for who we are.
    pub fn offline(name: &str, key: &Key) -> Papers {
        let id = steady_id(name);
        let now = unix_time();
        let token = key.token(&json!({
            "cpk": key.public(), "xid": "0", "xname": name, "identity": id, "leguuid": id, "mid": "",
            "iat": now, "nbf": now, "exp": now + 3600, "iss": "self", "aud": "api://auth-minecraft-services/multiplayer",
        }));
        Papers { name: name.into(), chain: vec![String::new()], token, offline: true, good_until: now + 3600 }
    }

    /// For a server that wants to know from Microsoft who we are.
    pub fn online(name: String, signed: Vec<String>, token: String, good_until: u64, key: &Key) -> Papers {
        let own = key.token(&json!({ "identityPublicKey": GAME_KEY, "certificateAuthority": true, "iat": unix_time() }));
        Papers { name, chain: std::iter::once(own).chain(signed).collect(), token, offline: false, good_until }
    }

    /// The two texts of the login packet. `skin` replaces fields of the default one.
    pub fn login(&self, key: &Key, account: &str, server: &str, skin: Map<String, Value>) -> (String, String) {
        let identity = json!({
            "Certificate": json!({ "chain": self.chain }).to_string(),
            "AuthenticationType": if self.offline { 2 } else { 0 },
            "Token": self.token,
        });
        let mut client = crate::game::data::default_skin().clone();
        let Value::Object(more) = json!({
            "ClientRandomId": rand::rng().random::<u32>(),
            "CurrentInputMode": 1,
            "DefaultInputMode": 1,
            "DeviceId": steady_id(&format!("{account}:device")),
            "DeviceModel": "PrismarineJS",
            "DeviceOS": 12,
            "FilterProfanity": false,
            "GameVersion": GAME_VERSION,
            "GuiScale": -1,
            "LanguageCode": "en_GB",
            "GraphicsMode": 1,
            "PlatformOfflineId": "",
            "PlatformOnlineId": "",
            "PlayFabId": &steady_id(&format!("{account}:skin")).replace('-', "")[..16],
            "SelfSignedId": steady_id(&format!("{account}:self")),
            "ServerAddress": server,
            "ThirdPartyName": self.name,
            "UIProfile": 0,
            "IsEditorMode": false,
            "ClientIsEditorCapable": false,
            "ClientEditorConnectionIntent": 0,
            "TrustedSkin": false,
            "OverrideSkin": false,
            "CompatibleWithClientSideChunkGen": false,
            "MaxViewDistance": 0,
            "MemoryTier": 0,
            "PlatformType": 0,
        }) else {
            unreachable!("that is an object")
        };
        client.extend(more);
        client.extend(skin);
        (identity.to_string(), key.token(&Value::Object(client)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_the_ones_the_first_version_gave() {
        assert_eq!(steady_id("HelperBot"), "a2d584e3-94a9-3ea0-b9c4-436ab316564d");
    }
}
