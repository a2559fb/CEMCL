//! 凭据安全存储测试：注入内存 SecretBackend 验证钥匙串存取、迁移、删除与 0600 回退

use app::{
    LauncherError,
    account::{AccountManager, frontend_account},
    credentials::SecretBackend,
};
use mc::account::{Account, AccountType};
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex},
};

static CWD_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone)]
struct FakeBackend {
    available: bool,
    store: Arc<Mutex<HashMap<String, String>>>,
}

impl FakeBackend {
    fn new(available: bool) -> Self {
        Self {
            available,
            store: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn get_raw(&self, key: &str) -> Option<String> {
        self.store.lock().unwrap().get(key).cloned()
    }
}

impl SecretBackend for FakeBackend {
    fn is_available(&self) -> bool {
        self.available
    }

    fn get(&self, key: &str) -> Result<Option<String>, LauncherError> {
        Ok(self.store.lock().unwrap().get(key).cloned())
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), LauncherError> {
        self.store
            .lock()
            .unwrap()
            .insert(key.to_string(), secret.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), LauncherError> {
        self.store.lock().unwrap().remove(key);
        Ok(())
    }
}

fn secret_account(account_type: AccountType, uuid: &str) -> Account {
    Account {
        access_token: "super-secret-access".into(),
        account_type,
        auth_server: "https://auth.example.invalid/api/yggdrasil".into(),
        client_token: "client-tok".into(),
        expires_at: 999_999,
        prefetched_metadata: String::new(),
        refresh_token: "super-secret-refresh".into(),
        uuid: uuid.into(),
        user_name: "Player".into(),
    }
}

#[test]
fn keychain_stores_secrets_off_disk_and_masks_ui() {
    let _cwd = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let old_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(temp.path()).unwrap();

    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let backend = FakeBackend::new(true);
    let mut mgr = AccountManager::new_with_backend(tx.clone(), Box::new(backend.clone())).unwrap();

    let msa = secret_account(AccountType::MSA, "msa-uuid-1");
    mgr.add_account(msa.clone()).unwrap();
    let ext = secret_account(AccountType::AuthlibInjector, "ext-uuid-2");
    mgr.add_account(ext.clone()).unwrap();

    let raw_disk = fs::read_to_string("account.json").unwrap();
    assert!(!raw_disk.contains("super-secret-access"));
    assert!(!raw_disk.contains("super-secret-refresh"));
    assert!(raw_disk.contains("\"token_storage\":\"keychain\""));
    assert_eq!(
        backend.get_raw("refresh:msa-uuid-1").as_deref(),
        Some("super-secret-refresh")
    );
    assert_eq!(
        backend.get_raw("access:ext-uuid-2").as_deref(),
        Some("super-secret-access")
    );

    // UI model must never receive raw tokens for MSA or AuthlibInjector accounts
    assert!(frontend_account(msa, None).token.is_empty());
    assert!(frontend_account(ext, None).token.is_empty());

    // Reloading restores secrets from backend
    let mut reloaded =
        AccountManager::new_with_backend(tx.clone(), Box::new(backend.clone())).unwrap();
    let loaded_msa = reloaded
        .get_account_list()
        .iter()
        .find(|a| a.uuid == "msa-uuid-1")
        .unwrap();
    assert_eq!(loaded_msa.access_token, "super-secret-access");
    assert_eq!(loaded_msa.refresh_token, "super-secret-refresh");

    // UI edit attempt must not clobber MSA tokens or identity
    let msa_index = reloaded
        .get_account_list()
        .iter()
        .position(|a| a.uuid == "msa-uuid-1")
        .unwrap() as u32;
    reloaded
        .edit_from_ui(
            msa_index,
            frontend::account::Account {
                account_type: frontend::account::AccountType::Legacy,
                auth_server: String::new(),
                avatar: None,
                token: "tampered".into(),
                user_name: "Tampered".into(),
                uuid: "tampered-uuid".into(),
            },
        )
        .unwrap();
    assert_eq!(
        reloaded.get(msa_index).refresh_token,
        "super-secret-refresh"
    );
    assert_eq!(reloaded.get(msa_index).user_name, "Player");

    // Deleting the account clears backend entries
    reloaded.delete_account(msa_index).unwrap();
    assert_eq!(backend.get_raw("refresh:msa-uuid-1"), None);
    assert_eq!(backend.get_raw("access:msa-uuid-1"), None);

    std::env::set_current_dir(old_cwd).unwrap();
}

#[test]
fn migrates_plaintext_and_falls_back_with_0600_when_backend_unavailable() {
    let _cwd = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let old_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(temp.path()).unwrap();

    // Unavailable backend falls back to account.json with mode 0600 on Unix
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let offline_backend = FakeBackend::new(false);
    let mut mgr = AccountManager::new_with_backend(tx.clone(), Box::new(offline_backend)).unwrap();
    mgr.add_account(secret_account(AccountType::MSA, "plain-uuid"))
        .unwrap();
    let disk = fs::read_to_string("account.json").unwrap();
    assert!(disk.contains("super-secret-refresh"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata("account.json").unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Reopening with available backend automatically migrates plaintext tokens into backend
    let backend = FakeBackend::new(true);
    let _migrated = AccountManager::new_with_backend(tx, Box::new(backend.clone())).unwrap();
    let disk_after = fs::read_to_string("account.json").unwrap();
    assert!(!disk_after.contains("super-secret-refresh"));
    assert_eq!(
        backend.get_raw("refresh:plain-uuid").as_deref(),
        Some("super-secret-refresh")
    );

    std::env::set_current_dir(old_cwd).unwrap();
}
