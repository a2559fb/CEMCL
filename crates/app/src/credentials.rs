//! 系统凭据存储与受限文件写入封装
//!
//! 优先使用系统钥匙串 / DPAPI（Linux `secret-tool`、macOS `security`、Windows DPAPI），
//! 不可用时由调用方回退到仅当前用户可读写（Unix `0600`）的 `account.json`。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use crate::LauncherError;

/// 凭据后端抽象，便于在离线测试中注入内存替身。
pub trait SecretBackend: Send + Sync {
    fn is_available(&self) -> bool;
    fn get(&self, key: &str) -> Result<Option<String>, LauncherError>;
    fn set(&self, key: &str, secret: &str) -> Result<(), LauncherError>;
    fn delete(&self, key: &str) -> Result<(), LauncherError>;
}

/// 默认的系统凭据存储实现。
pub struct OsSecretBackend;

/// 写入文件并尽量将权限限制为仅当前用户可读写（Unix `0600`）。
pub fn write_restricted_file(path: &Path, content: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(content)?;
        file.sync_all()?;
        // `mode(0o600)` 仅在新建文件时生效，已有文件需要显式收紧权限。
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)?;
        file.write_all(content)?;
        file.sync_all()?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl OsSecretBackend {
    const SERVICE: &'static str = "CEMCL";

    fn i_find_secret_tool() -> bool {
        let Some(dbus) = std::env::var_os("DBUS_SESSION_BUS_ADDRESS") else {
            return false;
        };
        if dbus.is_empty() {
            return false;
        }
        let Some(paths) = std::env::var_os("PATH") else {
            return false;
        };
        std::env::split_paths(&paths).any(|dir| dir.join("secret-tool").is_file())
    }
}

#[cfg(target_os = "linux")]
impl SecretBackend for OsSecretBackend {
    fn is_available(&self) -> bool {
        Self::i_find_secret_tool()
    }

