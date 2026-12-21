//! 账号相关

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AccountType {
    Legacy,
    MSA,
    Other, // TODO: implement other account type
}

/// MC账号
#[derive(Clone)]
pub struct Account {
    /// access_token，直接填入启动参数
    pub access_token: String,

    /// 登录类型，直接填入启动参数
    pub account_type: AccountType,

    /// access_token 过期时间戳（Unix 秒，0 表示未知或已过期）
    pub expires_at: u64,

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
            expires_at: 0,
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
            AccountType::Other => "Other".to_string(),
        }
    }
}
