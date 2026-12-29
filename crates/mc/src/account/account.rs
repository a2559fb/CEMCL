//! 账号相关

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AccountType {
    Legacy,
    MSA,
    AuthlibInjector,
    Other,
}

impl AccountType {
    /// 写入 `account.json` 的类型标识（与 `--userType` 启动参数区分）。
    pub fn as_config_str(&self) -> &'static str {
        match self {
            AccountType::Legacy => "Legacy",
            AccountType::MSA => "msa",
            AccountType::AuthlibInjector => "authlib_injector",
            AccountType::Other => "Other",
        }
    }

    pub fn from_config_str(s: &str) -> Self {
        match s {
            "Legacy" => AccountType::Legacy,
            "msa" => AccountType::MSA,
            "authlib_injector" => AccountType::AuthlibInjector,
            _ => AccountType::Other,
        }
    }
}

/// MC账号
#[derive(Clone)]
pub struct Account {
    /// access_token，直接填入启动参数
    pub access_token: String,

    /// 登录类型
    pub account_type: AccountType,

    /// 外置登录（authlib-injector / Yggdrasil）的 API 根地址
    pub auth_server: String,

    /// 外置登录的 clientToken（刷新与校验会话使用）
    pub client_token: String,

    /// access_token 过期时间戳（Unix 秒，0 表示未知或已过期）
    pub expires_at: u64,

    /// 预取并 Base64 编码的 Yggdrasil 元数据
    pub prefetched_metadata: String,

    /// 用于刷新access_token
    pub refresh_token: String,

    /// uuid，直接填入启动参数
    pub uuid: String,

    /// user_name，直接填入启动参数
    pub user_name: String,
}

impl Account {
    /// 预留 5 分钟缓冲，避免启动过程令牌刚好过期
    const TOKEN_REFRESH_MARGIN_SECS: u64 = 300;

    /// 判断缓存的 access_token 在 `now_secs` 时是否仍有效
    pub fn has_valid_access_token(&self, now_secs: u64) -> bool {
        !self.access_token.is_empty()
            && self.expires_at > now_secs.saturating_add(Self::TOKEN_REFRESH_MARGIN_SECS)
    }
}

impl Default for Account {
    /// 创建一个默认离线账号，名字取 uuid 对应的默认皮肤名（与游戏内一致）
    fn default() -> Self {
        let uuid = uuid::Uuid::new_v4();
        Account {
            access_token: String::new(),
            account_type: AccountType::Legacy,
            auth_server: String::new(),
            client_token: String::new(),
            expires_at: 0,
            prefetched_metadata: String::new(),
            refresh_token: String::new(),
            user_name: String::from(super::skin::default_skin_name(&uuid.to_string())),
            uuid: uuid.to_string(),
        }
    }
}

impl From<AccountType> for String {
    fn from(value: AccountType) -> Self {
        match value {
            AccountType::Legacy => "Legacy".to_string(),
            AccountType::MSA => "msa".to_string(),
            // authlib-injector / Yggdrasil 客户端参数使用 mojang。
            AccountType::AuthlibInjector => "mojang".to_string(),
            AccountType::Other => "Other".to_string(),
        }
    }
}
