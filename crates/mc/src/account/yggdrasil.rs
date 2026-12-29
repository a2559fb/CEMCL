//! authlib-injector / Yggdrasil 外置登录客户端

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;
use utils::http_client;

use super::{
    account::{Account, AccountType},
    auth::AuthError,
};

const YGGDRASIL_TIMEOUT: Duration = Duration::from_secs(30);
const API_LOCATION_HEADER: &str = "x-authlib-injector-api-location";
const MAX_REDIRECT_HOPS: usize = 2;
const MAX_ERROR_LEN: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct YggdrasilProfile {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct YggdrasilSession {
    pub access_token: String,
    pub client_token: String,
    pub selected_profile: Option<YggdrasilProfile>,
    pub available_profiles: Vec<YggdrasilProfile>,
    pub api_root: String,
    pub prefetched_metadata: String,
}

#[derive(Deserialize)]
struct AuthenticateResponse {
    #[serde(rename = "accessToken")]
    access_token: String,
    #[serde(rename = "clientToken")]
    client_token: Option<String>,
    #[serde(rename = "selectedProfile")]
    selected_profile: Option<YggdrasilProfile>,
    #[serde(rename = "availableProfiles", default)]
    available_profiles: Vec<YggdrasilProfile>,
}

#[derive(Deserialize)]
struct RefreshResponse {
    #[serde(rename = "accessToken")]
    access_token: String,
    #[serde(rename = "clientToken")]
    client_token: Option<String>,
    #[serde(rename = "selectedProfile")]
    selected_profile: Option<YggdrasilProfile>,
}

#[derive(Deserialize)]
struct ErrorResponse {
    #[serde(rename = "errorMessage")]
    error_message: Option<String>,
}

fn sanitize_error_message(raw: &str, secret: &str) -> String {
    let mut cleaned = raw.trim().replace(['\r', '\n'], " ");
    if !secret.is_empty() {
        cleaned = cleaned.replace(secret, "[redacted]");
    }
    cleaned.chars().take(MAX_ERROR_LEN).collect()
}

fn map_reqwest_err(err: reqwest::Error) -> AuthError {
    AuthError::ReqwestError(err.without_url())
}

/// 规范化外置登录服务器地址（缺省补全 `https://`，去除末尾 `/`）。
pub fn normalize_server_url(raw: &str) -> Result<String, AuthError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AuthError::InvalidServerUrl);
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let url = Url::parse(&with_scheme).map_err(|_| AuthError::InvalidServerUrl)?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return Err(AuthError::InvalidServerUrl);
    }
    Ok(url.as_str().trim_end_matches('/').to_string())
}

/// 解析 ALI (`X-Authlib-Injector-API-Location`) 响应头并返回 `(api_root, prefetched_base64)`。
pub async fn resolve_api_location(server: &str) -> Result<(String, String), AuthError> {
    let client = http_client();
    let mut current = normalize_server_url(server)?;
    for hop in 0..=MAX_REDIRECT_HOPS {
        let res = client
            .get(&current)
            .timeout(YGGDRASIL_TIMEOUT)
            .send()
            .await
            .map_err(map_reqwest_err)?;
        if let Some(location) = res
            .headers()
            .get(API_LOCATION_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            if hop < MAX_REDIRECT_HOPS {
                let base = Url::parse(&current).map_err(|_| AuthError::InvalidServerUrl)?;
                let next = base
                    .join(location)
                    .map_err(|_| AuthError::InvalidServerUrl)?;
                if !matches!(next.scheme(), "http" | "https")
                    || next.host_str().is_none_or(str::is_empty)
                {
                    return Err(AuthError::InvalidServerUrl);
                }
                let next = next.as_str().trim_end_matches('/').to_string();
                if next != current {
                    current = next;
                    continue;
                }
            }
        }
        let status = res.status();
        let body = res.text().await.map_err(map_reqwest_err)?;
        if !status.is_success() {
            return Err(AuthError::ServerRejected(format!("HTTP {status}")));
        }
        let prefetched = if body.trim().is_empty() {
            String::new()
        } else {
            BASE64.encode(body.as_bytes())
        };
        return Ok((current, prefetched));
    }
    Err(AuthError::InvalidServerUrl)
}

