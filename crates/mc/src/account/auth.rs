use log::debug;
use reqwest::Client;
use serde_json::{Value, json};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use utils::http_client;

use super::account::{Account, AccountType};

const CLIENT_ID: &str = "866440ab-2174-4ff6-8624-290608ac9bdb";
const AUTH_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_POLL_INTERVAL_SECS: u64 = 5;
const DEFAULT_MC_TOKEN_TTL_SECS: u64 = 86_400;

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("Authorization is still pending")]
    AuthorizationPending,
    #[error("Failed to deserialize authentication response: {0}")]
    DeserializationError(#[from] serde_json::Error),
    #[error("OAuth device code has expired")]
    ExpiredToken,
    #[error("Invalid username or password")]
    InvalidCredentials,
    #[error("Invalid authentication server URL")]
    InvalidServerUrl,
    #[error("Authentication response is missing `{0}`")]
    MissingField(&'static str),
    #[error("No Minecraft character profile found on this account")]
    NoProfile,
    #[error("Authentication request failed: {0}")]
    ReqwestError(#[from] reqwest::Error),
    #[error("Authentication server rejected the request: {0}")]
    ServerRejected(String),
    #[error("Authorization server requested slower polling")]
    SlowDown,
}

pub enum AuthPollAction {
    /// 已完成的步数（共5步）
    Continue(u8),
    Done(Account),
}

enum AuthState {
    Init,
    OAuth(String),        // Microsoft access token
    Xbox(String),         // Xbox token
    Xsts(String, String), // XSTS token and user hash
    MC(String, u64),      // Minecraft access token and expires_at (unix secs)
    Done(Account),        // Account
}

pub struct AuthSession {
    client: Client,
    client_id: String,
    refresh_token: Option<String>,
    device_code: String,
    interval_secs: u64,
    state: AuthState,
}

impl AuthSession {
    pub fn new(client: Client, client_id: String, device_code: String) -> Self {
        Self::with_interval(client, client_id, device_code, DEFAULT_POLL_INTERVAL_SECS)
    }

    pub fn with_interval(
        client: Client,
        client_id: String,
        device_code: String,
        interval_secs: u64,
    ) -> Self {
        Self {
            client,
            client_id,
            refresh_token: None,
            device_code,
            interval_secs: interval_secs.max(1),
            state: AuthState::Init,
        }
    }

    pub fn interval_secs(&self) -> u64 {
        self.interval_secs
    }

    pub fn bump_interval(&mut self) {
        self.interval_secs = self.interval_secs.saturating_add(5);
    }

    pub fn from_ms_access_token(
        client: Client,
        client_id: String,
        ms_access_token: String,
        refresh_token: String,
    ) -> Self {
        Self {
            client,
            client_id,
            refresh_token: Some(refresh_token),
            device_code: String::new(),
            interval_secs: DEFAULT_POLL_INTERVAL_SECS,
            state: AuthState::OAuth(ms_access_token),
        }
    }

    pub async fn poll(&mut self) -> Result<AuthPollAction, AuthError> {
        match &self.state {
            AuthState::Init => {
                let (ms_access_token, refresh_token) =
                    Self::oauth(&self.client, &self.client_id, &self.device_code).await?;
                self.refresh_token = Some(refresh_token);
                self.state = AuthState::OAuth(ms_access_token);
                Ok(AuthPollAction::Continue(1))
            }
            AuthState::OAuth(ms_access_token) => {
                let xbox_token = Self::xbox(&self.client, ms_access_token).await?;
                self.state = AuthState::Xbox(xbox_token);
                Ok(AuthPollAction::Continue(2))
            }
            AuthState::Xbox(xbox_token) => {
                let (xsts_token, uhs) = Self::xsts(&self.client, xbox_token).await?;
                self.state = AuthState::Xsts(xsts_token, uhs);
                Ok(AuthPollAction::Continue(3))
            }
            AuthState::Xsts(xsts_token, uhs) => {
                let (access_token, expires_at) = Self::mc(&self.client, xsts_token, uhs).await?;
                self.state = AuthState::MC(access_token, expires_at);
                Ok(AuthPollAction::Continue(4))
            }
            AuthState::MC(access_token, _) => {
                let (user_name, uuid) = Self::profile(&self.client, access_token).await?;
                let refresh_token = self
                    .refresh_token
                    .take()
                    .ok_or(AuthError::MissingField("refresh_token"))?;
                let (access_token, expires_at) =
                    match std::mem::replace(&mut self.state, AuthState::Init) {
                        AuthState::MC(token, expires_at) => (token, expires_at),
                        _ => unreachable!(),
                    };
                let account = Account {
                    access_token,
                    account_type: AccountType::MSA,
                    auth_server: String::new(),
                    client_token: String::new(),
                    expires_at,
                    prefetched_metadata: String::new(),
                    refresh_token,
                    uuid,
                    user_name,
                };
                self.state = AuthState::Done(account.clone());
                Ok(AuthPollAction::Done(account))
            }
            AuthState::Done(account) => Ok(AuthPollAction::Done(account.clone())),
        }
    }

    async fn oauth(
        client: &Client,
        client_id: &str,
        device_code: &str,
    ) -> Result<(String, String), AuthError> {
        debug!("Start oauth");

        let params = [
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", client_id),
            ("device_code", device_code),
        ];

        let res = client
            .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
            .timeout(AUTH_TIMEOUT)
            .form(&params)
            .send()
            .await?;

        let json = serde_json::from_str::<Value>(&res.text().await?)?;
        if let Some(error) = json["error"].as_str() {
            match error {
                "authorization_pending" => return Err(AuthError::AuthorizationPending),
                "slow_down" => return Err(AuthError::SlowDown),
                "expired_token" => return Err(AuthError::ExpiredToken),
                _ => {}
            }
        }
        let ms_access_token = json["access_token"]
            .as_str()
            .ok_or(AuthError::MissingField("access_token"))?
            .to_string();
        let refresh_token = json["refresh_token"]
            .as_str()
            .ok_or(AuthError::MissingField("refresh_token"))?
            .to_string();

        debug!("Finish oauth");
        Ok((ms_access_token, refresh_token))
    }

    async fn xbox(client: &Client, refresh_token: &str) -> Result<String, AuthError> {
        debug!("Start xbox");

        let send_json = json!(
            {
                "Properties": {
                    "AuthMethod": "RPS",
                    "SiteName": "user.auth.xboxlive.com",
                    "RpsTicket": format!("d={refresh_token}")
                },
                "RelyingParty": "http://auth.xboxlive.com",
                "TokenType": "JWT"
            }
        );

        let res = client
            .post("https://user.auth.xboxlive.com/user/authenticate")
            .timeout(AUTH_TIMEOUT)
            .json(&send_json)
            .send()
            .await?;

        let recv_json = serde_json::from_str::<Value>(&res.text().await?)?;
        let xbox_token = recv_json["Token"]
            .as_str()
            .ok_or(AuthError::MissingField("Token"))?;

        debug!("Finish xbox");
        Ok(xbox_token.to_string())
    }

    async fn xsts(client: &Client, xbox_token: &str) -> Result<(String, String), AuthError> {
        debug!("Start xsts");

        let send_json = json!(
            {
                "Properties": {
                    "SandboxId": "RETAIL",
                    "UserTokens": [ xbox_token ]
                },
                "RelyingParty": "rp://api.minecraftservices.com/",
                "TokenType": "JWT"
            }
        );

        let res = client
            .post("https://xsts.auth.xboxlive.com/xsts/authorize")
            .timeout(AUTH_TIMEOUT)
            .json(&send_json)
            .send()
            .await?;

        let recv_json = serde_json::from_str::<Value>(&res.text().await?)?;
        let xsts_token = recv_json["Token"]
            .as_str()
            .ok_or(AuthError::MissingField("Token"))?;
        let uhs = recv_json["DisplayClaims"]["xui"][0]["uhs"]
            .as_str()
            .ok_or(AuthError::MissingField("uhs"))?;

        debug!("Finish xsts");
        Ok((xsts_token.to_string(), uhs.to_string()))
    }

    async fn mc(client: &Client, xsts_token: &str, uhs: &str) -> Result<(String, u64), AuthError> {
        debug!("Start mc");

        let send_json = json!({"identityToken": format!("XBL3.0 x={uhs};{xsts_token}")});

        let res = client
            .post("https://api.minecraftservices.com/authentication/login_with_xbox")
            .timeout(AUTH_TIMEOUT)
            .json(&send_json)
            .send()
            .await?;

        let recv_json = serde_json::from_str::<Value>(&res.text().await?)?;
        let access_token = recv_json["access_token"]
            .as_str()
            .ok_or(AuthError::MissingField("access_token"))?
            .to_string();
        let expires_in = recv_json["expires_in"]
            .as_u64()
            .unwrap_or(DEFAULT_MC_TOKEN_TTL_SECS);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let expires_at = now.saturating_add(expires_in);

        debug!("Finish mc");
        Ok((access_token, expires_at))
    }

    async fn profile(client: &Client, access_token: &str) -> Result<(String, String), AuthError> {
        debug!("Start profile");

        let res = client
            .get("https://api.minecraftservices.com/minecraft/profile")
            .timeout(AUTH_TIMEOUT)
            .bearer_auth(access_token)
            .send()
            .await?;

        let recv_json = serde_json::from_str::<Value>(&res.text().await?)?;
        let username = recv_json["name"]
            .as_str()
            .ok_or(AuthError::MissingField("name"))?;
        let uuid = recv_json["id"]
            .as_str()
            .ok_or(AuthError::MissingField("id"))?;

        debug!("Finish profile");
        Ok((username.to_string(), uuid.to_string()))
    }
}

/// Request an oauth login, return (verification_uri, user_code, AuthSession)
pub async fn request_oauth() -> Result<(String, String, AuthSession), AuthError> {
    let client = http_client().clone();

    let params = [
        ("client_id", CLIENT_ID),
        ("scope", "XboxLive.signin offline_access"),
    ];

    let res = client
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode")
        .timeout(AUTH_TIMEOUT)
        .form(&params)
        .send()
        .await?;

    let json = serde_json::from_str::<Value>(&res.text().await?)?;

    let device_code = json["device_code"]
        .as_str()
        .ok_or(AuthError::MissingField("device_code"))?
        .to_string();

    let verification_uri = json["verification_uri"]
        .as_str()
        .ok_or(AuthError::MissingField("verification_uri"))?
        .to_string();

    let user_code = json["user_code"]
        .as_str()
        .ok_or(AuthError::MissingField("user_code"))?
        .to_string();

    let interval = json["interval"]
        .as_u64()
        .unwrap_or(DEFAULT_POLL_INTERVAL_SECS);

    Ok((
        verification_uri,
        user_code,
        AuthSession::with_interval(client, CLIENT_ID.to_string(), device_code, interval),
    ))
}

pub async fn request_refresh_account(refresh_token: &str) -> Result<AuthSession, AuthError> {
    let client = http_client().clone();

    // Get oauth
    let params = [
        ("grant_type", "refresh_token"),
        ("client_id", CLIENT_ID),
        ("refresh_token", refresh_token),
    ];

    let res = client
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
        .timeout(AUTH_TIMEOUT)
        .form(&params)
        .send()
        .await?;

    let json = serde_json::from_str::<Value>(&res.text().await?)?;
    let ms_access_token = json["access_token"]
        .as_str()
        .ok_or(AuthError::MissingField("access_token"))?;
    let refresh_token = json["refresh_token"]
        .as_str()
        .ok_or(AuthError::MissingField("refresh_token"))?;

    Ok(AuthSession::from_ms_access_token(
        client,
        CLIENT_ID.to_string(),
        ms_access_token.to_string(),
        refresh_token.to_string(),
    ))
}
