use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};

use crate::config::DeostoneConfig;
use crate::downloader::DataLayout;
use crate::error::{LaunchError, Result};

pub const MSA_CLIENT_ID_ENV: &str = "DEOSTONE_MSA_CLIENT_ID";

const MSA_DEVICE_CODE_URL: &str =
    "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const MSA_TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const XBL_AUTH_URL: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS_AUTH_URL: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MC_LOGIN_XBOX_URL: &str = "https://api.minecraftservices.com/authentication/login_with_xbox";
const MC_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";
const MSA_SCOPE: &str = "XboxLive.signin offline_access";

/// Account authentication kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    Offline,
    Microsoft,
}

/// A saved launcher account (`Offline` or `Microsoft`).
///
/// Sensitive tokens are redacted in [`fmt::Debug`] so they are never leaked to logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedAccount {
    pub id: String,
    pub kind: AccountKind,
    pub username: String,
    pub uuid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msa_refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mc_access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mc_token_expires_at: Option<u64>,
}

impl fmt::Debug for SavedAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedAccount")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("username", &self.username)
            .field("uuid", &self.uuid)
            .field(
                "msa_refresh_token",
                &self.msa_refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "mc_access_token",
                &self.mc_access_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("mc_token_expires_at", &self.mc_token_expires_at)
            .finish()
    }
}

impl SavedAccount {
    /// Creates an offline account entry with a deterministic RFC 4122 v3 UUID.
    pub fn offline(username: &str) -> Self {
        let trimmed = username.trim();
        let name = if trimmed.is_empty() { "Player" } else { trimmed };
        Self {
            id: format!("offline:{}", name.to_ascii_lowercase()),
            kind: AccountKind::Offline,
            username: name.to_string(),
            uuid: offline_player_uuid(name),
            msa_refresh_token: None,
            mc_access_token: None,
            mc_token_expires_at: None,
        }
    }

    /// Returns `true` if this Microsoft account's Minecraft access token is still valid
    /// with at least 120 seconds of margin.
    pub fn has_valid_mc_token(&self, now_unix: u64) -> bool {
        self.kind == AccountKind::Microsoft
            && self
                .mc_access_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty())
            && self
                .mc_token_expires_at
                .is_some_and(|exp| exp > now_unix.saturating_add(120))
    }

    /// Returns the display label shown in the launcher UI.
    pub fn display_label(&self) -> String {
        match self.kind {
            AccountKind::Offline => format!("{} (Offline)", self.username),
            AccountKind::Microsoft => format!("{} (Microsoft)", self.username),
        }
    }
}

/// Persisted multi-account store stored at `<data_dir>/accounts.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountsStore {
    pub active_account_id: Option<String>,
    pub accounts: Vec<SavedAccount>,
}

impl AccountsStore {
    /// Returns the currently selected account, or the first saved account if `active_account_id`
    /// is unset or stale.
    pub fn active_account(&self) -> Option<&SavedAccount> {
        if let Some(id) = self.active_account_id.as_deref() {
            if let Some(found) = self.accounts.iter().find(|a| a.id == id) {
                return Some(found);
            }
        }
        self.accounts.first()
    }

    /// Ensures the store has at least one account, migrating `default_username` if empty.
    pub fn ensure_default_offline(&mut self, default_username: &str) {
        if self.accounts.is_empty() {
            let acc = SavedAccount::offline(default_username);
            self.active_account_id = Some(acc.id.clone());
            self.accounts.push(acc);
        } else if self.active_account().is_none() {
            self.active_account_id = self.accounts.first().map(|a| a.id.clone());
        }
    }

    /// Adds or updates an offline account and marks it active.
    pub fn upsert_offline(&mut self, username: &str) -> SavedAccount {
        let acc = SavedAccount::offline(username);
        if let Some(existing) = self.accounts.iter_mut().find(|a| a.id == acc.id) {
            *existing = acc.clone();
        } else {
            self.accounts.push(acc.clone());
        }
        self.active_account_id = Some(acc.id.clone());
        acc
    }

