//! JVM 内存参数校验与系统可用内存探测推荐

/// JVM 内存参数校验错误
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryError {
    InvalidXms,
    InvalidXmx,
    XmsExceedsXmx,
}

impl MemoryError {
    /// 转换为前端约定的错误码（0 = 正常）
    pub fn code(self) -> i32 {
        match self {
            Self::InvalidXms => 1,
            Self::InvalidXmx => 2,
            Self::XmsExceedsXmx => 3,
        }
    }
}

/// 将 JVM 内存字符串（如 `512M`、`4G`、`1024K`、`2048`）解析为 MiB。
/// 无单位时按字节处理，拒绝空串、0 值、小数、负数与非法后缀。
pub fn parse_jvm_memory_mb(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let last = trimmed.as_bytes().last().copied()?;
    let (digits, unit) = if last.is_ascii_alphabetic() {
        (&trimmed[..trimmed.len() - 1], last.to_ascii_uppercase())
    } else {
        (trimmed, b'B')
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: u64 = digits.parse().ok()?;
    if value == 0 {
        return None;
    }
    let mb = match unit {
        b'G' => value.checked_mul(1024)?,
        b'M' => value,
        b'K' => value.div_ceil(1024),
        b'B' => value.div_ceil(1024 * 1024),
        _ => return None,
    };
    (mb > 0).then_some(mb)
}

/// 校验一对 `xms`/`xmx` 参数；`allow_empty` 用于实例配置页（留空表示继承全局默认）
pub fn validate_memory_pair(xms: &str, xmx: &str, allow_empty: bool) -> Result<(), MemoryError> {
    let xms_trimmed = xms.trim();
    let xmx_trimmed = xmx.trim();

    let xms_mb = if xms_trimmed.is_empty() && allow_empty {
        None
    } else {
        Some(parse_jvm_memory_mb(xms_trimmed).ok_or(MemoryError::InvalidXms)?)
    };
    let xmx_mb = if xmx_trimmed.is_empty() && allow_empty {
        None
    } else {
        Some(parse_jvm_memory_mb(xmx_trimmed).ok_or(MemoryError::InvalidXmx)?)
    };

    if let (Some(min), Some(max)) = (xms_mb, xmx_mb)
        && min > max
    {
        return Err(MemoryError::XmsExceedsXmx);
    }
    Ok(())
}

/// 解析 Linux `/proc/meminfo` 的 `MemTotal` 行并返回 MiB
pub fn parse_proc_meminfo(content: &str) -> Option<u64> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return (kb > 0).then_some(kb / 1024);
        }
    }
    None
}

/// 探测本机物理总内存（MiB）
pub fn detect_system_memory_mb() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let content = std::fs::read_to_string("/proc/meminfo").ok()?;
        parse_proc_meminfo(&content)
    }
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let bytes: u64 = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse()
            .ok()?;
        (bytes > 0).then_some(bytes / (1024 * 1024))
    }
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct MemoryStatusEx {
            dw_length: u32,
            dw_memory_load: u32,
            ull_total_phys: u64,
            ull_avail_phys: u64,
            ull_total_page_file: u64,
            ull_avail_page_file: u64,
            ull_total_virtual: u64,
            ull_avail_virtual: u64,
            ull_avail_extended_virtual: u64,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut status = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        (ok != 0 && status.ull_total_phys > 0).then_some(status.ull_total_phys / (1024 * 1024))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// 按系统物理内存返回推荐的 `(xms, xmx)` 字符串
pub fn recommended_memory(total_mb: u64) -> (String, String) {
    let (xms, xmx) = if total_mb <= 4096 {
        ("512M", "2G")
    } else if total_mb <= 8192 {
        ("1G", "3G")
    } else if total_mb <= 16384 {
        ("2G", "4G")
    } else if total_mb <= 32768 {
        ("2G", "6G")
    } else {
        ("2G", "8G")
    };
    (xms.to_string(), xmx.to_string())
}
