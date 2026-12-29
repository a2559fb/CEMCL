//! 账号管理：账号列表、登录/刷新、凭据安全存储、authlib-injector 缓存、头像以及对应的 UI 状态

use clipboard::{ClipboardContext, ClipboardProvider};
use frontend::UIUpdate;
use log::{info, warn};
use mc::account::{
    Account, AccountType,
    auth::{AuthError, AuthPollAction, AuthSession, request_oauth, request_refresh_account},
    skin,
    yggdrasil::{self, YggdrasilProfile, YggdrasilSession},
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs::{self, exists};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

use crate::{
    avatar::AvatarManager,
    credentials::{self, OsSecretBackend, SecretBackend},
    errors::LauncherError,
    ui::UiSender,
};

const AUTHLIB_INJECTOR_OFFICIAL_API: &str =
    "https://authlib-injector.yushi.moe/artifact/latest.json";
const AUTHLIB_INJECTOR_BMCLAPI: &str =
    "https://bmclapi2.bangbang93.com/mirrors/authlib-injector/artifact/latest.json";
const AUTHLIB_INJECTOR_TIMEOUT: Duration = Duration::from_secs(30);

fn i_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn i_is_secret_account(account_type: &AccountType) -> bool {
    matches!(
        account_type,
        AccountType::MSA | AccountType::AuthlibInjector
    )
}

fn i_refresh_key(uuid: &str) -> String {
    format!("refresh:{uuid}")
}

fn i_access_key(uuid: &str) -> String {
    format!("access:{uuid}")
}

#[derive(Deserialize)]
struct AuthlibChecksums {
    #[serde(default)]
    sha256: Option<String>,
}

#[derive(Deserialize)]
struct AuthlibArtifact {
    download_url: String,
    #[serde(default)]
    checksums: Option<AuthlibChecksums>,
}

/// 确保本地缓存存在可用的 `authlib-injector.jar`；缺失时下载并校验 SHA-256。
pub async fn ensure_authlib_injector(
    cache_dir: &Path,
    use_bmclapi: bool,
) -> Result<PathBuf, LauncherError> {
    fs::create_dir_all(cache_dir)?;
    let jar_path = cache_dir.join("authlib-injector.jar");
    if let Ok(meta) = fs::metadata(&jar_path)
        && meta.is_file()
        && meta.len() > 0
    {
        return Ok(jar_path);
    }

    let apis = if use_bmclapi {
        [AUTHLIB_INJECTOR_BMCLAPI, AUTHLIB_INJECTOR_OFFICIAL_API]
    } else {
        [AUTHLIB_INJECTOR_OFFICIAL_API, AUTHLIB_INJECTOR_BMCLAPI]
    };

    let client = utils::http_client();
    let mut last_err = None;
    let mut artifact: Option<AuthlibArtifact> = None;
    for api in apis {
        match client
            .get(api)
            .timeout(AUTHLIB_INJECTOR_TIMEOUT)
            .send()
            .await
        {
            Ok(res) if res.status().is_success() => match res.json::<AuthlibArtifact>().await {
                Ok(parsed) if !parsed.download_url.is_empty() => {
                    artifact = Some(parsed);
                    break;
                }
                Ok(_) => {
                    last_err = Some(LauncherError::DownloadFailed("empty download_url".into()))
                }
                Err(e) => last_err = Some(e.into()),
            },
            Ok(res) => {
                last_err = Some(LauncherError::DownloadFailed(format!(
                    "authlib-injector metadata returned HTTP {}",
                    res.status()
                )));
            }
            Err(e) => last_err = Some(e.into()),
        }
    }

    let artifact = artifact.ok_or_else(|| {
        last_err.unwrap_or_else(|| {
            LauncherError::DownloadFailed("Failed to fetch authlib-injector metadata".into())
        })
    })?;

    let expected_sha256 = artifact
        .checksums
        .and_then(|c| c.sha256)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));

    let res = client
        .get(&artifact.download_url)
        .timeout(Duration::from_secs(60))
        .send()
        .await?;
    if !res.status().is_success() {
        return Err(LauncherError::DownloadFailed(format!(
            "authlib-injector download returned HTTP {}",
            res.status()
        )));
    }
    let bytes = res.bytes().await?;
    if bytes.is_empty() {
        return Err(LauncherError::DownloadFailed(
            "authlib-injector download was empty".into(),
        ));
    }
    if let Some(expected) = expected_sha256 {
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let actual: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if actual != expected {
            return Err(LauncherError::DownloadFailed(
                "authlib-injector SHA-256 verification failed".into(),
            ));
        }
    }

    let temp_path = cache_dir.join(format!("authlib-injector.{}.tmp", std::process::id()));
    fs::write(&temp_path, &bytes)?;
    if let Err(e) = fs::rename(&temp_path, &jar_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(e.into());
    }
    Ok(jar_path)
}

