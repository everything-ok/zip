//! src-tauri 命令层与错误映射单元测试。
//!
//! `parse_open_action` 与 `ArchiveErrorDto::from_anyhow` 是纯逻辑，不依赖 Tauri 运行时，
//! 提取为独立可测函数。这里通过 `extractr_lib` crate 内联测试覆盖。

use extractr_lib::events::ArchiveErrorDto;

#[test]
fn from_anyhow_password_required() {
    let err = anyhow::anyhow!("归档已加密，需要密码");
    let dto = ArchiveErrorDto::from_anyhow(&err);
    // 字符串兜底命中 "密码" 关键词。
    assert_eq!(dto.code, "password_required");
}

#[test]
fn from_anyhow_concrete_archive_error() {
    use archive_core::error::ArchiveError;
    let err: anyhow::Error = ArchiveError::WrongPassword.into();
    let dto = ArchiveErrorDto::from_anyhow(&err);
    assert_eq!(dto.code, "wrong_password");
}

#[test]
fn from_anyhow_bomb_detected() {
    use archive_core::error::ArchiveError;
    let err: anyhow::Error = ArchiveError::BombDetected {
        current: 9999,
        max: 1000,
    }
    .into();
    let dto = ArchiveErrorDto::from_anyhow(&err);
    assert_eq!(dto.code, "bomb_detected");
}

#[test]
fn from_anyhow_cancelled() {
    use archive_core::error::ArchiveError;
    let err: anyhow::Error = ArchiveError::Cancelled.into();
    let dto = ArchiveErrorDto::from_anyhow(&err);
    assert_eq!(dto.code, "cancelled");
}

/// 回归：copy_stream 把超限错误装进 io::Error payload 后，错误码不得退化为 "io"。
#[test]
fn from_anyhow_file_too_large_wrapped_in_io_error() {
    use archive_core::extractors::copy_stream;
    use archive_core::progress::NoopSink;
    use archive_core::types::ExtractLimits;

    let limits = ExtractLimits {
        max_file_bytes: 8,
        ..Default::default()
    };
    let result = copy_stream(
        std::io::repeat(0),
        std::io::sink(),
        &NoopSink,
        &archive_core::progress::AtomicCancel::new(),
        0,
        16,
        16,
        &limits,
    );
    let io_err = result.expect_err("超限必须被拒绝");
    let err: anyhow::Error = io_err.into();
    assert_eq!(ArchiveErrorDto::from_anyhow(&err).code, "file_too_large");
}

/// 回归：zip 条目 CRC 失败返回 "Invalid checksum" io 错误，须映射为 corrupt 而非 io。
#[test]
fn from_anyhow_checksum_error_is_corrupt() {
    let err: anyhow::Error = std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "Invalid checksum (CRC) mismatch",
    )
    .into();
    let dto = ArchiveErrorDto::from_anyhow(&err);
    assert_eq!(dto.code, "corrupt", "CRC 错误不得误报为读写错误");
}