/// 使用邮箱/用户名与密码向 Yggdrasil 认证服务器发起登录。
pub async fn authenticate(
    server: &str,
    username: &str,
    password: &str,
) -> Result<YggdrasilSession, AuthError> {
    let (api_root, prefetched_metadata) = resolve_api_location(server).await?;
    let client_token = uuid::Uuid::new_v4().simple().to_string();
    let payload = json!({
        "agent": { "name": "Minecraft", "version": 1 },
        "username": username,
        "password": password,
        "clientToken": client_token,
        "requestUser": false,
    });
    let res = http_client()
        .post(format!("{api_root}/authserver/authenticate"))
        .timeout(YGGDRASIL_TIMEOUT)
        .json(&payload)
        .send()
        .await
        .map_err(map_reqwest_err)?;
    let status = res.status();
    if status == StatusCode::FORBIDDEN {
        return Err(AuthError::InvalidCredentials);
    }
    let body = res.text().await.map_err(map_reqwest_err)?;
    if !status.is_success() {
        let msg = serde_json::from_str::<ErrorResponse>(&body)
            .ok()
            .and_then(|e| e.error_message)
            .map(|m| sanitize_error_message(&m, password))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(AuthError::ServerRejected(msg));
    }
    let parsed: AuthenticateResponse = serde_json::from_str(&body)?;
    if parsed.access_token.is_empty() {
        return Err(AuthError::MissingField("accessToken"));
    }
    let mut selected_profile = parsed.selected_profile;
    if selected_profile.is_none() && parsed.available_profiles.len() == 1 {
        selected_profile = parsed.available_profiles.first().cloned();
    }
    if selected_profile.is_none() && parsed.available_profiles.is_empty() {
        return Err(AuthError::NoProfile);
    }
    Ok(YggdrasilSession {
        access_token: parsed.access_token,
        client_token: parsed.client_token.unwrap_or(client_token),
        selected_profile,
        available_profiles: parsed.available_profiles,
        api_root,
        prefetched_metadata,
    })
}

/// 校验会话令牌是否仍有效（204 为有效，403 为失效）。
pub async fn validate(
    api_root: &str,
    access_token: &str,
    client_token: &str,
) -> Result<bool, AuthError> {
    let base = normalize_server_url(api_root)?;
    let res = http_client()
        .post(format!("{base}/authserver/validate"))
        .timeout(YGGDRASIL_TIMEOUT)
        .json(&json!({
            "accessToken": access_token,
            "clientToken": client_token,
        }))
        .send()
        .await
        .map_err(map_reqwest_err)?;
    match res.status() {
        StatusCode::NO_CONTENT => Ok(true),
        StatusCode::FORBIDDEN => Ok(false),
        status => Err(AuthError::ServerRejected(format!("HTTP {status}"))),
    }
}

/// 刷新 Yggdrasil 会话令牌。
pub async fn refresh(
    api_root: &str,
    access_token: &str,
    client_token: &str,
    selected_profile: Option<&YggdrasilProfile>,
) -> Result<(String, String, Option<YggdrasilProfile>), AuthError> {
    let base = normalize_server_url(api_root)?;
    let mut payload = json!({
        "accessToken": access_token,
        "clientToken": client_token,
        "requestUser": false,
    });
    if let Some(profile) = selected_profile {
        payload["selectedProfile"] = json!({ "id": profile.id, "name": profile.name });
    }
    let res = http_client()
        .post(format!("{base}/authserver/refresh"))
        .timeout(YGGDRASIL_TIMEOUT)
        .json(&payload)
        .send()
        .await
        .map_err(map_reqwest_err)?;
    let status = res.status();
    if status == StatusCode::FORBIDDEN {
        return Err(AuthError::InvalidCredentials);
    }
    let body = res.text().await.map_err(map_reqwest_err)?;
    if !status.is_success() {
        let msg = serde_json::from_str::<ErrorResponse>(&body)
            .ok()
            .and_then(|e| e.error_message)
            .map(|m| sanitize_error_message(&m, access_token))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(AuthError::ServerRejected(msg));
    }
    let parsed: RefreshResponse = serde_json::from_str(&body)?;
    if parsed.access_token.is_empty() {
        return Err(AuthError::MissingField("accessToken"));
    }
    Ok((
        parsed.access_token,
        parsed
            .client_token
            .unwrap_or_else(|| client_token.to_string()),
        parsed.selected_profile,
    ))
}

/// 根据认证会话与所选角色构造 `Account`。
pub fn account_from_session(session: &YggdrasilSession, profile: &YggdrasilProfile) -> Account {
    Account {
        access_token: session.access_token.clone(),
        account_type: AccountType::AuthlibInjector,
        auth_server: session.api_root.clone(),
        client_token: session.client_token.clone(),
        expires_at: 0,
        prefetched_metadata: session.prefetched_metadata.clone(),
        refresh_token: String::new(),
        uuid: profile.id.clone(),
        user_name: profile.name.clone(),
    }
}