    /// Adds or updates a Microsoft account and marks it active.
    pub fn upsert_microsoft(
        &mut self,
        username: &str,
        uuid: &str,
        refresh_token: String,
        access_token: String,
        expires_in_secs: u64,
    ) -> SavedAccount {
        let dashed_uuid = format_dashed_uuid(uuid);
        let id = format!("msa:{}", dashed_uuid.to_ascii_lowercase());
        let expires_at = unix_now_secs().saturating_add(expires_in_secs);
        let acc = SavedAccount {
            id: id.clone(),
            kind: AccountKind::Microsoft,
            username: username.to_string(),
            uuid: dashed_uuid,
            msa_refresh_token: Some(refresh_token),
            mc_access_token: Some(access_token),
            mc_token_expires_at: Some(expires_at),
        };
        if let Some(existing) = self.accounts.iter_mut().find(|a| a.id == id) {
            *existing = acc.clone();
        } else {
            self.accounts.push(acc.clone());
        }
        self.active_account_id = Some(id);
        acc
    }

    /// Removes an account by ID and updates `active_account_id` if needed.
    pub fn remove_account(&mut self, id: &str) {
        self.accounts.retain(|a| a.id != id);
        if self.active_account_id.as_deref() == Some(id) {
            self.active_account_id = self.accounts.first().map(|a| a.id.clone());
        }
    }
}

/// Returns `<data_dir>/accounts.json`.
pub fn accounts_path(layout: &DataLayout) -> PathBuf {
    layout.root.join("accounts.json")
}

/// Loads `<data_dir>/accounts.json`, returning an empty store if missing or invalid.
pub fn load_accounts(layout: &DataLayout) -> AccountsStore {
    let path = accounts_path(layout);
    let Ok(bytes) = fs::read(&path) else {
        return AccountsStore::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Persists [`AccountsStore`] atomically to `<data_dir>/accounts.json`.
pub fn save_accounts(layout: &DataLayout, store: &AccountsStore) -> Result<()> {
    fs::create_dir_all(&layout.root).map_err(|e| {
        LaunchError::io(
            format!("failed to create accounts directory {}", layout.root.display()),
            e,
        )
    })?;
    let path = accounts_path(layout);
    let json = serde_json::to_vec_pretty(store)
        .map_err(|e| LaunchError::json("failed to serialize accounts.json", e))?;
    let tmp = path.with_extension("json.part");
    fs::write(&tmp, json)
        .map_err(|e| LaunchError::io(format!("failed to write {}", tmp.display()), e))?;
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, &path)
        .map_err(|e| LaunchError::io(format!("failed to save {}", path.display()), e))?;
    Ok(())
}

/// Resolves the Azure App Client ID from `DEOSTONE_MSA_CLIENT_ID` or `config.json` (`msa_client_id`).
pub fn resolve_msa_client_id(config: &DeostoneConfig) -> Result<String> {
    if let Ok(env_val) = std::env::var(MSA_CLIENT_ID_ENV) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Some(cfg_val) = config.msa_client_id.as_deref() {
        let trimmed = cfg_val.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    Err(LaunchError::Other(format!(
        "Microsoft sign-in requires an Azure App Client ID. Set {MSA_CLIENT_ID_ENV} or add \"msa_client_id\" to config.json."
    )))
}

/// Response from Microsoft OAuth2 Device Code endpoint.
#[derive(Debug, Clone, Deserialize)]
pub struct DeviceCodeResponse {
    pub user_code: String,
    pub device_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    #[serde(default = "default_poll_interval")]
    pub interval: u64,
    #[serde(default)]
    pub message: Option<String>,
}

fn default_poll_interval() -> u64 {
    5
}

/// Response from Microsoft OAuth2 token endpoint.
#[derive(Clone, Deserialize)]
pub struct MsaTokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default = "default_token_expires")]
    pub expires_in: u64,
}

impl fmt::Debug for MsaTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MsaTokenResponse")
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_in", &self.expires_in)
            .finish()
    }
}

fn default_token_expires() -> u64 {
    3600
}

