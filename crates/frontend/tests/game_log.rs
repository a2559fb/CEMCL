//! 实时游戏日志缓冲区测试

use frontend::game_log::{GameLogBuffer, LogLevel, MAX_LOG_LINES, classify_log_line};

#[test]
fn classify_log_levels() {
    assert_eq!(
        classify_log_line("[12:00:00] [main/INFO]: Starting game", false),
        LogLevel::Info
    );
    assert_eq!(
        classify_log_line("[12:00:00] [main/WARN]: Missing sound", false),
        LogLevel::Warn
    );
    assert_eq!(
        classify_log_line("[12:00:00] [Render thread/ERROR]: Failed", false),
        LogLevel::Error
    );
    assert_eq!(
        classify_log_line("java.lang.NullPointerException: boom", false),
        LogLevel::Error
    );
    assert_eq!(classify_log_line("FATAL crash", false), LogLevel::Error);
    assert_eq!(classify_log_line("Error: bad flag", false), LogLevel::Error);
    assert_eq!(
        classify_log_line("harmless stderr text", true),
        LogLevel::Stderr
    );
}

#[test]
fn ring_buffer_caps_filters_clears_and_exports() {
    let mut buf = GameLogBuffer::new();
    buf.set_version("1.21.1".into());
    let overflow: Vec<_> = (0..(MAX_LOG_LINES + 10))
        .map(|i| (format!("[main/INFO]: line-{i}"), false))
        .collect();
    buf.push_batch(overflow);
    assert_eq!(buf.len(), MAX_LOG_LINES);
    assert!(
        !buf.filtered("line-0", 0)
            .iter()
            .any(|e| e.text == "[main/INFO]: line-0")
    );
    assert_eq!(buf.filtered("line-5009", 0).len(), 1);

    buf.clear();
    assert!(buf.is_empty());
    buf.push_batch(vec![
        ("[main/INFO]: Alpha loaded".into(), false),
        ("[main/WARN]: Beta deprecated".into(), false),
        ("[main/ERROR]: Gamma failed".into(), false),
        ("Delta stderr".into(), true),
    ]);
    assert_eq!(buf.filtered("", 0).len(), 4);
    assert_eq!(buf.filtered("", 1).len(), 1);
    assert_eq!(buf.filtered("", 2).len(), 1);
    assert_eq!(buf.filtered("", 3).len(), 1);
    assert_eq!(buf.filtered("", 4).len(), 1);
    assert_eq!(buf.filtered("gamma", 1).len(), 1);
    assert_eq!(buf.export_text("beta", 0), "[main/WARN]: Beta deprecated");
}