pub struct AccountManager {
    account_list: Vec<Account>,
    avatars: AvatarManager,
    current_index: u32,
    current_session: Option<AuthSession>,
    pending_yggdrasil: Option<YggdrasilSession>,
    secrets: Box<dyn SecretBackend>,
    login_poll_tx: UnboundedSender<Result<Account, LauncherError>>,
    login_poll_rx: Option<UnboundedReceiver<Result<Account, LauncherError>>>,
    login_poll_handle: Option<tokio::task::JoinHandle<()>>,
    login_poll_now: Arc<Notify>,
    login_code: Option<(String, String)>,
    ui: UiSender,
}

impl AccountManager {
    pub fn new(ui: UiSender) -> Result<Self, LauncherError> {
        Self::i_new_with_backend(ui, Box::new(OsSecretBackend))
    }

    /// 使用指定凭据后端构造账号管理器（供离线测试注入内存替身）。
    pub fn new_with_backend(
        update_sender: UnboundedSender<UIUpdate>,
        secrets: Box<dyn SecretBackend>,
    ) -> Result<Self, LauncherError> {
        Self::i_new_with_backend(UiSender::new(update_sender), secrets)
    }

    fn i_new_with_backend(
        ui: UiSender,
        secrets: Box<dyn SecretBackend>,
    ) -> Result<Self, LauncherError> {
        let (account_list, current_index, needs_migration) = AccountManager::i_load(&*secrets)?;
        let (login_poll_tx, login_poll_rx) = unbounded_channel();
        let manager = Self {
            account_list,
            avatars: AvatarManager::new(),
            current_index,
            current_session: None,
            pending_yggdrasil: None,
            secrets,
            login_poll_tx,
            login_poll_rx: Some(login_poll_rx),
            login_poll_handle: None,
            login_poll_now: Arc::new(Notify::new()),
            login_code: None,
            ui,
        };
        if needs_migration {
            manager.save()?;
        }
        Ok(manager)
    }

    /// 启动时加载头像并刷新账号列表
    pub fn init(&mut self) -> Result<(), LauncherError> {
        // 先给出缓存或默认头像，正版/外置账号的皮肤在后台更新
        self.avatars.load(&self.account_list);
        self.refresh_ui_acc_list()
    }

    pub fn take_avatar_receiver(&mut self) -> Option<UnboundedReceiver<(String, skin::Avatar)>> {
        self.avatars.take_update_receiver()
    }

    pub fn take_login_receiver(
        &mut self,
    ) -> Option<UnboundedReceiver<Result<Account, LauncherError>>> {
        self.login_poll_rx.take()
    }

    /// 后台头像更新完成（按 uuid 就地更新前端头像，避免重建整个账号列表）
    pub fn handle_avatar_update(
        &mut self,
        uuid: String,
        avatar: skin::Avatar,
    ) -> Result<(), LauncherError> {
        let ui_avatar = frontend::account::Avatar {
            height: skin::Avatar::SIZE,
            rgba: avatar.as_rgba().to_vec(),
            width: skin::Avatar::SIZE,
        };
        self.avatars.insert(uuid.clone(), avatar);
        self.ui.send(UIUpdate::SetAccountAvatar(uuid, ui_avatar))
    }