#[derive(Deserialize)]
struct MsaTokenErrorResponse {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct XboxAuthResponse {
    token: String,
    display_claims: XboxDisplayClaims,
}

#[derive(Deserialize)]
struct XboxDisplayClaims {
    xui: Vec<XboxXuiClaim>,
}

#[derive(Deserialize)]
struct XboxXuiClaim {
    uhs: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct XstsErrorResponse {
    #[serde(default)]
    x_err: Option<u64>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize)]
struct MinecraftXboxLoginResponse {
    access_token: String,
    #[serde(default = "default_mc_expires")]
    expires_in: u64,
}

fn default_mc_expires() -> u64 {
    86_400
}

#[derive(Deserialize)]
struct MinecraftProfileResponse {
    id: String,
    name: String,
}

/// Authenticated Minecraft Services session returned by [`complete_msa_to_minecraft`].
#[derive(Clone)]
pub struct MinecraftAuthSession {
    pub username: String,
    pub uuid: String,
    pub access_token: String,
    pub expires_in: u64,
}

impl fmt::Debug for MinecraftAuthSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MinecraftAuthSession")
            .field("username", &self.username)
            .field("uuid", &self.uuid)
            .field("access_token", &"[REDACTED]")
            .field("expires_in", &self.expires_in)
            .finish()
    }
}

/// Maps Xbox XSTS `XErr` codes to user-friendly error messages.
pub fn map_xsts_error(xerr: u64) -> String {
    match xerr {
        2148916233 => {
            "This Microsoft account does not have an Xbox profile. Create an Xbox profile at xbox.com and try again.".to_string()
        }
        2148916235 => "Xbox Live is not available in your country or region.".to_string(),
        2148916236 | 2148916237 => {
            "This Microsoft account requires adult verification on Xbox Live.".to_string()
        }
        2148916238 => {
            "This account belongs to an underage user and must be added to a Microsoft Family by an adult.".to_string()
        }
        other => format!("Xbox XSTS authorization failed (code {other})."),
    }
}

/// Step 1: Requests a Microsoft OAuth2 device code (`XboxLive.signin offline_access`).
pub async fn request_device_code(
    client: &reqwest::Client,
    client_id: &str,
) -> Result<DeviceCodeResponse> {
    let resp = client
        .post(MSA_DEVICE_CODE_URL)
        .form(&[("client_id", client_id), ("scope", MSA_SCOPE)])
        .send()
        .await
        .map_err(|e| LaunchError::http("failed to request Microsoft device code", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(LaunchError::Other(format!(
            "Microsoft device code request failed ({status}): {body}"
        )));
    }

    resp.json::<DeviceCodeResponse>()
        .await
        .map_err(|e| LaunchError::http("failed to parse Microsoft device code response", e))
}

/// Step 2: Polls Microsoft OAuth2 token endpoint until the user completes sign-in or the code expires.
pub async fn poll_device_code_token(
    client: &reqwest::Client,
    client_id: &str,
    device_code: &str,
    interval_secs: u64,
    expires_in_secs: u64,
) -> Result<MsaTokenResponse> {
    let mut interval = interval_secs.max(1);
    let deadline = Instant::now() + Duration::from_secs(expires_in_secs.max(30));

    loop {
        if Instant::now() >= deadline {
            return Err(LaunchError::Other(
                "Microsoft sign-in timed out before completion. Please try again.".to_string(),
            ));
        }

        tokio::time::sleep(Duration::from_secs(interval)).await;

        let resp = client
            .post(MSA_TOKEN_URL)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", client_id),
                ("device_code", device_code),
            ])
            .send()
            .await
            .map_err(|e| LaunchError::http("failed to poll Microsoft token endpoint", e))?;

        if resp.status().is_success() {
            return resp
                .json::<MsaTokenResponse>()
                .await
                .map_err(|e| LaunchError::http("failed to parse Microsoft token response", e));
        }

        let status = resp.status();
        let err_body = resp.text().await.unwrap_or_default();
        if let Ok(parsed) = serde_json::from_str::<MsaTokenErrorResponse>(&err_body) {
            match parsed.error.as_str() {
                "authorization_pending" => continue,
                "slow_down" => {
                    interval = interval.saturating_add(5);
                    continue;
                }
                "expired_token" => {
                    return Err(LaunchError::Other(
                        "Microsoft device code expired. Please try again.".to_string(),
                    ));
                }
                "access_denied" => {
                    return Err(LaunchError::Other(
                        "Microsoft sign-in was cancelled or denied.".to_string(),
                    ));
                }
                other => {
                    let detail = parsed.error_description.unwrap_or_default();
                    return Err(LaunchError::Other(format!(
                        "Microsoft sign-in error ({other}): {detail}"
                    )));
                }
            }
        }

        return Err(LaunchError::Other(format!(
            "Microsoft token polling failed ({status})."
        )));
    }
}

