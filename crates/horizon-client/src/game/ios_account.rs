//! iOS: the Microsoft account, signed in by the game itself. There is no launcher on iOS to hand
//! the game a session (docs/microsoft-account.md), so the app shows the system's sign-in sheet
//! (`ASWebAuthenticationSession`, horizon_threads::ios_webauth) over Microsoft's page, as the
//! Amethyst launcher does: the sheet hands back a `code`, which is exchanged for Microsoft
//! tokens, then Xbox Live, XSTS and the Minecraft services login.
//!
//! Only the Microsoft refresh token, the player's name and uuid are kept, in the app's own
//! `Library/Application Support/horizon/account.json` (not in Documents, which the Files app
//! shows), readable by its owner only. The Minecraft access token lives in memory.

use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

/// The Xbox Live Azure application of the old live.com sign-in flow (the one the Amethyst
/// launcher signs in with): personal Microsoft accounts, public client, approved for the
/// Minecraft services.
const CLIENT_ID: &str = "00000000402b5328";
const SCOPE: &str = "service::user.auth.xboxlive.com::MBI_SSL";
/// Microsoft's sign-in page: the code comes back to the system sheet's callback scheme.
const AUTHORIZE_URL: &str = "https://login.live.com/oauth20_authorize.srf?client_id=00000000402b5328&response_type=code&scope=service%3A%3Auser.auth.xboxlive.com%3A%3AMBI_SSL&redirect_url=https%3A%2F%2Flogin.live.com%2Foauth20_desktop.srf";
const TOKEN_URL: &str = "https://login.live.com/oauth20_token.srf";
const REDIRECT_URL: &str = "https://login.live.com/oauth20_desktop.srf";
/// The callback scheme the system sign-in sheet (`ASWebAuthenticationSession`) hands the code
/// back with (the scheme matches the client id).
pub const CALLBACK_SCHEME: &str = "ms-xal-00000000402b5328";
const XBL_URL: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS_URL: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MC_LOGIN_URL: &str = "https://api.minecraftservices.com/authentication/login_with_xbox";
const MC_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";
const MC_ENTITLEMENTS_URL: &str = "https://api.minecraftservices.com/entitlements/mcstore";

/// Seconds since the Unix epoch.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A signed-in player.
pub struct Signed {
    pub name: String,
    /// Without dashes.
    pub uuid: String,
    pub access_token: String,
    pub refresh_token: String,
    /// Where the Minecraft services token (`access_token`) stops being good,
    /// unix seconds: a token kept past that needs the sign-in chain again.
    pub expires_at: u64,
}

impl Signed {
    /// The session the game reads (`AuthSession::parse`).
    pub fn session_json(&self) -> String {
        json!({
            "name": self.name,
            "uuid": self.uuid,
            "access_token": self.access_token,
            "user_type": "msa",
        })
        .to_string()
    }
}

/// An account kept from a sign-in.
#[derive(Clone, Debug)]
pub struct Saved {
    pub name: String,
    /// Without dashes.
    pub uuid: String,
    refresh_token: String,
    /// The last Minecraft services token, kept with its expiry so the next
    /// start skips the Microsoft -> Xbox Live -> XSTS -> Minecraft round trips
    /// (the Amethyst launcher keeps the same). Empty or expired: sign in again.
    access_token: String,
    expires_at: u64,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .user_agent(&format!("Horizon/{} (iOS)", horizon_core::release::VERSION))
        .build()
}

/// The status and JSON body of an answer, whatever its status.
fn answer(result: Result<ureq::Response, ureq::Error>) -> Result<(u16, Value), String> {
    let response = match result {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return Err(format!("no connection to the sign-in service ({e})")),
    };
    let status = response.status();
    let text = response.into_string().unwrap_or_default();
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

fn post_form(url: &str, form: &[(&str, &str)]) -> Result<(u16, Value), String> {
    answer(agent().post(url).send_form(form))
}

fn post_json(url: &str, body: &Value) -> Result<(u16, Value), String> {
    answer(
        agent()
            .post(url)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json")
            .send_string(&body.to_string()),
    )
}

fn get_bearer(url: &str, token: &str) -> Result<(u16, Value), String> {
    answer(
        agent()
            .get(url)
            .set("Authorization", &format!("Bearer {token}"))
            .call(),
    )
}

fn oauth_error(body: &Value) -> String {
    body.get("error_description")
        .or_else(|| body.get("error"))
        .and_then(Value::as_str)
        .map(|s| s.lines().next().unwrap_or(s).to_owned())
        .unwrap_or_else(|| "unknown error".into())
}

fn text(body: &Value, key: &str) -> Option<String> {
    body.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// The address the system sign-in sheet opens.
pub fn authorize_url() -> &'static str {
    AUTHORIZE_URL
}

/// Percent-decodes `text` (`+` as a space).
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(value);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `name`'s value in the query of `url`.
fn query_param(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    let query = query.split('#').next().unwrap_or(query);
    query.split('&').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        (key == name).then(|| percent_decode(value))
    })
}