    pub fn add_offline(&mut self, user_name: String, uuid: String) -> Result<(), LauncherError> {
        let account = Account {
            access_token: String::new(),
            account_type: AccountType::Legacy,
            auth_server: String::new(),
            client_token: String::new(),
            expires_at: 0,
            prefetched_metadata: String::new(),
            refresh_token: String::new(),
            uuid,
            user_name,
        };
        self.add(account.clone())?;
        self.avatars.load_account(&account);
        self.refresh_ui_acc_list()
    }

    /// 发起外置登录（Yggdrasil / authlib-injector）。
    /// 单角色账号直接保存并返回 `Ok(None)`；多角色返回角色名列表供用户选择。
    pub async fn login_yggdrasil(
        &mut self,
        server: String,
        username: String,
        password: String,
    ) -> Result<Option<Vec<String>>, LauncherError> {
        let session = yggdrasil::authenticate(&server, &username, &password).await?;
        if let Some(profile) = session.selected_profile.clone() {
            let account = yggdrasil::account_from_session(&session, &profile);
            self.pending_yggdrasil = None;
            self.add(account.clone())?;
            self.avatars.load_account(&account);
            self.refresh_ui_acc_list()?;
            return Ok(None);
        }
        let names: Vec<String> = session
            .available_profiles
            .iter()
            .map(|p| p.name.clone())
            .collect();
        self.pending_yggdrasil = Some(session);
        Ok(Some(names))
    }

    /// 从多角色外置登录会话中选择指定索引的角色并保存账号。
    pub fn select_yggdrasil_profile(&mut self, index: usize) -> Result<(), LauncherError> {
        let session = self
            .pending_yggdrasil
            .as_ref()
            .ok_or(LauncherError::AuthSessionNotFound)?;
        let profile = session
            .available_profiles
            .get(index)
            .ok_or(LauncherError::OutOfRange)?
            .clone();
        let account = yggdrasil::account_from_session(session, &profile);
        self.pending_yggdrasil = None;
        self.add(account.clone())?;
        self.avatars.load_account(&account);
        self.refresh_ui_acc_list()
    }

    pub fn del_from_ui(&mut self, index: u32) -> Result<(), LauncherError> {
        let uuid = self.get(index).uuid.clone();
        self.del(index)?;
        self.avatars.remove(&uuid);
        self.refresh_ui_acc_list()
    }

    pub fn edit_from_ui(
        &mut self,
        index: u32,
        account: frontend::account::Account,
    ) -> Result<(), LauncherError> {
        let mut i_account = self.get(index).clone();
        // 在线与外置账号的凭据与身份由认证服务器管理，忽略来自界面的覆盖写回。
        if i_is_secret_account(&i_account.account_type) {
            return Ok(());
        }
        let old_uuid = i_account.uuid.clone();
        i_account.account_type = to_account_type(account.account_type);
        i_account.refresh_token = account.token;
        i_account.user_name = account.user_name;
        i_account.uuid = account.uuid;
        self.edit(index, i_account.clone())?;
        self.reload_avatar(&old_uuid, &i_account);
        self.refresh_ui_acc_list()
    }

    /// 取消进行中的微软设备码后台轮询与待确认的外置登录多角色会话
    pub fn cancel_login(&mut self) {
        if let Some(handle) = self.login_poll_handle.take() {
            handle.abort();
        }
        self.login_code = None;
        self.current_session = None;
        self.pending_yggdrasil = None;
    }

    /// 手动触发一次立即轮询（保持与界面“完成登录”按钮兼容，同时不阻塞事件循环）
    pub fn finish_login(&mut self) -> Result<(String, String), LauncherError> {
        if self
            .login_poll_handle
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
        {
            self.login_poll_now.notify_one();
            self.login_code
                .clone()
                .ok_or(LauncherError::AuthSessionNotFound)
        } else {
            Err(LauncherError::AuthSessionNotFound)
        }
    }

