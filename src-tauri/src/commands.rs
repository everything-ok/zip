//! Tauri 命令：前端通过 `invoke` 调用，进度经 `Channel` 回流。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::Deserialize;

use tauri::async_runtime;
use tauri::ipc::Channel;
use tauri::{Manager, State};

use archive_core::creators;
use archive_core::traits::{CancelToken, CreateContext, CreateOptions, CreateSource, ExtractContext};
use archive_core::{dispatcher, ExtractOptions, ExtractSummary, OverwritePolicy};

use crate::adapter::ChannelSink;
use crate::events::{
    ArchiveErrorDto, EntryDto, ExtractRequest, ListRequest, ProgressEvent, SummaryDto,
};
use crate::state::AppState;

/// 包装 `Arc<AtomicBool>` 实现 `CancelToken`，跨 spawn_blocking 共享。
struct ArcCancel(Arc<AtomicBool>);
impl CancelToken for ArcCancel {
    fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// 探测归档格式。
#[tauri::command]
pub async fn detect_format(path: String) -> Result<String, String> {
    async_runtime::spawn_blocking(move || {
        archive_core::detect::detect_format(&PathBuf::from(&path))
            .map(|format| format.to_string())
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// 列出归档条目。返回结构化错误，便于前端区分“需要密码”与其他失败。
#[tauri::command]
pub async fn list_archive(req: ListRequest) -> Result<Vec<EntryDto>, ArchiveErrorDto> {
    async_runtime::spawn_blocking(move || {
        let extractor = dispatcher::open(&PathBuf::from(&req.path))
            .map_err(|error| ArchiveErrorDto::from_anyhow(&error))?;
        let entries = extractor
            .list(&PathBuf::from(&req.path), req.password.as_deref())
            .map_err(|error| ArchiveErrorDto::from_anyhow(&error))?;
        Ok(entries
            .into_iter()
            .map(|entry| EntryDto {
                path: entry.path,
                size: entry.size,
                compressed_size: entry.compressed_size,
                is_dir: entry.is_dir,
                is_encrypted: entry.is_encrypted,
                modified: entry.modified,
            })
            .collect())
    })
    .await
    .map_err(|error| ArchiveErrorDto::new("io", error.to_string()))?
}

/// 解压（核心命令）。进度经 `on_progress` Channel 流式推送。
#[tauri::command]
pub async fn extract_archive(
    req: ExtractRequest,
    on_progress: Channel<ProgressEvent>,
    state: State<'_, AppState>,
) -> Result<SummaryDto, ArchiveErrorDto> {
    let cancel = Arc::new(AtomicBool::new(false));
    // 拒绝重复 task_id 与并发超限，避免旧任务令牌被覆盖或资源耗尽。
    match state.register_task(&req.task_id, cancel.clone()).await {
        Ok(_) => {}
        Err(crate::state::RegisterError::Duplicate(_)) => {
            let error = ArchiveErrorDto::new("duplicate_task", "任务 ID 已存在");
            let _ = on_progress.send(ProgressEvent::Error {
                error: error.clone(),
            });
            return Err(error);
        }
        Err(crate::state::RegisterError::TooMany(current)) => {
            let error = ArchiveErrorDto::new(
                "too_many_tasks",
                format!("并发任务已达上限 {}（当前 {}）", crate::state::MAX_CONCURRENT_TASKS, current),
            );
            let _ = on_progress.send(ProgressEvent::Error {
                error: error.clone(),
            });
            return Err(error);
        }
    }

    let source = PathBuf::from(&req.source);
    let dest = PathBuf::from(&req.dest);
    let dest_for_cleanup = dest.clone();
    let options = parse_options(&req);
    let progress = ChannelSink::new(on_progress.clone());
    let cancel_tok = ArcCancel(cancel.clone());
    let entries = req.entries;

    // spawn_blocking 的 join 结果先保存，任何路径都先清理任务表再返回。
    let join_result = async_runtime::spawn_blocking(move || {
        let extractor = dispatcher::open(&source)?;
        let context = ExtractContext {
            source: &source,
            dest: &dest,
            options: &options,
            progress: &progress,
            cancel: &cancel_tok,
        };
        match &entries {
            Some(list) if !list.is_empty() => extractor.extract_entries(&context, list),
            _ => extractor.extract(&context),
        }
    })
    .await;

    // 统一清理：无论成功/失败/取消/panic 都按令牌归属移除当前任务。
    state.drop_task(&req.task_id, &cancel).await;

    // JoinError（panic / 运行时取消）必须先清理任务表再返回。
    let extract_result = match join_result {
        Ok(inner) => inner,
        Err(error) => {
            let dto = ArchiveErrorDto::new("io", format!("解压任务异常: {error}"));
            let _ = on_progress.send(ProgressEvent::Error { error: dto.clone() });
            return Err(dto);
        }
    };

    match extract_result {
        Ok(summary) if summary.cancelled => {
            // 取消时清理 dest 中已提交的残留文件。
            cleanup_extracted(&dest_for_cleanup, &summary.extracted_paths);
            let _ = on_progress.send(ProgressEvent::Cancelled);
            Err(ArchiveErrorDto::new("cancelled", "操作已取消"))
        }
        Ok(summary) => {
            let dto = SummaryDto {
                entries_extracted: summary.entries_extracted,
                entries_skipped: summary.entries_skipped,
                bytes_written: summary.bytes_written,
                cancelled: summary.cancelled,
                extracted_paths: summary.extracted_paths,
            };
            let _ = on_progress.send(ProgressEvent::Finished {
                summary: dto.clone(),
            });
            Ok(dto)
        }
        Err(error) => {
            let dto = ArchiveErrorDto::from_anyhow(&error);
            let _ = on_progress.send(ProgressEvent::Error { error: dto.clone() });
            Err(dto)
        }
    }
}

/// 取消进行中的任务。
#[tauri::command]
pub async fn cancel_extraction(task_id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.cancel_task(&task_id).await;
    Ok(())
}

#[derive(Deserialize)]
pub struct CreateRequest {
    pub task_id: String,
    pub dest: String,
    pub sources: Vec<CreateSourceDto>,
    pub password: Option<String>,
    pub level: Option<i32>,
}

#[derive(Deserialize)]
pub struct CreateSourceDto {
    pub fs_path: String,
    pub archive_path: String,
}

/// 创建归档（支持 .zip/.7z/.tar.gz/.tar.xz/.tar）。进度经 `on_progress` Channel 流式推送。
#[tauri::command]
pub async fn create_archive(
    req: CreateRequest,
    on_progress: Channel<ProgressEvent>,
    state: State<'_, AppState>,
) -> Result<SummaryDto, ArchiveErrorDto> {
    let cancel = Arc::new(AtomicBool::new(false));
    match state.register_task(&req.task_id, cancel.clone()).await {
        Ok(_) => {}
        Err(crate::state::RegisterError::Duplicate(_)) => {
            let error = ArchiveErrorDto::new("duplicate_task", "任务 ID 已存在");
            let _ = on_progress.send(ProgressEvent::Error {
                error: error.clone(),
            });
            return Err(error);
        }
        Err(crate::state::RegisterError::TooMany(current)) => {
            let error = ArchiveErrorDto::new(
                "too_many_tasks",
                format!(
                    "并发任务已达上限 {}（当前 {}）",
                    crate::state::MAX_CONCURRENT_TASKS,
                    current
                ),
            );
            let _ = on_progress.send(ProgressEvent::Error {
                error: error.clone(),
            });
            return Err(error);
        }
    }

    let dest = PathBuf::from(&req.dest);
    let dest_for_cleanup = dest.clone();
    let sources: Vec<CreateSource> = req
        .sources
        .into_iter()
        .map(|s| CreateSource {
            fs_path: PathBuf::from(&s.fs_path),
            archive_path: s.archive_path,
        })
        .collect();
    let options = CreateOptions {
        password: req.password,
        level: req.level,
    };
    let progress = ChannelSink::new(on_progress.clone());
    let cancel_tok = ArcCancel(cancel.clone());

    let join_result = async_runtime::spawn_blocking(move || {
        let creator = creators::creator_for_path(&dest)?;
        let ctx = CreateContext {
            dest: &dest,
            sources: &sources,
            options: &options,
            progress: &progress,
            cancel: &cancel_tok,
        };
        creator.create(&ctx)
    })
    .await;

    state.drop_task(&req.task_id, &cancel).await;

    let create_result = match join_result {
        Ok(inner) => inner,
        Err(error) => {
            let dto = ArchiveErrorDto::new("io", format!("创建任务异常: {error}"));
            let _ = on_progress.send(ProgressEvent::Error {
                error: dto.clone(),
            });
            return Err(dto);
        }
    };

    match create_result {
        Ok(summary) if summary.cancelled => {
            // 取消时清理 dest 中已提交的残留文件。
            cleanup_extracted(&dest_for_cleanup, &summary.extracted_paths);
            let _ = on_progress.send(ProgressEvent::Cancelled);
            Err(ArchiveErrorDto::new("cancelled", "操作已取消"))
        }
        Ok(summary) => {
            let dto = SummaryDto {
                entries_extracted: summary.entries_extracted,
                entries_skipped: summary.entries_skipped,
                bytes_written: summary.bytes_written,
                cancelled: summary.cancelled,
                extracted_paths: summary.extracted_paths,
            };
            let _ = on_progress.send(ProgressEvent::Finished {
                summary: dto.clone(),
            });
            Ok(dto)
        }
        Err(error) => {
            let dto = ArchiveErrorDto::from_anyhow(&error);
            let _ = on_progress.send(ProgressEvent::Error {
                error: dto.clone(),
            });
            Err(dto)
        }
    }
}

#[derive(Deserialize)]
pub struct ConvertRequest {
    pub task_id: String,
    pub source: String,
    pub dest: String,
    pub password: Option<String>,
    pub dest_password: Option<String>,
    pub level: Option<i32>,
}

/// 格式转换：解压源归档到临时目录，再用目标格式创建器重新打包。
#[tauri::command]
pub async fn convert_archive(
    req: ConvertRequest,
    on_progress: Channel<ProgressEvent>,
    state: State<'_, AppState>,
) -> Result<SummaryDto, ArchiveErrorDto> {
    let cancel = Arc::new(AtomicBool::new(false));
    match state.register_task(&req.task_id, cancel.clone()).await {
        Ok(_) => {}
        Err(crate::state::RegisterError::Duplicate(_)) => {
            let error = ArchiveErrorDto::new("duplicate_task", "任务 ID 已存在");
            let _ = on_progress.send(ProgressEvent::Error { error: error.clone() });
            return Err(error);
        }
        Err(crate::state::RegisterError::TooMany(current)) => {
            let error = ArchiveErrorDto::new(
                "too_many_tasks",
                format!(
                    "并发任务已达上限 {}（当前 {}）",
                    crate::state::MAX_CONCURRENT_TASKS,
                    current
                ),
            );
            let _ = on_progress.send(ProgressEvent::Error { error: error.clone() });
            return Err(error);
        }
    }

    let source = PathBuf::from(&req.source);
    let dest = PathBuf::from(&req.dest);
    let src_password = req.password;
    let dest_password = req.dest_password;
    let level = req.level;
    let progress = ChannelSink::new(on_progress.clone());
    let cancel_tok = ArcCancel(cancel.clone());

    let join_result = async_runtime::spawn_blocking(move || {
        convert_impl(&source, &dest, src_password, dest_password, level, &progress, &cancel_tok)
    })
    .await;

    state.drop_task(&req.task_id, &cancel).await;

    let result = match join_result {
        Ok(inner) => inner,
        Err(error) => {
            let dto = ArchiveErrorDto::new("io", format!("转换任务异常: {error}"));
            let _ = on_progress.send(ProgressEvent::Error { error: dto.clone() });
            return Err(dto);
        }
    };

    match result {
        Ok(summary) if summary.cancelled => {
            let _ = on_progress.send(ProgressEvent::Cancelled);
            Err(ArchiveErrorDto::new("cancelled", "操作已取消"))
        }
        Ok(summary) => {
            let dto = SummaryDto {
                entries_extracted: summary.entries_extracted,
                entries_skipped: summary.entries_skipped,
                bytes_written: summary.bytes_written,
                cancelled: summary.cancelled,
                extracted_paths: summary.extracted_paths,
            };
            let _ = on_progress.send(ProgressEvent::Finished { summary: dto.clone() });
            Ok(dto)
        }
        Err(error) => {
            let dto = ArchiveErrorDto::from_anyhow(&error);
            let _ = on_progress.send(ProgressEvent::Error { error: dto.clone() });
            Err(dto)
        }
    }
}

/// 格式转换内部实现：解压到临时目录 → 收集文件 → 创建目标归档。
fn convert_impl(
    source: &std::path::Path,
    dest: &std::path::Path,
    src_password: Option<String>,
    dest_password: Option<String>,
    level: Option<i32>,
    progress: &ChannelSink,
    cancel: &ArcCancel,
) -> anyhow::Result<ExtractSummary> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CONVERT_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = CONVERT_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = std::env::temp_dir()
        .join(format!("extractr-convert-{}-{}", std::process::id(), seq));
    std::fs::create_dir_all(&tmp)?;

    // 阶段一：解压源归档到临时目录。
    let extractor = dispatcher::open(source)?;
    let src_opts = ExtractOptions {
        password: src_password,
        overwrite: OverwritePolicy::Overwrite,
        ..Default::default()
    };
    let ctx = ExtractContext {
        source,
        dest: &tmp,
        options: &src_opts,
        progress,
        cancel,
    };
    let extract_summary = extractor
        .extract(&ctx)
        .inspect_err(|_| {
            // 解压失败时清理临时目录，避免残留。
            let _ = std::fs::remove_dir_all(&tmp);
        })?;

    // 解压被取消：不继续创建残缺归档，清理并返回取消。
    if extract_summary.cancelled {
        let _ = std::fs::remove_dir_all(&tmp);
        return Ok(extract_summary);
    }

    // 阶段二：收集临时目录文件作为创建源。
    let mut sources: Vec<archive_core::traits::CreateSource> = Vec::new();
    collect_sources(&tmp, "", &mut sources).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&tmp);
    })?;

