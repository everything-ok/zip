fn main() {
    // 自带 manifest 启用 longPathAware：配合 safety.rs 的 \\?\ 扩展路径，
    // 绕过 260 字符 MAX_PATH 限制（OS 侧还需 LongPathsEnabled 策略开启）。
    let manifest = include_str!("windows-app-manifest.xml");
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .windows_attributes(tauri_build::WindowsAttributes::new().app_manifest(manifest)),
    )
    .expect("tauri build failed")
}
