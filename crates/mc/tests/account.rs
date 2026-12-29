//! Account：访问令牌缓存有效性检查

use std::error::Error as _;

use mc::account::{Account, AccountType, auth::AuthError};

#[test]
fn access_token_validity_respects_margin() {
    let mut acc = Account {
        access_token: "tok".to_string(),
        account_type: AccountType::MSA,
        auth_server: String::new(),
        client_token: String::new(),
        expires_at: 2000,
        prefetched_metadata: String::new(),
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

#[test]
fn auth_errors_expose_their_deserialization_source() {
    let source = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
    let expected = source.to_string();
    let err = AuthError::from(source);

    assert!(matches!(err, AuthError::DeserializationError(_)));
    assert_eq!(err.source().unwrap().to_string(), expected);
}

#[test]
fn auth_missing_field_error_names_only_the_field() {
    let err = AuthError::MissingField("access_token");
    assert!(err.source().is_none());
    assert_eq!(
        err.to_string(),
        "Authentication response is missing `access_token`"
    );
}
