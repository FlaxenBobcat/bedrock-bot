//! Signs a player in with a Microsoft account, for servers that want to know who someone really is.
//!
//! A person signs in once, in a browser, with a code we show them. What Microsoft gives us for that is kept in a file, and
//! traded again and again for the papers a server wants to see. The way there is the one the game takes on a Nintendo Switch.

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};

use super::Failure;
use super::https::{Ask, Https, Reply, Web};
use super::identity::{Key, Papers, b64, unix_time};

/// The game on a Nintendo Switch, as Microsoft knows it.
const GAME: &str = "00000000441cc96b";
const SCOPE: &str = "service::user.auth.xboxlive.com::MBI_SSL";
/// The game itself, as PlayFab knows it.
const TITLE: &str = "20CA2";
/// What the services are told the game's version is. They don't compare it with that of the server.
const SERVICES_VERSION: &str = "1.20.62";

const CODE: &str = "https://login.live.com/oauth20_connect.srf";
const TOKEN: &str = "https://login.live.com/oauth20_token.srf";
const USER: &str = "https://user.auth.xboxlive.com/user/authenticate";
const DEVICE: &str = "https://device.auth.xboxlive.com/device/authenticate";
const GAME_TITLE: &str = "https://title.auth.xboxlive.com/title/authenticate";
const PASS: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const CHAIN: &str = "https://multiplayer.minecraft.net/authentication";
const PLAYFAB: &str = "https://20ca2.playfabapi.com/Client/LoginWithXbox";
const SESSION: &str = "https://authorization.franchise.minecraft-services.net/api/v1.0/session/start";
const MULTIPLAYER: &str = "https://authorization.franchise.minecraft-services.net/api/v1.0/multiplayer/session/start";

const XBOX: &str = "http://auth.xboxlive.com";
const FOR_CHAIN: &str = "https://multiplayer.minecraft.net/";
const FOR_PLAYFAB: &str = "https://b980a380.minecraft.playfabapi.com/";

/// Stop using something this long before it runs out.
const MARGIN: u64 = 60;

/// Gets the papers for the account kept under this name. `show` gets the page to open and the code to type there when a
/// person has to sign in, and None once that's done.
pub async fn sign_in(account: &str, folder: &Path, key: &Key, show: impl Fn(Option<(&str, &str)>)) -> Result<Papers, Failure> {
    Desk { web: Https::new(), file: file_of(account, folder), show, device: Device::default() }.papers(key).await
}

/// Named as the first version of this program did, so nobody has to sign in again because of the change.
fn file_of(account: &str, folder: &Path) -> PathBuf {
    let hash: String = Sha1::digest(account).iter().take(3).map(|b| format!("{b:02x}")).collect();
    folder.join(format!("{hash}_live-cache.json"))
}

/// What Microsoft gives us for a person's signing in.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Grant {
    access_token: String,
    refresh_token: String,
    /// In seconds.
    expires_in: u64,
    /// In milliseconds since 1970.
    #[serde(rename = "obtainedOn", default)]
    obtained_on: u64,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    token: Grant,
}

#[derive(Deserialize)]
struct Code {
    device_code: String,
    user_code: String,
    verification_uri: String,
    interval: u64,
    expires_in: u64,
}

/// The device we say we are. Xbox knows it by its key.
struct Device {
    key: SigningKey,
}

impl Default for Device {
    fn default() -> Device {
        loop {
            if let Ok(key) = SigningKey::from_slice(&rand::rng().random::<[u8; 32]>()) {
                return Device { key };
            }
        }
    }
}

impl Device {
    fn public(&self) -> Value {
        let point = self.key.verifying_key().to_sec1_point(false);
        let part = |bytes: Option<_>| URL_SAFE_NO_PAD.encode(bytes.expect("an uncompressed point has both"));
        json!({ "kty": "EC", "crv": "P-256", "x": part(point.x()), "y": part(point.y()), "alg": "ES256", "use": "sig" })
    }