/// Step 3: Refreshes an existing Microsoft OAuth2 token using `refresh_token`.
pub async fn refresh_msa_token(
    client: &reqwest::Client,
    client_id: &str,
    refresh_token: &str,
) -> Result<MsaTokenResponse> {
    let resp = client
        .post(MSA_TOKEN_URL)
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
            ("scope", MSA_SCOPE),
        ])
        .send()
        .await
        .map_err(|e| LaunchError::http("failed to refresh Microsoft token", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        return Err(LaunchError::Other(format!(
            "Microsoft session expired ({status}). Please sign in again."
        )));
    }

    resp.json::<MsaTokenResponse>()
        .await
        .map_err(|e| LaunchError::http("failed to parse refreshed Microsoft token", e))
}

/// Step 4: Exchanges a Microsoft OAuth access token through Xbox Live -> XSTS -> Minecraft Services
/// and fetches the player's Minecraft Java Edition profile (`uuid` + `username`).
pub async fn complete_msa_to_minecraft(
    client: &reqwest::Client,
    msa_access_token: &str,
) -> Result<MinecraftAuthSession> {
    // 4a. Xbox Live User Authenticate
    let xbl_payload = serde_json::json!({
        "Properties": {
            "AuthMethod": "RPS",
            "SiteName": "user.auth.xboxlive.com",
            "RpsTicket": format!("d={msa_access_token}"),
        },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT",
    });

    let xbl_resp = client
        .post(XBL_AUTH_URL)
        .json(&xbl_payload)
        .send()
        .await
        .map_err(|e| LaunchError::http("Xbox Live authentication request failed", e))?;
    if !xbl_resp.status().is_success() {
        let status = xbl_resp.status();
        return Err(LaunchError::Other(format!(
            "Xbox Live authentication failed ({status})."
        )));
    }
    let xbl: XboxAuthResponse = xbl_resp
        .json()
        .await
        .map_err(|e| LaunchError::http("failed to parse Xbox Live response", e))?;
    let xbl_uhs = xbl
        .display_claims
        .xui
        .first()
        .map(|c| c.uhs.clone())
        .ok_or_else(|| LaunchError::MissingField("Xbox Live uhs claim".to_string()))?;

    // 4b. XSTS Authorize
    let xsts_payload = serde_json::json!({
        "Properties": {
            "SandboxId": "RETAIL",
            "UserTokens": [xbl.token],
        },
        "RelyingParty": "rp://api.minecraftservices.com/",
        "TokenType": "JWT",
    });

    let xsts_resp = client
        .post(XSTS_AUTH_URL)
        .json(&xsts_payload)
        .send()
        .await
        .map_err(|e| LaunchError::http("Xbox XSTS authorization request failed", e))?;
    if !xsts_resp.status().is_success() {
        let status = xsts_resp.status();
        let body = xsts_resp.text().await.unwrap_or_default();
        if let Ok(xsts_err) = serde_json::from_str::<XstsErrorResponse>(&body) {
            if let Some(code) = xsts_err.x_err {
                return Err(LaunchError::Other(map_xsts_error(code)));
            }
            if let Some(msg) = xsts_err.message {
                return Err(LaunchError::Other(format!(
                    "Xbox XSTS authorization failed ({status}): {msg}"
                )));
            }
        }
        return Err(LaunchError::Other(format!(
            "Xbox XSTS authorization failed ({status})."
        )));
    }
    let xsts: XboxAuthResponse = xsts_resp
        .json()
        .await
        .map_err(|e| LaunchError::http("failed to parse XSTS response", e))?;
    let xsts_uhs = xsts
        .display_claims
        .xui
        .first()
        .map(|c| c.uhs.as_str())
        .unwrap_or(xbl_uhs.as_str());

    // 4c. Minecraft Services login_with_xbox
    let mc_login_payload = serde_json::json!({
        "identityToken": format!("XBL3.0 x={xsts_uhs};{}", xsts.token),
    });
    let mc_login_resp = client
        .post(MC_LOGIN_XBOX_URL)
        .json(&mc_login_payload)
        .send()
        .await
        .map_err(|e| LaunchError::http("Minecraft Services login request failed", e))?;
    if !mc_login_resp.status().is_success() {
        let status = mc_login_resp.status();
        return Err(LaunchError::Other(format!(
            "Minecraft Services login failed ({status})."
        )));
    }
    let mc_login: MinecraftXboxLoginResponse = mc_login_resp
        .json()
        .await
        .map_err(|e| LaunchError::http("failed to parse Minecraft login response", e))?;

    // 4d. Minecraft Profile
    let profile_resp = client
        .get(MC_PROFILE_URL)
        .bearer_auth(&mc_login.access_token)
        .send()
        .await
        .map_err(|e| LaunchError::http("Minecraft profile request failed", e))?;
    if profile_resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(LaunchError::Other(
            "This Microsoft account does not own Minecraft: Java Edition.".to_string(),
        ));
    }
    if !profile_resp.status().is_success() {
        let status = profile_resp.status();
        return Err(LaunchError::Other(format!(
            "Failed to fetch Minecraft profile ({status})."
        )));
    }
    let profile: MinecraftProfileResponse = profile_resp
        .json()
        .await
        .map_err(|e| LaunchError::http("failed to parse Minecraft profile", e))?;

    Ok(MinecraftAuthSession {
        username: profile.name,
        uuid: format_dashed_uuid(&profile.id),
        access_token: mc_login.access_token,
        expires_in: mc_login.expires_in,
    })
}