    /// 处理后台微软登录轮询完成的结果
    pub fn handle_login_result(
        &mut self,
        result: Result<Account, LauncherError>,
    ) -> Result<(), LauncherError> {
        self.login_poll_handle = None;
        self.login_code = None;
        let account = result?;
        self.add(account.clone())?;
        self.avatars.load_account(&account);
        self.refresh_ui_acc_list()?;
        self.ui.send(UIUpdate::AccountLoginFinished)
    }

    /// 发起微软设备码登录：复制验证码（失败仅记录警告）、打开浏览器并启动后台自动轮询
    pub async fn request_login(&mut self) -> Result<(String, String), LauncherError> {
        self.cancel_login();

        let (uri, code, mut session) = request_oauth().await?;

        match ClipboardProvider::new()
            .and_then(|mut ctx: ClipboardContext| ctx.set_contents(code.clone()))
        {
            Ok(()) => {}
            Err(e) => warn!("Failed to copy verification code to clipboard: {e}"),
        }
        if let Err(e) = webbrowser::open(&uri) {
            warn!("Failed to open verification URI in browser: {e}");
        }

        let tx = self.login_poll_tx.clone();
        let poll_now = self.login_poll_now.clone();
        let handle = tokio::spawn(async move {
            let mut waiting_user = true;
            loop {
                if waiting_user {
                    let wait = tokio::time::sleep(Duration::from_secs(session.interval_secs()));
                    tokio::select! {
                        _ = wait => {}
                        _ = poll_now.notified() => {}
                    }
                }
                match session.poll().await {
                    Ok(AuthPollAction::Continue(step)) => {
                        waiting_user = false;
                        info!("Step {step} / 5");
                    }
                    Ok(AuthPollAction::Done(account)) => {
                        info!("Step 5 / 5");
                        let _ = tx.send(Ok(account));
                        break;
                    }
                    Err(AuthError::AuthorizationPending) => {
                        waiting_user = true;
                    }
                    Err(AuthError::SlowDown) => {
                        session.bump_interval();
                        waiting_user = true;
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.into()));
                        break;
                    }
                }
            }
        });

        self.login_poll_handle = Some(handle);
        self.login_code = Some((code.clone(), uri.clone()));
        Ok((code, uri))
    }

    /// 启动前刷新正版或外置登录账号的令牌：网络异常时允许使用缓存令牌离线回退
    pub async fn refresh_for_launch(&mut self, index: u32) -> Result<(), LauncherError> {
        let account = self.account_list[index as usize].clone();
        if account.account_type == AccountType::AuthlibInjector {
            return self.i_refresh_yggdrasil(index, account).await;
        }
        if account.account_type != AccountType::MSA {
            return Ok(());
        }

        if account.has_valid_access_token(i_now_secs()) {
            info!("Using cached access token for {}.", account.user_name);
            return Ok(());
        }

        let has_cached_token = !account.access_token.is_empty();
        let refresh_result = self.request_refresh_account(index).await;
        match refresh_result {
            Ok(false) => return Ok(()),
            Ok(true) => {}
            Err(AuthError::ReqwestError(err)) if has_cached_token => {
                warn!(
                    "Failed to refresh Microsoft account ({err}); falling back to cached access token."
                );
                return Ok(());
            }
            Err(err) => return Err(err.into()),
        }

        self.ui
            .send(UIUpdate::SetHomePageProgress(1.0 / 5.0, 1, 5))?;
        let mut session = self
            .take_auth_session()
            .ok_or(LauncherError::AuthSessionNotFound)?;

        loop {
            match session.poll().await {
                Ok(AuthPollAction::Continue(step)) => {
                    self.ui.send(UIUpdate::SetHomePageProgress(
                        step as f32 / 5.0,
                        step as u32,
                        5,
                    ))?;
                }
                Ok(AuthPollAction::Done(account)) => {
                    self.ui.send(UIUpdate::SetHomePageProgress(1.0, 5, 5))?;
                    let old_uuid = self.get(index).uuid.clone();
                    self.reload_avatar(&old_uuid, &account);
                    self.edit(index, account)?;
                    self.refresh_ui_acc_list()?;
                    break;
                }
                Err(AuthError::ReqwestError(err)) if has_cached_token => {
                    warn!(
                        "Failed to refresh Microsoft session ({err}); falling back to cached access token."
                    );
                    break;
                }
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }

    async fn i_refresh_yggdrasil(
        &mut self,
        index: u32,
        mut account: Account,
    ) -> Result<(), LauncherError> {
        if account.auth_server.is_empty() {
            return Err(LauncherError::InvalidAuthServer);
        }
        let has_cached = !account.access_token.is_empty();
        match yggdrasil::validate(
            &account.auth_server,
            &account.access_token,
            &account.client_token,
        )
        .await
        {
            Ok(true) => return Ok(()),
            Ok(false) => {
                let profile = YggdrasilProfile {
                    id: account.uuid.clone(),
                    name: account.user_name.clone(),
                };
                match yggdrasil::refresh(
                    &account.auth_server,
                    &account.access_token,
                    &account.client_token,
                    Some(&profile),
                )
                .await
                {
                    Ok((new_access, new_client, new_profile)) => {
                        account.access_token = new_access;
                        account.client_token = new_client;
                        if let Some(p) = new_profile {
                            account.user_name = p.name;
                            account.uuid = p.id;
                        }
                        self.edit(index, account)?;
                        self.refresh_ui_acc_list()?;
                        Ok(())
                    }
                    Err(AuthError::ReqwestError(err)) if has_cached => {
                        warn!("Failed to refresh Yggdrasil account ({err}); using cached token.");
                        Ok(())
                    }
                    Err(err) => Err(err.into()),
                }
            }
            Err(AuthError::ReqwestError(err)) if has_cached => {
                warn!("Failed to validate Yggdrasil account ({err}); using cached token.");
                Ok(())
            }
            Err(err) => Err(err.into()),
        }
    }

    pub fn switch_current(&mut self, index: u32) -> Result<(), LauncherError> {
        self.set_current_index(index)
    }

    pub fn get(&self, index: u32) -> &Account {
        &self.account_list[index as usize]
    }

    pub fn get_account_list(&self) -> &Vec<Account> {
        &self.account_list
    }

    fn i_delete_secrets(&self, uuid: &str) {
        if !self.secrets.is_available() {
            return;
        }
        if let Err(e) = self.secrets.delete(&i_refresh_key(uuid)) {
            warn!("Failed to delete stored refresh token for {uuid}: {e}");
        }
        if let Err(e) = self.secrets.delete(&i_access_key(uuid)) {
            warn!("Failed to delete stored access token for {uuid}: {e}");
        }
    }

    /// 供测试或诊断直接新增账号并持久化。
    pub fn add_account(&mut self, account: Account) -> Result<(), LauncherError> {
        self.add(account)
    }

    fn add(&mut self, account: Account) -> Result<(), LauncherError> {
        self.account_list.push(account);
        self.save()
    }

    /// 删除指定索引账号并清理凭据存储。
    pub fn delete_account(&mut self, index: u32) -> Result<(), LauncherError> {
        self.del(index)
    }

    fn del(&mut self, index: u32) -> Result<(), LauncherError> {
        let removed = self.account_list.remove(index as usize);
        self.i_delete_secrets(&removed.uuid);

        // if index = self.current_index, then switch to another account.
        if self.current_index != 0 && index >= self.current_index {
            self.current_index -= 1;
        }

        self.save()
    }

    fn edit(&mut self, index: u32, account: Account) -> Result<(), LauncherError> {
        let old_uuid = self.account_list[index as usize].uuid.clone();
        if old_uuid != account.uuid {
            self.i_delete_secrets(&old_uuid);
        }
        self.account_list[index as usize] = account;

        self.save()
    }

    fn i_load(secrets: &dyn SecretBackend) -> Result<(Vec<Account>, u32, bool), LauncherError> {
        if !exists("account.json")? {
            return Ok((vec![Account::default()], 0, false));
        }

        let json = serde_json::from_str::<serde_json::Value>(&fs::read_to_string("account.json")?)?;
        let mut account_list = Vec::new();
        let mut needs_migration = false;
        let backend_ok = secrets.is_available();

        if let Some(array) = json["accounts"].as_array() {
            for item in array {
                let account_type = AccountType::from_config_str(
                    item["account_type"]
                        .as_str()
                        .ok_or(LauncherError::AccountConfigError)?,
                );
                let uuid = item["uuid"]
                    .as_str()
                    .ok_or(LauncherError::AccountConfigError)?
                    .to_string();
                let mut access_token = item["access_token"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let mut refresh_token = item["token"]
                    .as_str()
                    .ok_or(LauncherError::AccountConfigError)?
                    .to_string();
                let in_keychain =
                    item.get("token_storage").and_then(|v| v.as_str()) == Some("keychain");

                if i_is_secret_account(&account_type) {
                    if in_keychain {
                        if backend_ok {
                            refresh_token = secrets
                                .get(&i_refresh_key(&uuid))
                                .ok()
                                .flatten()
                                .unwrap_or_default();
                            access_token = secrets
                                .get(&i_access_key(&uuid))
                                .ok()
                                .flatten()
                                .unwrap_or_default();
                        } else {
                            warn!(
                                "Credential backend unavailable for {uuid}; re-login may be required."
                            );
                        }
                    } else if backend_ok && (!refresh_token.is_empty() || !access_token.is_empty())
                    {
                        needs_migration = true;
                    }
                }

                let account = Account {
                    access_token,
                    account_type,
                    auth_server: item
                        .get("auth_server")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    client_token: item
                        .get("client_token")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    expires_at: item["expires_at"].as_u64().unwrap_or(0),
                    prefetched_metadata: item
                        .get("prefetched_metadata")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    refresh_token,
                    uuid,
                    user_name: item["user_name"]
                        .as_str()
                        .ok_or(LauncherError::AccountConfigError)?
                        .to_string(),
                };

                account_list.push(account);
            }
        } else {
            return Err(LauncherError::AccountConfigError);
        }

        let raw_index = json["current"].as_u64().unwrap_or(0) as usize;
        let current_index = raw_index.min(account_list.len().saturating_sub(1)) as u32;

        Ok((account_list, current_index, needs_migration))
    }

    /// return Ok(false) if account isn't msa
    async fn request_refresh_account(&mut self, index: u32) -> Result<bool, AuthError> {
        if let Some(session) = self.current_session.take() {
            drop(session);
        }

        let account = &mut self.account_list[index as usize];
        if account.account_type != AccountType::MSA {
            return Ok(false);
        }

        let session = request_refresh_account(&account.refresh_token).await?;
        self.current_session = Some(session);

        Ok(true)
    }

    pub fn save(&self) -> Result<(), LauncherError> {
        let mut json = json!(
            {
                "current": self.current_index,
                "accounts": []
            }
        );

        let backend_ok = self.secrets.is_available();

        for account in &self.account_list {
            let mut stored_in_keychain = false;
            let mut disk_access = account.access_token.as_str();
            let mut disk_refresh = account.refresh_token.as_str();

            if backend_ok && i_is_secret_account(&account.account_type) {
                let refresh_res = if account.refresh_token.is_empty() {
                    self.secrets.delete(&i_refresh_key(&account.uuid))
                } else {
                    self.secrets
                        .set(&i_refresh_key(&account.uuid), &account.refresh_token)
                };
                let access_res = if account.access_token.is_empty() {
                    self.secrets.delete(&i_access_key(&account.uuid))
                } else {
                    self.secrets
                        .set(&i_access_key(&account.uuid), &account.access_token)
                };
                match (refresh_res, access_res) {
                    (Ok(()), Ok(())) => {
                        stored_in_keychain = true;
                        disk_access = "";
                        disk_refresh = "";
                    }
                    (r, a) => {
                        if let Err(e) = r {
                            warn!("Failed to store refresh token in OS keychain: {e}");
                        }
                        if let Err(e) = a {
                            warn!("Failed to store access token in OS keychain: {e}");
                        }
                    }
                }
            }

            let mut node = serde_json::json!(
                {
                    "account_type": account.account_type.as_config_str(),
                    "access_token": disk_access,
                    "expires_at": account.expires_at,
                    "token": disk_refresh,
                    "uuid": account.uuid,
                    "user_name": account.user_name,
                }
            );
            if stored_in_keychain {
                node["token_storage"] = json!("keychain");
            }
            if !account.auth_server.is_empty() {
                node["auth_server"] = json!(account.auth_server);
            }
            if !account.client_token.is_empty() {
                node["client_token"] = json!(account.client_token);
            }
            if !account.prefetched_metadata.is_empty() {
                node["prefetched_metadata"] = json!(account.prefetched_metadata);
            }
            if let Some(array) = json["accounts"].as_array_mut() {
                array.push(node);
            }
        }
        credentials::write_restricted_file(Path::new("account.json"), json.to_string().as_bytes())?;
        Ok(())
    }

    pub fn set_current_index(&mut self, index: u32) -> Result<(), LauncherError> {
        self.current_index = index;
        self.save()
    }

    pub fn take_auth_session(&mut self) -> Option<AuthSession> {
        self.current_session.take()
    }

    /// 账号编辑（可能改了 uuid）后刷新头像
    fn reload_avatar(&mut self, old_uuid: &str, account: &Account) {
        if old_uuid != account.uuid {
            self.avatars.remove(old_uuid);
        }
        self.avatars.load_account(account);
    }

    fn refresh_ui_acc_list(&self) -> Result<(), LauncherError> {
        self.ui.send(UIUpdate::SetAccountList(
            self.account_list
                .iter()
                .map(|v| frontend_account(v.clone(), Some(self.avatars.get(v))))
                .collect(),
        ))?;
        self.ui.send(UIUpdate::SetAccountIndex(self.current_index))
    }
}

pub fn to_account_type(account_type: frontend::account::AccountType) -> AccountType {
    match account_type {
        frontend::account::AccountType::Legacy => AccountType::Legacy,
        frontend::account::AccountType::MSA => AccountType::MSA,
        frontend::account::AccountType::AuthlibInjector => AccountType::AuthlibInjector,
        frontend::account::AccountType::Other => AccountType::Other,
    }
}

pub fn frontend_account_type(account_type: AccountType) -> frontend::account::AccountType {
    match account_type {
        AccountType::Legacy => frontend::account::AccountType::Legacy,
        AccountType::MSA => frontend::account::AccountType::MSA,
        AccountType::AuthlibInjector => frontend::account::AccountType::AuthlibInjector,
        AccountType::Other => frontend::account::AccountType::Other,
    }
}

pub fn frontend_account(
    account: Account,
    avatar: Option<skin::Avatar>,
) -> frontend::account::Account {
    let token = if i_is_secret_account(&account.account_type) {
        // 不向界面层传递正版或外置登录的原始令牌
        String::new()
    } else {
        account.refresh_token
    };
    frontend::account::Account {
        account_type: frontend_account_type(account.account_type),
        auth_server: account.auth_server,
        avatar: avatar.map(|avatar| frontend::account::Avatar {
            height: skin::Avatar::SIZE,
            rgba: avatar.into_rgba(),
            width: skin::Avatar::SIZE,
        }),
        token,
        user_name: account.user_name,
        uuid: account.uuid,
    }
}
