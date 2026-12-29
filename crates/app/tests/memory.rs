//! 内存参数校验与系统内存推荐测试

use app::memory::{
    MemoryError, parse_jvm_memory_mb, parse_proc_meminfo, recommended_memory, validate_memory_pair,
};
use frontend::validate_memory_code;

#[test]
fn parse_jvm_memory_units_and_invalid_inputs() {
    assert_eq!(parse_jvm_memory_mb("512M"), Some(512));
    assert_eq!(parse_jvm_memory_mb("512m"), Some(512));
    assert_eq!(parse_jvm_memory_mb("2G"), Some(2048));
    assert_eq!(parse_jvm_memory_mb(" 4g "), Some(4096));
    assert_eq!(parse_jvm_memory_mb("2048K"), Some(2));
    assert_eq!(parse_jvm_memory_mb("1025k"), Some(2));
    assert_eq!(parse_jvm_memory_mb("1048576"), Some(1));
    assert_eq!(parse_jvm_memory_mb("1048577"), Some(2));

    for bad in ["", "   ", "0", "0M", "0G", "-1G", "1.5G", "2T", "abc", "M"] {
        assert_eq!(parse_jvm_memory_mb(bad), None, "expected None for {bad:?}");
    }
}

#[test]
fn validate_memory_pair_matches_frontend_codes() {
    let cases = [
        ("512M", "2G", false, None, 0),
        ("2G", "2G", false, None, 0),
        ("", "", true, None, 0),
        ("512M", "", true, None, 0),
        ("", "2G", true, None, 0),
        ("", "2G", false, Some(MemoryError::InvalidXms), 1),
        ("bad", "2G", true, Some(MemoryError::InvalidXms), 1),
        ("512M", "", false, Some(MemoryError::InvalidXmx), 2),
        ("512M", "0G", true, Some(MemoryError::InvalidXmx), 2),
        ("4G", "2G", false, Some(MemoryError::XmsExceedsXmx), 3),
        ("2049M", "2G", true, Some(MemoryError::XmsExceedsXmx), 3),
    ];

    for (xms, xmx, allow_empty, expected, code) in cases {
        assert_eq!(
            validate_memory_pair(xms, xmx, allow_empty),
            expected.map_or(Ok(()), Err),
            "case ({xms:?}, {xmx:?}, {allow_empty})"
        );
        assert_eq!(
            validate_memory_code(xms, xmx, allow_empty),
            code,
            "frontend code case ({xms:?}, {xmx:?}, {allow_empty})"
        );
    }
}

#[test]
fn parse_meminfo_and_recommendations() {
    let sample = "\
MemTotal:       16384000 kB
MemFree:         4000000 kB
";
    assert_eq!(parse_proc_meminfo(sample), Some(16000));
    assert_eq!(parse_proc_meminfo("MemTotal: 0 kB\n"), None);
    assert_eq!(parse_proc_meminfo("NoTotalHere: 123 kB\n"), None);

    assert_eq!(recommended_memory(2048), ("512M".into(), "2G".into()));
    assert_eq!(recommended_memory(4096), ("512M".into(), "2G".into()));
    assert_eq!(recommended_memory(8192), ("1G".into(), "3G".into()));
    assert_eq!(recommended_memory(16384), ("2G".into(), "4G".into()));
    assert_eq!(recommended_memory(32768), ("2G".into(), "6G".into()));
    assert_eq!(recommended_memory(65536), ("2G".into(), "8G".into()));
}
