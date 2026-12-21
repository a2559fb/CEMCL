//! Account：访问令牌缓存有效性检查

use mc::account::{Account, AccountType};

#[test]
fn access_token_validity_respects_margin() {
    let mut acc = Account {
        access_token: "tok".to_string(),
        account_type: AccountType::MSA,
        expires_at: 2000,
        refresh_token: "ref".to_string(),
        uuid: "u".to_string(),
        user_name: "Steve".to_string(),
    };
    assert!(acc.has_valid_access_token(1000));
    // 剩余不足 5 分钟视为过期
    assert!(!acc.has_valid_access_token(1750));
    assert!(!acc.has_valid_access_token(2000));
    acc.access_token.clear();
    assert!(!acc.has_valid_access_token(1000));
}