    // 阶段三：创建目标归档。
    let creator = creators::creator_for_path(dest).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&tmp);
    })?;
    let create_opts = archive_core::traits::CreateOptions {
        password: dest_password,
        level,
    };
    let create_ctx = archive_core::traits::CreateContext {
        dest,
        sources: &sources,
        options: &create_opts,
        progress,
        cancel,
    };
    let summary = creator
        .create(&create_ctx)
        .inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&tmp);
        })?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(summary)
}

/// 递归收集目录下所有文件作为创建源。
fn collect_sources(
    base: &std::path::Path,
    prefix: &str,
    out: &mut Vec<archive_core::traits::CreateSource>,
) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(base)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let archive_path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if entry.file_type()?.is_dir() {
            // 空目录也要作为归档条目保留（创建器支持 add_directory/new_directory）。
            if std::fs::read_dir(&path)?.next().is_none() {
                let dir_archive_path = format!("{archive_path}/");
                out.push(archive_core::traits::CreateSource {
                    fs_path: path,
                    archive_path: dir_archive_path,
                });
            } else {
                collect_sources(&path, &archive_path, out)?;
            }
        } else {
            out.push(archive_core::traits::CreateSource {
                fs_path: path,
                archive_path,
            });
        }
    }
    Ok(())
}