/// The account from the address the system sign-in sheet handed back: its `code` is exchanged
/// for Microsoft tokens, then the Xbox Live, XSTS and Minecraft services sign-ins.
pub fn finish_web(callback_url: &str) -> Result<Signed, String> {
    let Some(code) = query_param(callback_url, "code") else {
        let why = query_param(callback_url, "error_description")
            .or_else(|| query_param(callback_url, "error"))
            .unwrap_or_else(|| "the sign-in was cancelled".into());
        let why = why.lines().next().unwrap_or(&why).to_owned();
        return Err(format!("Microsoft sign-in failed: {why}"));
    };
    let (status, body) = post_form(
        TOKEN_URL,
        &[
            ("client_id", CLIENT_ID),
            ("code", &code),
            ("grant_type", "authorization_code"),
            ("redirect_url", REDIRECT_URL),
            ("scope", SCOPE),
        ],
    )?;
    if status != 200 {
        return Err(format!("Microsoft sign-in failed: {}", oauth_error(&body)));
    }
    let access = text(&body, "access_token").ok_or("Microsoft sent no access token")?;
    let refresh = text(&body, "refresh_token").ok_or("Microsoft sent no refresh token")?;
    minecraft(&access, refresh)
}

/// New Microsoft tokens for a kept refresh token.
fn refresh(refresh_token: &str) -> Result<(String, String), String> {
    let (status, body) = post_form(
        TOKEN_URL,
        &[
            ("client_id", CLIENT_ID),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("redirect_url", REDIRECT_URL),
            ("scope", SCOPE),
        ],
    )?;
    if status != 200 {
        return Err(format!("The saved sign-in expired: {}", oauth_error(&body)));
    }
    let access = text(&body, "access_token").ok_or("Microsoft sent no access token")?;
    let refresh = text(&body, "refresh_token").unwrap_or_else(|| refresh_token.to_owned());
    Ok((access, refresh))
}

/// Xbox Live, XSTS, then the Minecraft services: the Minecraft token and profile.
pub fn minecraft(msa_access: &str, refresh_token: String) -> Result<Signed, String> {
    let (status, xbl) = post_json(
        XBL_URL,
        &json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": msa_access,
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT",
        }),
    )?;
    if status != 200 {
        return Err(format!("Xbox Live refused the sign-in ({status})."));
    }
    let xbl_token = text(&xbl, "Token").ok_or("Xbox Live sent no token")?;
    let (status, xsts) = post_json(
        XSTS_URL,
        &json!({
            "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl_token] },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT",
        }),
    )?;
    if status == 401 {
        return Err(match xsts["XErr"].as_u64().unwrap_or(0) {
            2148916233 => "This Microsoft account has no Xbox profile: sign in at minecraft.net once.",
            2148916235 => "Xbox Live is not available in your country or region.",
            2148916236 | 2148916237 => "This account needs adult verification on the Xbox website.",
            2148916238 => "This is a child account: an adult must add it to a Microsoft family first.",
            _ => "Xbox Live refused the sign-in (XSTS).",
        }
        .into());
    }
    if status != 200 {
        return Err(format!("Xbox Live refused the sign-in (XSTS {status})."));
    }
    let xsts_token = text(&xsts, "Token").ok_or("Xbox Live sent no XSTS token")?;
    let uhs = xsts["DisplayClaims"]["xui"][0]["uhs"]
        .as_str()
        .ok_or("Xbox Live sent no user hash")?;
    let (status, login) = post_json(
        MC_LOGIN_URL,
        &json!({ "identityToken": format!("XBL3.0 x={uhs};{xsts_token}") }),
    )?;
    if status == 403 {
        return Err("The Minecraft services refused this app's sign-in (403).".into());
    }
    if status != 200 {
        return Err(format!("The Minecraft services refused the sign-in ({status})."));
    }
    let access_token = text(&login, "access_token").ok_or("Minecraft sent no access token")?;
    let expires_at = now() + login.get("expires_in").and_then(Value::as_u64).unwrap_or(0);
    let (status, profile) = get_bearer(MC_PROFILE_URL, &access_token)?;
    if status == 404 {
        let owns = get_bearer(MC_ENTITLEMENTS_URL, &access_token)
            .ok()
            .and_then(|(_, e)| e["items"].as_array().map(|a| !a.is_empty()))
            .unwrap_or(false);
        return Err(if owns {
            "Choose your Minecraft name at minecraft.net first."
        } else {
            "This Microsoft account does not own Minecraft: Java Edition."
        }
        .into());
    }
    if status != 200 {
        return Err(format!("The Minecraft profile could not be read ({status})."));
    }
    Ok(Signed {
        name: text(&profile, "name").ok_or("The Minecraft profile has no name")?,
        uuid: text(&profile, "id").ok_or("The Minecraft profile has no id")?,
        access_token,
        refresh_token,
        expires_at,
    })
}