    fn get(&self, key: &str) -> Result<Option<String>, LauncherError> {
        let output = std::process::Command::new("secret-tool")
            .args(["lookup", "service", Self::SERVICE, "key", key])
            .output()?;
        if output.status.success() {
            let value = String::from_utf8_lossy(&output.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_string();
            return Ok((!value.is_empty()).then_some(value));
        }
        // `secret-tool lookup` 在键不存在时返回退出码 1。
        Ok(None)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), LauncherError> {
        let mut child = std::process::Command::new("secret-tool")
            .args([
                "store",
                "--label=CEMCL Credential",
                "service",
                Self::SERVICE,
                "key",
                key,
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(secret.as_bytes())?;
        }
        let status = child.wait()?;
        if !status.success() {
            return Err(LauncherError::ClientError(
                "secret-tool failed to store credential".into(),
            ));
        }
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), LauncherError> {
        let status = std::process::Command::new("secret-tool")
            .args(["clear", "service", Self::SERVICE, "key", key])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        if !status.success() {
            log::debug!("secret-tool clear exited with {status} for key {key}");
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl OsSecretBackend {
    const SERVICE: &'static str = "CEMCL";
    const SECURITY_BIN: &'static str = "/usr/bin/security";
}

#[cfg(target_os = "macos")]
impl SecretBackend for OsSecretBackend {
    fn is_available(&self) -> bool {
        Path::new(Self::SECURITY_BIN).is_file()
    }

    fn get(&self, key: &str) -> Result<Option<String>, LauncherError> {
        let output = std::process::Command::new(Self::SECURITY_BIN)
            .args([
                "find-generic-password",
                "-s",
                Self::SERVICE,
                "-a",
                key,
                "-w",
            ])
            .output()?;
        if output.status.success() {
            let value = String::from_utf8_lossy(&output.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_string();
            return Ok((!value.is_empty()).then_some(value));
        }
        Ok(None)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), LauncherError> {
        let output = std::process::Command::new(Self::SECURITY_BIN)
            .args([
                "add-generic-password",
                "-U",
                "-s",
                Self::SERVICE,
                "-a",
                key,
                "-w",
                secret,
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        if !output.success() {
            return Err(LauncherError::ClientError(
                "macOS keychain failed to store credential".into(),
            ));
        }
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), LauncherError> {
        let _ = std::process::Command::new(Self::SECURITY_BIN)
            .args(["delete-generic-password", "-s", Self::SERVICE, "-a", key])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod win_dpapi {
    use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::fs;
    use std::path::Path;

    use crate::LauncherError;

    pub const STORE_FILE: &str = "credentials.dpapi.json";

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            data_in: *const DataBlob,
            data_descr: *const u16,
            optional_entropy: *const DataBlob,
            reserved: *mut c_void,
            prompt_struct: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
        fn CryptUnprotectData(
            data_in: *const DataBlob,
            data_descr: *mut *mut u16,
            optional_entropy: *const DataBlob,
            reserved: *mut c_void,
            prompt_struct: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    fn protect(plain: &[u8]) -> Result<Vec<u8>, LauncherError> {
        let input = DataBlob {
            cb_data: plain.len() as u32,
            pb_data: plain.as_ptr() as *mut u8,
        };
        let mut output = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pb_data.is_null() {
            return Err(LauncherError::ClientError(
                "Windows DPAPI encryption failed".into(),
            ));
        }
        let encrypted =
            unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize) }.to_vec();
        unsafe {
            LocalFree(output.pb_data as *mut c_void);
        }
        Ok(encrypted)
    }

    fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, LauncherError> {
        let input = DataBlob {
            cb_data: cipher.len() as u32,
            pb_data: cipher.as_ptr() as *mut u8,
        };
        let mut output = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pb_data.is_null() {
            return Err(LauncherError::ClientError(
                "Windows DPAPI decryption failed".into(),
            ));
        }
        let plain =
            unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize) }.to_vec();
        unsafe {
            LocalFree(output.pb_data as *mut c_void);
        }
        Ok(plain)
    }

    fn load_map() -> BTreeMap<String, String> {
        let Ok(text) = fs::read_to_string(STORE_FILE) else {
            return BTreeMap::new();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    fn save_map(map: &BTreeMap<String, String>) -> Result<(), LauncherError> {
        let content = serde_json::to_vec(map)?;
        super::write_restricted_file(Path::new(STORE_FILE), &content)?;
        Ok(())
    }

    pub fn get(key: &str) -> Result<Option<String>, LauncherError> {
        let map = load_map();
        let Some(encoded) = map.get(key) else {
            return Ok(None);
        };
        let cipher = BASE64
            .decode(encoded)
            .map_err(|_| LauncherError::AccountConfigError)?;
        let plain = unprotect(&cipher)?;
        let text = String::from_utf8(plain).map_err(|_| LauncherError::AccountConfigError)?;
        Ok(Some(text))
    }

    pub fn set(key: &str, secret: &str) -> Result<(), LauncherError> {
        let mut map = load_map();
        let encrypted = protect(secret.as_bytes())?;
        map.insert(key.to_string(), BASE64.encode(encrypted));
        save_map(&map)
    }

    pub fn delete(key: &str) -> Result<(), LauncherError> {
        let mut map = load_map();
        if map.remove(key).is_some() {
            save_map(&map)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
impl SecretBackend for OsSecretBackend {
    fn is_available(&self) -> bool {
        true
    }

    fn get(&self, key: &str) -> Result<Option<String>, LauncherError> {
        win_dpapi::get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), LauncherError> {
        win_dpapi::set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), LauncherError> {
        win_dpapi::delete(key)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
impl SecretBackend for OsSecretBackend {
    fn is_available(&self) -> bool {
        false
    }

    fn get(&self, _key: &str) -> Result<Option<String>, LauncherError> {
        Ok(None)
    }

    fn set(&self, _key: &str, _secret: &str) -> Result<(), LauncherError> {
        Ok(())
    }

    fn delete(&self, _key: &str) -> Result<(), LauncherError> {
        Ok(())
    }
}