/// 测试归档完整性（CRC 校验，不写盘）。
#[tauri::command]
pub async fn test_archive(
    source: String,
    password: Option<String>,
    on_progress: Channel<ProgressEvent>,
) -> Result<SummaryDto, ArchiveErrorDto> {
    let cancel = Arc::new(AtomicBool::new(false));
    let source = PathBuf::from(&source);
    let options = ExtractOptions {
        password,
        ..Default::default()
    };
    let progress = ChannelSink::new(on_progress.clone());
    let cancel_tok = ArcCancel(cancel.clone());

    let join_result = async_runtime::spawn_blocking(move || {
        let extractor = dispatcher::open(&source)?;
        let ctx = ExtractContext {
            source: &source,
            dest: std::path::Path::new(""),
            options: &options,
            progress: &progress,
            cancel: &cancel_tok,
        };
        extractor.test(&ctx)
    })
    .await;

    let result = match join_result {
        Ok(inner) => inner,
        Err(error) => {
            let dto = ArchiveErrorDto::new("io", format!("测试任务异常: {error}"));
            let _ = on_progress.send(ProgressEvent::Error { error: dto.clone() });
            return Err(dto);
        }
    };

    match result {
        Ok(summary) => {
            let dto = SummaryDto {
                entries_extracted: summary.entries_extracted,
                entries_skipped: summary.entries_skipped,
                bytes_written: summary.bytes_written,
                cancelled: summary.cancelled,
                extracted_paths: summary.extracted_paths,
            };
            let _ = on_progress.send(ProgressEvent::Finished { summary: dto.clone() });
            Ok(dto)
        }
        Err(error) => {
            let dto = ArchiveErrorDto::from_anyhow(&error);
            let _ = on_progress.send(ProgressEvent::Error { error: dto.clone() });
            Err(dto)
        }
    }
}