/// Signs the kept account in again, without the player. A Minecraft token
/// still good on file starts the game at once; otherwise the whole chain runs.
pub fn resume(saved: &Saved) -> Result<Signed, String> {
    if !saved.access_token.is_empty() && saved.expires_at > now() + 60 {
        log::info!("Horizon iOS: using the kept sign-in of {}", saved.name);
        return Ok(Signed {
            name: saved.name.clone(),
            uuid: saved.uuid.clone(),
            access_token: saved.access_token.clone(),
            refresh_token: saved.refresh_token.clone(),
            expires_at: saved.expires_at,
        });
    }
    let (access, refresh_token) = refresh(&saved.refresh_token)?;
    minecraft(&access, refresh_token)
}

fn dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/horizon"))
}

/// The accounts, the one played last first.
fn file() -> Option<PathBuf> {
    Some(dir()?.join("accounts.json"))
}

/// The one account the first builds kept.
fn old_file() -> Option<PathBuf> {
    Some(dir()?.join("account.json"))
}

fn parse(entry: &Value) -> Option<Saved> {
    Some(Saved {
        name: text(entry, "name")?,
        uuid: text(entry, "uuid").unwrap_or_default(),
        refresh_token: text(entry, "refresh_token")?,
        access_token: text(entry, "access_token").unwrap_or_default(),
        expires_at: entry.get("expires_at").and_then(Value::as_u64).unwrap_or(0),
    })
}

/// The saved accounts, the one played last first. An account kept by an earlier build is one.
pub fn saved() -> Vec<Saved> {
    let read = |path: Option<PathBuf>| -> Option<Value> {
        serde_json::from_str(&std::fs::read_to_string(path?).ok()?).ok()
    };
    if let Some(body) = read(file()) {
        return body["accounts"]
            .as_array()
            .map(|list| list.iter().filter_map(parse).collect())
            .unwrap_or_default();
    }
    read(old_file()).as_ref().and_then(parse).into_iter().collect()
}

fn write(accounts: &[Saved]) {
    let Some(path) = file() else {
        return;
    };
    let list: Vec<Value> = accounts
        .iter()
        .map(|a| {
            json!({
                "name": a.name,
                "uuid": a.uuid,
                "refresh_token": a.refresh_token,
                "access_token": a.access_token,
                "expires_at": a.expires_at,
            })
        })
        .collect();
    let body = json!({ "accounts": list }).to_string();
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            use std::io::Write;
            #[cfg(unix)]
            use std::os::unix::fs::OpenOptionsExt;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            options.mode(0o600);
            options.open(&path)?.write_all(body.as_bytes())
        });
    match written {
        Ok(()) => {
            if let Some(old) = old_file() {
                let _ = std::fs::remove_file(old);
            }
        }
        Err(e) => log::warn!("Horizon: the accounts could not be kept for the next start: {e}"),
    }
}

/// Keeps a signed-in account for the next starts, first in the list.
pub fn save(signed: &Signed) {
    let mut accounts = saved();
    accounts.retain(|a| a.uuid != signed.uuid && a.name != signed.name);
    accounts.insert(
        0,
        Saved {
            name: signed.name.clone(),
            uuid: signed.uuid.clone(),
            refresh_token: signed.refresh_token.clone(),
            access_token: signed.access_token.clone(),
            expires_at: signed.expires_at,
        },
    );
    write(&accounts);
}

/// Forgets a saved account (signed out, or its sign-in no longer works).
pub fn forget(account: &Saved) {
    let mut accounts = saved();
    accounts.retain(|a| !(a.uuid == account.uuid && a.name == account.name));
    write(&accounts);
}