    /// Xbox wants every question signed by the device, together with the time.
    fn sign(&self, path: &str, body: &str, now: u64) -> String {
        const VERSION: [u8; 4] = 1u32.to_be_bytes();
        // Counted in steps of 100 ns since 1601, as Windows does.
        let time = ((now + 11_644_473_600) * 10_000_000).to_be_bytes();
        let mut text = [&VERSION[..], &[0], &time, &[0]].concat();
        for part in ["POST", path, "", body] {
            text.extend(part.as_bytes());
            text.push(0);
        }
        let signature: Signature = self.key.sign(&text);
        b64([&VERSION[..], &time, &signature.to_bytes()].concat())
    }
}

/// What lets us in at one of the services.
struct Pass {
    user: String,
    token: String,
}

impl Pass {
    fn header(&self) -> String {
        format!("XBL3.0 x={};{}", self.user, self.token)
    }
}

struct Desk<W, F> {
    web: W,
    file: PathBuf,
    show: F,
    device: Device,
}

impl<W: Web, F: Fn(Option<(&str, &str)>)> Desk<W, F> {
    async fn papers(&self, key: &Key) -> Result<Papers, Failure> {
        let kept = std::fs::read_to_string(&self.file).ok().and_then(|text| serde_json::from_str::<Kept>(&text).ok()).map(|k| k.token);
        if let Some(grant) = &kept
            && grant.obtained_on / 1000 + grant.expires_in > unix_time() + MARGIN
            && let Ok(papers) = self.trade(&grant.access_token, key).await
        {
            return Ok(papers);
        }
        let renewed = match kept {
            Some(grant) => self.renew(&grant.refresh_token).await?,
            None => None,
        };
        let grant = match renewed {
            Some(grant) => grant,
            None => self.ask_person().await?,
        };
        self.keep(&grant)?;
        self.trade(&grant.access_token, key).await
    }

    fn keep(&self, grant: &Grant) -> Result<(), Failure> {
        let grant = Grant { obtained_on: unix_time() * 1000, ..grant.clone() };
        let text = serde_json::to_string(&Kept { token: grant })?;
        let folder = self.file.parent().unwrap_or(Path::new("."));
        make_private_folder(folder)
            .and_then(|()| crate::replace_file(&self.file, &text))
            .map_err(|e| format!("The sign-in could not be saved in {}: {e}", folder.display()).into())
    }

    /// None: Microsoft no longer takes what we have, so a person has to sign in again.
    async fn renew(&self, token: &str) -> Result<Option<Grant>, Failure> {
        let form = form(&[("scope", SCOPE), ("client_id", GAME), ("grant_type", "refresh_token"), ("refresh_token", token)]);
        let reply = self.web.post(Ask::form(TOKEN, form)).await?;
        match reply.status {
            200 => Ok(Some(reply.read()?)),
            400 | 401 => Ok(None),
            _ => Err(refusal(&reply)),
        }
    }

    /// Shows a code until someone has signed in with it.
    async fn ask_person(&self) -> Result<Grant, Failure> {
        loop {
            let reply = self.web.post(Ask::form(CODE, form(&[("scope", SCOPE), ("client_id", GAME), ("response_type", "device_code")]))).await?;
            let code: Code = good(&reply)?.read()?;
            (self.show)(Some((&code.verification_uri, &code.user_code)));
            let answer = tokio::time::timeout(Duration::from_secs(code.expires_in), self.wait_for(&code, reply.cookies)).await;
            (self.show)(None);
            // The code has run out and nobody came: show a new one.
            if let Some(grant) = answer.unwrap_or(Ok(None))? {
                return Ok(grant);
            }
        }
    }