/// 检查 GitHub 最新版本。返回最新版本号与下载页 URL（无新版本返回 None）。
#[tauri::command]
pub async fn check_update() -> Result<Option<UpdateInfo>, String> {
    let url = "https://api.github.com/repos/everything-ok/zip/releases/latest";
    let client = reqwest::Client::builder()
        .user_agent(format!("Extractr-Updater/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let body: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let tag = body
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let html_url = body
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("https://github.com/everything-ok/zip/releases")
        .to_string();
    // 安全校验：仅允许 github.com 域名，防止 API 被篡改后引导用户访问恶意 URL。
    let safe_url = if html_url
        .starts_with("https://github.com/")
        || html_url.starts_with("https://www.github.com/")
    {
        html_url
    } else {
        "https://github.com/everything-ok/zip/releases".to_string()
    };
    // tag_name 形如 "v0.2.0"，去掉前导 v 比较版本。
    let latest = tag.trim_start_matches('v').to_string();
    let current = env!("CARGO_PKG_VERSION");
    // 语义版本比较：仅当 latest > current 才提示更新，避免降级误报。
    if newer_than(&latest, current) {
        Ok(Some(UpdateInfo {
            version: latest,
            url: safe_url,
        }))
    } else {
        Ok(None)
    }
}

/// 简易语义版本比较：a 是否严格大于 b。解析 `major.minor.patch`，失败按字符串比较。
fn newer_than(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.split('.').filter_map(|p| p.parse::<u64>().ok()).collect()
    };
    let (av, bv) = (parse(a), parse(b));
    if av.is_empty() || bv.is_empty() {
        return a != b && a > b;
    }
    for i in 0..av.len().max(bv.len()) {
        let an = av.get(i).copied().unwrap_or(0);
        let bn = bv.get(i).copied().unwrap_or(0);
        if an != bn {
            return an > bn;
        }
    }
    false
}

/// 更新信息 DTO。
#[derive(serde::Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub url: String,
}