/// Builds the shared HTTP client used for Microsoft/Xbox/Minecraft authentication.
pub fn msa_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("deostone-launcher")
        .build()
        .map_err(|e| LaunchError::http("failed to build HTTP client", e))
}

/// Ensures a [`SavedAccount`] has a valid Minecraft session, refreshing via Microsoft OAuth2
/// if needed and persisting the updated token in `<data_dir>/accounts.json`.
pub async fn ensure_valid_minecraft_session(
    layout: &DataLayout,
    config: &DeostoneConfig,
    account: &SavedAccount,
) -> Result<SavedAccount> {
    if account.kind == AccountKind::Offline {
        return Ok(SavedAccount::offline(&account.username));
    }

    if account.has_valid_mc_token(unix_now_secs()) {
        return Ok(account.clone());
    }

    let refresh_tok = account
        .msa_refresh_token
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            LaunchError::Other(
                "Microsoft account is missing a refresh token. Please sign in again.".to_string(),
            )
        })?;

    let client_id = resolve_msa_client_id(config)?;
    let client = msa_http_client()?;

    let msa = refresh_msa_token(&client, &client_id, refresh_tok).await?;
    let next_refresh = msa
        .refresh_token
        .unwrap_or_else(|| refresh_tok.to_string());
    let mc = complete_msa_to_minecraft(&client, &msa.access_token).await?;

    let mut store = load_accounts(layout);
    let updated = store.upsert_microsoft(
        &mc.username,
        &mc.uuid,
        next_refresh,
        mc.access_token,
        mc.expires_in,
    );
    save_accounts(layout, &store)?;
    Ok(updated)
}

