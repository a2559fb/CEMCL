//! 全局 HTTP / SOCKS5 代理校验与敏感信息脱敏

use utils::{ProxyError, build_http_client, validate_proxy_url};

#[test]
fn validates_supported_proxy_schemes() {
    assert_eq!(validate_proxy_url("").unwrap(), None);
    assert_eq!(validate_proxy_url("   ").unwrap(), None);

    for valid in [
        "http://127.0.0.1:7890",
        "https://proxy.example.com:8443",
        "socks5://127.0.0.1:1080",
        "socks5h://127.0.0.1:1080",
        "http://user:pass@127.0.0.1:8080",
    ] {
        assert_eq!(validate_proxy_url(valid).unwrap().as_deref(), Some(valid));
    }
}

#[test]
fn rejects_invalid_proxies_without_leaking_credentials() {
    for invalid in [
        "ftp://user:supersecret@127.0.0.1:21",
        "http://",
        "not a url secret-token",
        "socks4://127.0.0.1:1080",
    ] {
        let err = validate_proxy_url(invalid).unwrap_err();
        assert!(matches!(err, ProxyError::InvalidFormat), "{invalid}: {err}");
        let msg = err.to_string();
        assert!(!msg.contains("supersecret"), "{msg}");
        assert!(!msg.contains("secret-token"), "{msg}");
        assert!(!msg.contains("127.0.0.1"), "{msg}");
    }
}

#[test]
fn builds_client_with_http_and_socks5_proxies() {
    for proxy in [
        None,
        Some("http://127.0.0.1:7890"),
        Some("socks5://127.0.0.1:1080"),
        Some("socks5h://127.0.0.1:1080"),
    ] {
        build_http_client(proxy).unwrap();
    }
}