/// 前端 ready 后取回首启动作（文件关联/右键启动时 emit 可能因 webview 未就绪丢失）。
/// 返回 `Some(action)` 表示有待处理动作，前端据此加载；`None` 表示无。
#[tauri::command]
pub async fn pop_pending_open() -> Result<Option<PendingOpenDto>, String> {
    let action = crate::PENDING_OPEN
        .lock()
        .map_err(|e| e.to_string())?
        .take();
    let dto = action.map(|a| {
        let (action_str, path) = match a {
            crate::OpenAction::Open { path } => ("open", path),
            crate::OpenAction::ExtractHere { path } => ("extractHere", path),
            crate::OpenAction::ExtractToSubdir { path } => ("extractToSubdir", path),
            crate::OpenAction::Compress { path } => ("compress", path),
        };
        PendingOpenDto {
            action: action_str.to_string(),
            path,
        }
    });
    Ok(dto)
}

/// 待处理首启动作 DTO（前端消费）。
#[derive(serde::Serialize)]
pub struct PendingOpenDto {
    pub action: String,
    pub path: String,
}

/// 打开系统"默认应用"设置页，供前端引导设默认程序。
/// Windows: ms-settings:defaultapps
/// macOS: 系统设置（无精确 deep-link 到默认应用页）
#[tauri::command]
pub async fn open_default_apps_settings() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        tauri_plugin_opener::open_url("ms-settings:defaultapps", None::<&str>)
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        tauri_plugin_opener::open_url("x-apple.systempreferences:", None::<&str>)
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        // Linux: 无统一默认应用设置页，静默忽略
    }
    Ok(())
}

