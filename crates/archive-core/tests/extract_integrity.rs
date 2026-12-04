//! 解压完整性回归：extracted_paths 记录（取消清理依据）与 mtime 恢复。
//!
//! 背景：extracted_paths 曾从未被 push，取消解压后已提交文件全部残留；
//! mtime 曾从不写回，解压产物丢失原始修改时间。

use std::io::Write;
use std::path::Path;
use std::time::SystemTime;

use archive_core::dispatcher;
use archive_core::progress::{AtomicCancel, NoopSink};
use archive_core::traits::{CancelToken, ExtractContext, ProgressSink};
use archive_core::types::ArchiveEntry;
use archive_core::{ExtractOptions, OverwritePolicy};

/// 在第 N 个条目开始时触发取消的 sink。
struct CancelOnEntry {
    after_index: usize,
    cancel: AtomicCancel,
}

impl CancelOnEntry {
    fn new(after_index: usize) -> Self {
        Self {
            after_index,
            cancel: AtomicCancel::new(),
        }
    }
}

impl ProgressSink for CancelOnEntry {
    fn on_entry_start(&self, index: usize, _total: usize, _entry: &ArchiveEntry) {
        if index >= self.after_index {
            self.cancel.cancel();
        }
    }
}

impl CancelToken for CancelOnEntry {
    fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut writer =
        zip::ZipWriter::new(std::fs::File::create(path).expect("create zip"));
    let options = zip::write::SimpleFileOptions::default().last_modified_time(
        zip::DateTime::from_date_and_time(2024, 6, 15, 12, 30, 20).expect("datetime"),
    );
    for (name, data) in entries {
        if name.ends_with('/') {
            writer
                .add_directory(name.trim_end_matches('/'), options)
                .expect("add dir entry");
        } else {
            writer.start_file(*name, options).expect("start entry");
            writer.write_all(data).expect("write entry");
        }
    }
    writer.finish().expect("finish zip");
}

#[test]
fn extracted_paths_recorded_on_success() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let archive = tmp.path().join("ok.zip");
    make_zip(
        &archive,
        &[
            ("docs/", b""), // zip crate 对 "docs/" 生成目录条目
            ("docs/a.txt", b"alpha"),
            ("b.txt", b"beta"),
        ],
    );

    let dest = tmp.path().join("out");
    let extractor = dispatcher::open(&archive).expect("open zip");
    let summary = extractor
        .extract(&ExtractContext {
            source: &archive,
            dest: &dest,
            options: &ExtractOptions {
                overwrite: OverwritePolicy::Overwrite,
                ..Default::default()
            },
            progress: &NoopSink,
            cancel: &AtomicCancel::new(),
        })
        .expect("extract");

    assert!(
        summary.extracted_paths.iter().any(|p| p == "docs/a.txt"),
        "文件必须被记录: {:?}",
        summary.extracted_paths
    );
    assert!(
        summary.extracted_paths.iter().any(|p| p == "b.txt"),
        "文件必须被记录: {:?}",
        summary.extracted_paths
    );
    assert!(
        summary.extracted_paths.iter().any(|p| p == "docs/" || p == "docs"),
        "目录必须被记录: {:?}",
        summary.extracted_paths
    );
}

#[test]
fn cancel_reports_committed_paths_for_cleanup() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let archive = tmp.path().join("cancel.zip");
    make_zip(
        &archive,
        &[("a.txt", b"first"), ("b.txt", b"second")],
    );

    let dest = tmp.path().join("out");
    let extractor = dispatcher::open(&archive).expect("open zip");
    let sink = CancelOnEntry::new(1); // 第 2 个条目开始时取消
    let summary = extractor
        .extract(&ExtractContext {
            source: &archive,
            dest: &dest,
            options: &ExtractOptions {
                overwrite: OverwritePolicy::Overwrite,
                ..Default::default()
            },
            progress: &sink,
            cancel: &sink,
        })
        .expect("extract");

    assert!(summary.cancelled, "必须报告取消");
    assert_eq!(
        summary.extracted_paths,
        vec!["a.txt".to_string()],
        "只应记录已提交的首个文件，上层据此清理"
    );
    // 模拟上层 cleanup_extracted：按记录清理后目标文件应不存在。
    for rel in &summary.extracted_paths {
        let _ = std::fs::remove_file(dest.join(rel));
    }
    assert!(!dest.join("a.txt").exists(), "清理后不应残留");
}

#[test]
fn mtime_restored_after_extract() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let archive = tmp.path().join("mtime.zip");
    make_zip(&archive, &[("a.txt", b"data")]);

    let dest = tmp.path().join("out");
    let extractor = dispatcher::open(&archive).expect("open zip");
    extractor
        .extract(&ExtractContext {
            source: &archive,
            dest: &dest,
            options: &ExtractOptions::default(),
            progress: &NoopSink,
            cancel: &AtomicCancel::new(),
        })
        .expect("extract");

    let mtime = std::fs::metadata(dest.join("a.txt"))
        .expect("extracted file")
        .modified()
        .expect("mtime");
    let unix = mtime
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("after epoch")
        .as_secs();
    // 2024-06-15 12:30:20 UTC（DOS 时间按 UTC 解释，2 秒粒度）
    let expected = 1718454620_u64;
    assert!(
        unix == expected || unix == expected + 1,
        "mtime 应为写入的时间（允许 2 秒 DOS 粒度偏差），实际 {unix}"
    );
}
