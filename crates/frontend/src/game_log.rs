//! 实时游戏日志缓冲区：级别分类、上限淘汰、搜索过滤与导出文本拼接

use std::collections::VecDeque;

/// 默认最大保留日志行数，防止长会话内存无限增长
pub const MAX_LOG_LINES: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
    Stderr,
}

impl LogLevel {
    /// 与 Slint `GameLogRow.level` 约定的整数编码
    pub fn as_code(self) -> i32 {
        match self {
            LogLevel::Info => 0,
            LogLevel::Warn => 1,
            LogLevel::Error => 2,
            LogLevel::Stderr => 3,
        }
    }

    pub fn matches_filter(self, filter: i32) -> bool {
        match filter {
            1 => self == LogLevel::Error,
            2 => self == LogLevel::Warn,
            3 => self == LogLevel::Info,
            4 => self == LogLevel::Stderr,
            _ => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub level: LogLevel,
    pub text: String,
}

/// 根据输出流与常见的 Log4j / JVM 关键字判断日志级别
pub fn classify_log_line(line: &str, is_stderr: bool) -> LogLevel {
    if is_stderr {
        return LogLevel::Stderr;
    }
    let upper = line.to_ascii_uppercase();
    if upper.contains("/ERROR]")
        || upper.contains("[ERROR]")
        || upper.contains("FATAL")
        || upper.contains("EXCEPTION")
        || upper.contains("ERROR:")
    {
        LogLevel::Error
    } else if upper.contains("/WARN]") || upper.contains("[WARN]") {
        LogLevel::Warn
    } else {
        LogLevel::Info
    }
}

/// 游戏输出环形缓冲区（超出容量时淘汰最早条目）
pub struct GameLogBuffer {
    version: String,
    entries: VecDeque<LogEntry>,
    cap: usize,
}

impl Default for GameLogBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl GameLogBuffer {
    pub fn new() -> Self {
        Self::with_capacity(MAX_LOG_LINES)
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self {
            version: String::new(),
            entries: VecDeque::new(),
            cap: cap.max(1),
        }
    }

    pub fn set_version(&mut self, version: String) {
        self.version = version;
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn push_batch(&mut self, batch: Vec<(String, bool)>) {
        for (text, is_stderr) in batch {
            if self.entries.len() >= self.cap {
                self.entries.pop_front();
            }
            let level = classify_log_line(&text, is_stderr);
            self.entries.push_back(LogEntry { level, text });
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 按关键词（不区分大小写）和级别过滤日志（0=全部，1=Error，2=Warn，3=Info，4=Stderr）
    pub fn filtered(&self, query: &str, level_filter: i32) -> Vec<LogEntry> {
        let needle = query.trim().to_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                entry.level.matches_filter(level_filter)
                    && (needle.is_empty() || entry.text.to_lowercase().contains(&needle))
            })
            .cloned()
            .collect()
    }

    /// 生成当前过滤结果对应的纯文本导出内容
    pub fn export_text(&self, query: &str, level_filter: i32) -> String {
        self.filtered(query, level_filter)
            .into_iter()
            .map(|entry| entry.text)
            .collect::<Vec<_>>()
            .join("\n")
    }
}