fn parse_options(req: &ExtractRequest) -> ExtractOptions {
    let overwrite = match req.overwrite.as_str() {
        "overwrite" => OverwritePolicy::Overwrite,
        "rename" => OverwritePolicy::Rename,
        "error" => OverwritePolicy::Error,
        _ => OverwritePolicy::Skip,
    };
    ExtractOptions {
        password: req.password.clone(),
        overwrite,
        ..Default::default()
    }
}

/// 获取文件大小（供前端反馈表单校验视频体积）。失败返回 0。
#[tauri::command]
pub async fn file_size(path: String) -> Result<u64, String> {
    Ok(std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0))
}

/// 读取随安装包分发的开源许可文件（LICENSE / NOTICE）。
///
/// 这两个文件通过 `bundle.resources` 打进安装目录，位于资源根下。
/// MIT 协议要求"软件的所有副本或实质部分"都附带许可文本，
/// 因此应用内展示它们是署名义务的一部分，而不只是锦上添花。
///
/// 优先读资源目录（发布包的真实路径）；开发模式下资源目录可能不存在，
/// 此时回退到编译期内嵌的副本，保证开发与生产表现一致。
#[tauri::command]
pub async fn read_license_file(
    app: tauri::AppHandle,
    name: String,
) -> Result<String, String> {
    // 只允许读取白名单内的文件，避免被当作任意文件读取入口。
    let embedded = match name.as_str() {
        "LICENSE" => EMBEDDED_LICENSE,
        "NOTICE" => EMBEDDED_NOTICE,
        "PRIVACY.md" => EMBEDDED_PRIVACY,
        other => return Err(format!("不允许读取的文件: {other}")),
    };

    // Tauri 在 Windows 上把 bundle.resources 放到资源目录下的 resources/ 子目录，
    // 但不同平台/打包方式的布局不完全一致，因此依次尝试几个候选路径。
    if let Ok(resource_dir) = app.path().resource_dir() {
        for candidate in [
            resource_dir.join("resources").join(&name),
            resource_dir.join(&name),
        ] {
            if let Ok(text) = std::fs::read_to_string(&candidate) {
                return Ok(text);
            }
        }
    }
    Ok(embedded.to_string())
}

/// 应用版本号（前端显示用，避免硬编码与构建产物不一致）。
#[tauri::command]
pub async fn app_version(app: tauri::AppHandle) -> Result<String, String> {
    Ok(app.package_info().version.to_string())
}

/// 编译期内嵌的许可文本，作为资源目录不可用时的回退。
const EMBEDDED_LICENSE: &str = include_str!("../../LICENSE");
const EMBEDDED_NOTICE: &str = include_str!("../../NOTICE");
const EMBEDDED_PRIVACY: &str = include_str!("../../PRIVACY.md");

/// 删除源文件（解压/压缩完成后按设置删除原文件）。静默忽略失败。
#[tauri::command]
pub async fn delete_source(path: String) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    if p.is_file() {
        let _ = std::fs::remove_file(p);
    } else if p.is_dir() {
        let _ = std::fs::remove_dir_all(p);
    }
    Ok(())
}

/// 取消时清理 dest 中已提交的残留文件。
/// 先删文件再删目录（目录按路径深度降序，子目录先于父目录），
/// 否则目录尚非空时 remove_dir 会失败。静默忽略删除失败（文件可能被占用）。
fn cleanup_extracted(dest: &std::path::Path, paths: &[String]) {
    let full = |rel: &String| archive_core::safety::extended_length(&dest.join(rel));
    for rel in paths {
        let full = full(rel);
        if full.is_file() {
            let _ = std::fs::remove_file(&full);
        }
    }
    let mut dirs: Vec<&String> = paths.iter().filter(|rel| full(rel).is_dir()).collect();
    dirs.sort_by(|a, b| b.len().cmp(&a.len()));
    for rel in dirs {
        let _ = std::fs::remove_dir(full(rel));
    }
    // 尝试清理 dest 本身（若已空则删除，非空则保留）。
    let _ = std::fs::remove_dir(dest);
}
