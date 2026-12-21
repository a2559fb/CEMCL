//! 账号管理：账号列表、登录/刷新、头像以及对应的 UI 状态

use clipboard::{ClipboardContext, ClipboardProvider};
use frontend::UIUpdate;
use log::{info, warn};
use mc::account::{
    Account, AccountType,
    auth::{AuthError, AuthPollAction, AuthSession, request_oauth, request_refresh_account},
    skin,
};
use serde_json::json;
use std::fs::{self, exists};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

use crate::{avatar::AvatarManager, errors::LauncherError, ui::UiSender};

fn i_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub struct AccountManager {
    account_list: Vec<Account>,
    avatars: AvatarManager,
    current_index: u32,
    current_session: Option<AuthSession>,
    login_poll_tx: UnboundedSender<Result<Account, LauncherError>>,
    login_poll_rx: Option<UnboundedReceiver<Result<Account, LauncherError>>>,
    login_poll_handle: Option<tokio::task::JoinHandle<()>>,
    login_poll_now: Arc<Notify>,
    login_code: Option<(String, String)>,
    ui: UiSender,
}

impl AccountManager {
    pub fn new(ui: UiSender) -> Result<Self, LauncherError> {
        let (account_list, current_index) = AccountManager::i_load()?;
        let (login_poll_tx, login_poll_rx) = unbounded_channel();
        Ok(Self {
            account_list,
            avatars: AvatarManager::new(),
            current_index,
            current_session: None,
            login_poll_tx,
            login_poll_rx: Some(login_poll_rx),
            login_poll_handle: None,
            login_poll_now: Arc::new(Notify::new()),
            login_code: None,
            ui,
        })
    }

    /// 启动时加载头像并刷新账号列表
    pub fn init(&mut self) -> Result<(), LauncherError> {
        // 先给出缓存或默认头像，正版账号的皮肤在后台更新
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
            expires_at: 0,
            refresh_token: String::new(),
            uuid,
            user_name,
        };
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
        let old_uuid = i_account.uuid.clone();
        i_account.account_type = to_account_type(account.account_type);
        i_account.refresh_token = account.token;
        i_account.user_name = account.user_name;
        i_account.uuid = account.uuid;
        self.edit(index, i_account.clone())?;
        self.reload_avatar(&old_uuid, &i_account);
        self.refresh_ui_acc_list()
    }

    /// 取消进行中的微软设备码后台轮询
    pub fn cancel_login(&mut self) {
        if let Some(handle) = self.login_poll_handle.take() {
            handle.abort();
        }
        self.login_code = None;
        self.current_session = None;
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

    /// 启动前刷新正版账号的令牌：优先复用未过期的缓存令牌，网络异常时允许离线回退
    pub async fn refresh_for_launch(&mut self, index: u32) -> Result<(), LauncherError> {
        let account = &self.account_list[index as usize];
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

    pub fn switch_current(&mut self, index: u32) -> Result<(), LauncherError> {
        self.set_current_index(index)
    }

    pub fn get(&self, index: u32) -> &Account {
        &self.account_list[index as usize]
    }

    pub fn get_account_list(&self) -> &Vec<Account> {
        &self.account_list
    }

    fn add(&mut self, account: Account) -> Result<(), LauncherError> {
        self.account_list.push(account);
        self.save()
    }

    fn del(&mut self, index: u32) -> Result<(), LauncherError> {
        self.account_list.remove(index as usize);

        // if index = self.current_index, then switch to another account.
        if self.current_index != 0 && index >= self.current_index {
            self.current_index -= 1;
        }

        self.save()
    }

    fn edit(&mut self, index: u32, account: Account) -> Result<(), LauncherError> {
        self.account_list[index as usize] = account;

        self.save()
    }

    fn i_load() -> Result<(Vec<Account>, u32), LauncherError> {
        if !exists("account.json")? {
            return Ok((vec![Account::default()], 0));
        }

        let json = serde_json::from_str::<serde_json::Value>(&fs::read_to_string("account.json")?)?;
        let mut account_list = Vec::new();
        if let Some(array) = json["accounts"].as_array() {
            for item in array {
                let account_type = match item["account_type"]
                    .as_str()
                    .ok_or(LauncherError::AccountConfigError)?
                {
                    "Legacy" => AccountType::Legacy,
                    "msa" => AccountType::MSA,
                    _ => AccountType::Other,
                };

                let account = Account {
                    access_token: item["access_token"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    account_type,
                    expires_at: item["expires_at"].as_u64().unwrap_or(0),
                    refresh_token: item["token"]
                        .as_str()
                        .ok_or(LauncherError::AccountConfigError)?
                        .to_string(),
                    uuid: item["uuid"]
                        .as_str()
                        .ok_or(LauncherError::AccountConfigError)?
                        .to_string(),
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

        Ok((account_list, current_index))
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

        for account in &self.account_list {
            let node = serde_json::json!(
                {
                    "account_type": String::from(account.account_type.clone()),
                    "access_token": account.access_token,
                    "expires_at": account.expires_at,
                    "token": account.refresh_token,
                    "uuid": account.uuid,
                    "user_name": account.user_name,
                }
            );
            if let Some(array) = json["accounts"].as_array_mut() {
                array.push(node);
            }
        }
        fs::write("account.json", json.to_string())?;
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
        frontend::account::AccountType::Other => AccountType::Other,
    }
}

pub fn frontend_account_type(account_type: AccountType) -> frontend::account::AccountType {
    match account_type {
        AccountType::Legacy => frontend::account::AccountType::Legacy,
        AccountType::MSA => frontend::account::AccountType::MSA,
        AccountType::Other => frontend::account::AccountType::Other,
    }
}

pub fn frontend_account(
    account: Account,
    avatar: Option<skin::Avatar>,
) -> frontend::account::Account {
    frontend::account::Account {
        account_type: frontend_account_type(account.account_type),
        avatar: avatar.map(|avatar| frontend::account::Avatar {
            height: skin::Avatar::SIZE,
            rgba: avatar.into_rgba(),
            width: skin::Avatar::SIZE,
        }),
        token: account.refresh_token,
        user_name: account.user_name,
        uuid: account.uuid,
    }
}