    /// None: the code is of no use any more.
    async fn wait_for(&self, code: &Code, cookies: String) -> Result<Option<Grant>, Failure> {
        let form = form(&[("client_id", GAME), ("device_code", &code.device_code), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")]);
        let mut pause = Duration::from_secs(code.interval.max(1));
        loop {
            tokio::time::sleep(pause).await;
            let ask = Ask::form(format!("{TOKEN}?client_id={GAME}"), form.clone()).with("Cookie", &cookies);
            // A short trouble with the line is no reason to give up on someone who is typing the code.
            let Ok(reply) = self.web.post(ask).await else { continue };
            if reply.status == 200 {
                return Ok(Some(reply.read()?));
            }
            match reply.json()["error"].as_str() {
                Some("slow_down") => pause += Duration::from_secs(5),
                Some("expired_token" | "code_expired") => return Ok(None),
                Some("authorization_declined" | "access_denied") => return Err("The Microsoft sign-in was declined.".into()),
                Some("authorization_pending") => {}
                _ if reply.status >= 500 => {}
                _ => return Err(refusal(&reply)),
            }
        }
    }

    /// Gets the papers for what Microsoft gave us.
    async fn trade(&self, access: &str, key: &Key) -> Result<Papers, Failure> {
        let ticket = format!("t={access}");
        let user = self.xbox(
            USER,
            json!({ "AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": ticket }),
            "2", // This one is newer than the others.
        );
        let device = async {
            let device = self.device_token().await?;
            let title = json!({ "AuthMethod": "RPS", "DeviceToken": device, "RpsTicket": ticket, "SiteName": "user.auth.xboxlive.com", "ProofKey": self.device.public() });
            let title = self.xbox(GAME_TITLE, title, "1").await?;
            Ok((device, title))
        };
        let (user, (device, title)) = tokio::try_join!(user, device)?;
        let proof =
            json!({ "UserTokens": [user], "DeviceToken": device, "TitleToken": title, "ProofKey": self.device.public(), "SandboxId": "RETAIL" });
        let (chain, token) = tokio::try_join!(self.chain(&proof, key), self.multiplayer_token(&proof, key))?;
        let player = chain.get(1).and_then(|paper| claims(paper)).unwrap_or_default();
        let name = player["extraData"]["displayName"].as_str().ok_or("Microsoft did not say what this player is called")?.to_string();
        let good_until = chain.iter().chain([&token]).filter_map(|paper| claims(paper)?["exp"].as_u64()).min().unwrap_or(0).saturating_sub(MARGIN);
        Ok(Papers::online(name, chain, token, good_until, key))
    }

    async fn device_token(&self) -> Result<String, Failure> {
        let id = format!("{{{}}}", random_id());
        let device = json!({ "AuthMethod": "ProofOfPossession", "Id": id, "DeviceType": "Nintendo", "SerialNumber": id, "Version": "0.0.0", "ProofKey": self.device.public() });
        self.xbox(DEVICE, device, "1").await
    }

    /// Who the player is, signed by the game's old service.
    async fn chain(&self, proof: &Value, key: &Key) -> Result<Vec<String>, Failure> {
        let pass = self.pass(FOR_CHAIN, proof).await?;
        let ask = Ask::json(CHAIN, &json!({ "identityPublicKey": key.public() }))
            .with("Accept", "application/json")
            .with("User-Agent", "MCPE/UWP")
            .with("Authorization", &pass.header());
        #[derive(Deserialize)]
        struct Chain {
            chain: Vec<String>,
        }
        Ok(good(&self.web.post(ask).await?)?.read::<Chain>()?.chain)
    }

    /// The same, signed by its new service.
    async fn multiplayer_token(&self, proof: &Value, key: &Key) -> Result<String, Failure> {
        let pass = self.pass(FOR_PLAYFAB, proof).await?;
        let login = json!({
            "CreateAccount": true, "EncryptedRequest": null, "PlayerSecret": null, "TitleId": TITLE, "XboxToken": pass.header(),
            "InfoRequestParameters": {
                "GetCharacterInventories": false, "GetCharacterList": false, "GetPlayerProfile": true, "GetPlayerStatistics": false,
                "GetTitleData": false, "GetUserAccountInfo": true, "GetUserData": false, "GetUserInventory": false,
                "GetUserReadOnlyData": false, "GetUserVirtualCurrency": false, "PlayerStatisticNames": null, "ProfileConstraints": null,
                "TitleDataKeys": null, "UserDataKeys": null, "UserReadOnlyDataKeys": null,
            },
        });
        let login = self.web.post(Ask::json(PLAYFAB, &login)).await?;
        let session = json!({
            "device": {
                "applicationType": "MinecraftPE", "gameVersion": SERVICES_VERSION, "id": random_id(), "memory": (8u64 << 30).to_string(),
                "platform": "Windows10", "playFabTitleId": TITLE, "storePlatform": "uwp.store", "type": "Windows10",
            },
            "user": { "token": text(&login, "/data/SessionTicket")?, "tokenType": "PlayFab" },
        });
        let session = self.web.post(Ask::json(SESSION, &session)).await?;
        let ask = Ask::json(MULTIPLAYER, &json!({ "publicKey": key.public() }))
            .with("Accept", "*/*")
            .with("Accept-Language", "en-US")
            .with("User-Agent", "libhttpclient/1.0.0.0")
            .with("Authorization", &text(&session, "/result/authorizationHeader")?);
        text(&self.web.post(ask).await?, "/result/signedToken")
    }

    async fn pass(&self, service: &str, proof: &Value) -> Result<Pass, Failure> {
        let reply = self.ask_xbox(PASS, service, proof.clone(), "1").await?;
        if let Some(why) = reply.json()["XErr"].as_u64() {
            return Err(account_trouble(why).into());
        }
        Ok(Pass { user: text(&reply, "/DisplayClaims/xui/0/uhs")?, token: text(&reply, "/Token")? })
    }

    async fn xbox(&self, url: &'static str, properties: Value, version: &str) -> Result<String, Failure> {
        text(&self.ask_xbox(url, XBOX, properties, version).await?, "/Token")
    }

    async fn ask_xbox(&self, url: &'static str, service: &str, properties: Value, version: &str) -> Result<Reply, Failure> {
        let ask = Ask::json(url, &json!({ "RelyingParty": service, "TokenType": "JWT", "Properties": properties }));
        let path = url.splitn(4, '/').nth(3).unwrap_or_default();
        let signature = self.device.sign(&format!("/{path}"), &ask.body, unix_time());
        let ask = ask
            .with("Accept", "application/json")
            .with("Cache-Control", "no-store, must-revalidate, no-cache")
            .with("x-xbl-contract-version", version)
            .with("Signature", &signature);
        self.web.post(ask).await
    }
}

fn form(fields: &[(&str, &str)]) -> String {
    let safe = |text: &str| {
        text.bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") })
            .collect::<String>()
    };
    fields.iter().map(|(name, value)| format!("{name}={}", safe(value))).collect::<Vec<_>>().join("&")
}

fn random_id() -> String {
    let mut id: [u8; 16] = rand::rng().random();
    id[6] = id[6] & 0x0f | 0x40;
    id[8] = id[8] & 0x3f | 0x80;
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

/// What a signed paper says. We only pass it on, so whether the signature is right is for the server to check.
fn claims(paper: &str) -> Option<Value> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(paper.split('.').nth(1)?.trim_end_matches('=')).ok()?).ok()
}

fn good(reply: &Reply) -> Result<&Reply, Failure> {
    if reply.status == 200 { Ok(reply) } else { Err(refusal(reply)) }
}

fn text(reply: &Reply, at: &str) -> Result<String, Failure> {
    let text = good(reply)?.json().pointer(at).and_then(Value::as_str).map(String::from);
    text.ok_or_else(|| format!("{} answered without {at}.", reply.host).into())
}

fn refusal(reply: &Reply) -> Failure {
    let said: String = reply.body.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
    format!("Microsoft's sign-in did not work: {} answered {} {said}", reply.host, reply.status).trim_end().into()
}

fn account_trouble(why: u64) -> String {
    match why {
        2_148_916_227 => "Xbox has banned this Microsoft account.".into(),
        2_148_916_229 => "A guardian has to allow this Microsoft account to play online: https://account.microsoft.com/family/".into(),
        2_148_916_233 => "This Microsoft account has no Xbox profile yet. Make one at https://signup.live.com/signup".into(),
        2_148_916_234 => "This Microsoft account has not accepted Xbox's terms yet. Sign in at https://www.xbox.com and accept them.".into(),
        2_148_916_235 => "Xbox is not available where this Microsoft account is from.".into(),
        2_148_916_236 => "This Microsoft account needs a proof of age: https://login.live.com/login.srf".into(),
        2_148_916_237 => "This Microsoft account has used up its playtime.".into(),
        2_148_916_238 => "This Microsoft account is a child's. An adult has to add it to a family first.".into(),
        other => format!("Xbox does not let this Microsoft account in (error {other})."),
    }
}

/// Nobody else on the computer has any business in here.
fn make_private_folder(folder: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(folder)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use p256::ecdsa::signature::Verifier;

    use super::*;

    /// Microsoft's servers, as far as we need them. Whoever signs in does so when asked for the second time.
    #[derive(Default)]
    struct Pretend {
        asked: RefCell<Vec<Ask>>,
        takes_old_grant: bool,
        trouble: Option<u64>,
    }

    fn paper(claims: Value) -> String {
        format!("e30.{}.c2ln", URL_SAFE_NO_PAD.encode(claims.to_string()))
    }

    impl Web for &Pretend {
        async fn post(&self, ask: Ask) -> Result<Reply, Failure> {
            let before = self.asked.borrow().iter().filter(|a| a.url == ask.url).count();
            let grant = json!({ "access_token": "new", "refresh_token": "next", "expires_in": 86400, "token_type": "bearer" });
            let (status, body) = match ask.url.as_str() {
                CODE => (
                    200,
                    json!({ "device_code": "dev", "user_code": "ABCD", "verification_uri": "https://microsoft.com/link", "interval": 1, "expires_in": 900 }),
                ),
                TOKEN if self.takes_old_grant => (200, grant),
                TOKEN => (400, json!({ "error": "invalid_grant" })),
                url if url.starts_with(TOKEN) && before == 0 => (400, json!({ "error": "authorization_pending" })),
                url if url.starts_with(TOKEN) => (200, grant),
                PASS if self.trouble.is_some() => (401, json!({ "XErr": self.trouble })),
                PASS => (200, json!({ "Token": "pass", "DisplayClaims": { "xui": [{ "uhs": "me" }] } })),
                CHAIN => (
                    200,
                    json!({ "chain": [paper(json!({ "exp": 9_000_000_000u64 })), paper(json!({ "exp": 8_000_000_000u64, "extraData": { "displayName": "Gamer Tag" } }))] }),
                ),
                PLAYFAB => (200, json!({ "data": { "SessionTicket": "ticket" } })),
                SESSION => (200, json!({ "result": { "authorizationHeader": "MCToken x" } })),
                MULTIPLAYER => (200, json!({ "result": { "signedToken": paper(json!({ "exp": 8_500_000_000u64 })) } })),
                _ => (200, json!({ "Token": "token" })),
            };
            self.asked.borrow_mut().push(ask);
            Ok(Reply { host: "pretend".into(), status, cookies: "uaid=1".into(), body: body.to_string() })
        }
    }

    impl Pretend {
        fn times(&self, url: &str) -> usize {
            self.asked.borrow().iter().filter(|a| a.url.starts_with(url)).count()
        }
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("bedrock-bot-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&folder);
        folder
    }

    #[tokio::test(start_paused = true)]
    async fn someone_signs_in_once_and_never_again() {
        let folder = folder("once");
        let key = Key::default();
        let shown = RefCell::new(Vec::new());
        let show = |code: Option<(&str, &str)>| shown.borrow_mut().push(code.map(|(page, code)| format!("{page} {code}")));
        let desk = |web| Desk { web, file: file_of("HelperBot", &folder), show, device: Device::default() };

        let first = Pretend::default();
        let papers = desk(&first).papers(&key).await.unwrap();
        assert_eq!((papers.name.as_str(), papers.chain.len(), papers.offline), ("Gamer Tag", 3, false));
        assert_eq!(papers.good_until, 8_000_000_000 - MARGIN);
        assert_eq!(*shown.borrow(), [Some("https://microsoft.com/link ABCD".into()), None]);
        assert!(first.asked.borrow().iter().any(|a| a.url.starts_with(TOKEN) && a.headers.contains(&("Cookie", "uaid=1".into()))));

        let second = Pretend::default();
        desk(&second).papers(&key).await.unwrap();
        assert_eq!((second.times(TOKEN), second.times(CODE)), (0, 0));

        // A day later it's renewed without anyone's help.
        let file = file_of("HelperBot", &folder);
        std::fs::write(&file, r#"{"token":{"access_token":"old","refresh_token":"r","expires_in":86400,"obtainedOn":1}}"#).unwrap();
        let third = Pretend { takes_old_grant: true, ..Pretend::default() };
        desk(&third).papers(&key).await.unwrap();
        assert_eq!((third.times(TOKEN), third.times(CODE)), (1, 0));
        assert!(std::fs::read_to_string(&file).unwrap().contains("next"));
        assert_eq!(shown.borrow().len(), 2);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn trouble_with_the_account_is_put_into_words() {
        let folder = folder("trouble");
        let web = Pretend { trouble: Some(2_148_916_233), ..Pretend::default() };
        let desk = Desk { web: &web, file: file_of("HelperBot", &folder), show: |_: Option<(&str, &str)>| {}, device: Device::default() };
        let Err(why) = desk.papers(&Key::default()).await else { panic!("that should not work") };
        assert!(why.to_string().contains("no Xbox profile"), "{why}");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn questions_to_xbox_are_signed() {
        let device = Device::default();
        let signed = super::super::identity::from_b64(&device.sign("/device/authenticate", "{}", 1_700_000_000)).unwrap();
        let time = 133_444_736_000_000_000u64.to_be_bytes();
        assert_eq!((&signed[..4], &signed[4..12], signed.len()), (&[0, 0, 0, 1][..], &time[..], 76));
        let text = [&[0, 0, 0, 1, 0][..], &time, b"\0POST\0/device/authenticate\0\0{}\0"].concat();
        device.key.verifying_key().verify(&text, &Signature::from_slice(&signed[12..]).unwrap()).unwrap();
    }

    /// Asks the real servers, as far as that goes without an account: they give out a code and accept our device.
    #[tokio::test]
    #[ignore = "needs the internet"]
    async fn microsoft_knows_what_we_want() {
        let web = Https::new();
        let ask = Ask::form(CODE, form(&[("scope", SCOPE), ("client_id", GAME), ("response_type", "device_code")]));
        let code: Code = good(&web.post(ask).await.unwrap()).unwrap().read().unwrap();
        assert!(code.verification_uri.starts_with("https://") && !code.user_code.is_empty());
        let desk = Desk { web, file: PathBuf::new(), show: |_: Option<(&str, &str)>| {}, device: Device::default() };
        assert!(desk.device_token().await.unwrap().len() > 100);
    }

    #[test]
    fn the_file_is_the_one_the_first_version_kept() {
        assert_eq!(file_of("HelperBot", Path::new("x")), Path::new("x").join("a0ec5f_live-cache.json"));
        assert_eq!(form(&[("scope", SCOPE)]), "scope=service%3A%3Auser.auth.xboxlive.com%3A%3AMBI_SSL");
    }
}