/// Synchronous wrapper around [`ensure_valid_minecraft_session`].
/// Returns `true` when `err` indicates a network/transport reachability failure
/// (offline host, DNS failure, timeout, connection refused) rather than invalid
/// credentials or an explicit auth server rejection.
pub fn is_network_offline_error(err: &LaunchError) -> bool {
    match err {
        LaunchError::Http { source, .. } => {
            // `reqwest::Error::status()` is `Some(...)` only when the server actually responded
            // with an HTTP status code; transport/DNS/connect/timeout failures have `None`.
            source.status().is_none()
                && (source.is_connect() || source.is_timeout() || source.is_request())
        }
        _ => false,
    }
}

/// Outcome of validating a Minecraft session with automatic offline fallback detection.
#[derive(Debug, Clone)]
pub enum AuthRefreshOutcome {
    /// Account is ready to launch (either valid MSA session or already offline).
    Valid(SavedAccount),
    /// Microsoft token refresh failed because auth servers are unreachable; caller may
    /// seamlessly launch using `cached_offline`.
    OfflineFallbackAvailable {
        cached_offline: SavedAccount,
        reason: String,
    },
}

/// Validates a Minecraft session and, if Microsoft auth refresh fails due to a network/offline
/// error (not invalid credentials), returns [`AuthRefreshOutcome::OfflineFallbackAvailable`]
/// with the cached offline profile.
pub async fn ensure_valid_minecraft_session_with_offline_fallback(
    layout: &DataLayout,
    config: &DeostoneConfig,
    account: &SavedAccount,
) -> Result<AuthRefreshOutcome> {
    match ensure_valid_minecraft_session(layout, config, account).await {
        Ok(valid) => Ok(AuthRefreshOutcome::Valid(valid)),
        Err(err) if account.kind == AccountKind::Microsoft && is_network_offline_error(&err) => {
            Ok(AuthRefreshOutcome::OfflineFallbackAvailable {
                cached_offline: SavedAccount::offline(&account.username),
                reason: err.to_string(),
            })
        }
        Err(err) => Err(err),
    }
}

pub fn ensure_valid_minecraft_session_with_offline_fallback_blocking(
    layout: &DataLayout,
    config: &DeostoneConfig,
    account: &SavedAccount,
) -> Result<AuthRefreshOutcome> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| LaunchError::io("failed to create tokio runtime", e))?;
    rt.block_on(ensure_valid_minecraft_session_with_offline_fallback(
        layout, config, account,
    ))
}

pub fn ensure_valid_minecraft_session_blocking(
    layout: &DataLayout,
    config: &DeostoneConfig,
    account: &SavedAccount,
) -> Result<SavedAccount> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| LaunchError::io("failed to create tokio runtime", e))?;
    rt.block_on(ensure_valid_minecraft_session(layout, config, account))
}

/// Redacts `--accessToken <value>` in game argument lists for safe debug/log output.
pub fn redact_game_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut redact_next = false;
    for arg in args {
        if redact_next {
            out.push("[REDACTED]".to_string());
            redact_next = false;
        } else {
            if arg == "--accessToken" {
                redact_next = true;
            }
            out.push(arg.clone());
        }
    }
    out
}

/// Formats a 32-character hex UUID into dashed `8-4-4-4-12` form if not already dashed.
pub fn format_dashed_uuid(raw: &str) -> String {
    let clean: String = raw.chars().filter(|c| *c != '-').collect();
    if clean.len() == 32 {
        format!(
            "{}-{}-{}-{}-{}",
            &clean[0..8],
            &clean[8..12],
            &clean[12..16],
            &clean[16..20],
            &clean[20..32]
        )
    } else {
        raw.to_string()
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Computes the deterministic RFC 4122 Version 3 offline UUID matching Java's
/// `UUID.nameUUIDFromBytes(("OfflinePlayer:" + username).as_bytes())`.
pub fn offline_player_uuid(username: &str) -> String {
    let input = format!("OfflinePlayer:{username}");
    let mut hasher = Md5::new();
    hasher.update(input.as_bytes());
    let mut bytes: [u8; 16] = hasher.finalize().into();

    // RFC 4122 Section 4.3: set version to 3 (0x30) and variant to 2 (0x80).
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;

    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}
