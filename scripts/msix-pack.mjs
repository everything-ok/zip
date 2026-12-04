#!/usr/bin/env node
/**
 * Extractr - Microsoft Store (MSIX) 打包脚本
 *
 * Tauri 2 目前没有内置 MSIX target（GitHub issue tauri-apps/tauri#4818 仍为 open），
 * 因此本脚本负责：
 *   1. 校验构建产物与工具链
 *   2. 组装 staging 目录（exe + 资源 + 图标 + AppxManifest）
 *   3. 调用 Windows SDK 的 MakeAppx 打出 .msix
 *   4. 用 MakeCert / SignTool 做本地测试签名（可选）
 *
 * 商店提交时 Microsoft 会重新签名，因此**正式提交不需要**代码签名证书。
 *
 * 用法：
 *   node scripts/msix-pack.mjs                # 打包
 *   node scripts/msix-pack.mjs --out D:\x.msix
 *   node scripts/msix-pack.mjs --no-build     # 复用已有的 release 构建
 *   node scripts/msix-pack.mjs --sign         # 本地测试签名（需自签证书）
 *
 * 前置条件：
 *   - Visual Studio Installer -> "Windows 11 SDK"（含 MakeAppx / MakeCert / SignTool）
 *   - Partner Center 已预留应用名，且 AppxManifest.xml 中的 Identity 已填入真实值
 */

import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, cpSync, readFileSync, writeFileSync, rmSync, readdirSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(__dirname, "..");
const TAURI_DIR = join(ROOT, "src-tauri");
const MSIX_DIR = join(TAURI_DIR, "msix");
// 尊重 CARGO_TARGET_DIR：CI 与沙箱环境常把产物重定向到别处，
// 硬编码 target/release 会导致脚本找不到刚构建出来的 exe。
const RELEASE_DIR = process.env.CARGO_TARGET_DIR
  ? join(process.env.CARGO_TARGET_DIR, "release")
  : join(ROOT, "target", "release");
const ICONS_DIR = join(TAURI_DIR, "icons");
const OUT_DIR = join(RELEASE_DIR, "bundle", "msix");

// ── 参数解析 ────────────────────────────────────────────────────────────────
const argv = process.argv.slice(2);
const has = (f) => argv.includes(f);
const argVal = (f, d) => {
  const i = argv.indexOf(f);
  return i >= 0 && argv[i + 1] ? argv[i + 1] : d;
};

const OPT_OUT = argVal("--out", null);
const OPT_NO_BUILD = has("--no-build");
const OPT_SIGN = has("--sign");

// ── 日志 ────────────────────────────────────────────────────────────────────
const log = (m) => console.log(`[msix] ${m}`);
const warn = (m) => console.warn(`[msix] WARN  ${m}`);
const die = (m) => {
  console.error(`[msix] ERROR ${m}`);
  process.exit(1);
};

// ── 1. 找 Windows SDK 工具 ─────────────────────────────────────────────────
/**
 * MakeAppx / MakeCert / SignTool 位于
 *   C:\Program Files (x86)\Windows Kits\10\bin\<ver>\<arch>\
 * 按版本号从新到旧、架构 x64 优先查找。
 */
function findSdkTool(toolName) {
  const kitsRoot = "C:\\Program Files (x86)\\Windows Kits\\10\\bin";
  if (!existsSync(kitsRoot)) return null;

  const versions = readdirSync(kitsRoot)
    .filter((v) => /^10\./.test(v))
    .sort((a, b) => compareVersion(b, a));

  const archPriority = ["x64", "x86", "arm64"];

  for (const ver of versions) {
    for (const arch of archPriority) {
      const p = join(kitsRoot, ver, arch, `${toolName}.exe`);
      if (existsSync(p)) return p;
    }
  }
  return null;
}

function compareVersion(a, b) {
  const pa = a.split(".").map(Number);
  const pb = b.split(".").map(Number);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] || 0) - (pb[i] || 0);
    if (d !== 0) return d;
  }
  return 0;
}

const MAKEAPPX = findSdkTool("MakeAppx");
const MAKECERT = findSdkTool("MakeCert");
const SIGNTOOL = findSdkTool("signtool");

if (!MAKEAPPX) {
  die(
    "未找到 MakeAppx.exe。\n" +
      "  安装方式：Visual Studio Installer -> 可选组件 -> \"Windows 11 SDK\"（含 MSIX 打包工具）\n" +
      "  或单独安装 Windows SDK：https://developer.microsoft.com/windows/downloads/windows-sdk/"
  );
}
log(`MakeAppx: ${MAKEAPPX}`);

// ── 2. 读取版本与 manifest ──────────────────────────────────────────────────
const tauriConf = JSON.parse(readFileSync(join(TAURI_DIR, "tauri.conf.json"), "utf8"));
const pkg = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf8"));

const APP_VERSION = tauriConf.version || pkg.version || "0.0.0";
const APP_NAME = tauriConf.productName || "Extractr";
const EXE_NAME = `${APP_NAME.toLowerCase()}.exe`; // Tauri 生成的 exe 名 = productName 小写

const manifestPath = join(MSIX_DIR, "AppxManifest.xml");
if (!existsSync(manifestPath)) die(`缺少 ${manifestPath}`);

const manifestRaw = readFileSync(manifestPath, "utf8");

// MSIX 版本号必须是 4 段，且最后一段为 0
const msixVersion = `${APP_VERSION}.0`;
if (!/^\d+\.\d+\.\d+\.\d+$/.test(msixVersion)) {
  die(`无法从版本 "${APP_VERSION}" 构造 MSIX 版本号 "${msixVersion}"`);
}

// ── 3. 校验 manifest 中的 Identity 是否还是占位符 ──────────────────────────
const PLACEHOLDER_PUBLISHER = "CN=Extractr Project";
const publisherMatch = manifestRaw.match(/Publisher="([^"]*)"/);
const publisher = publisherMatch ? publisherMatch[1] : "";
if (publisher === PLACEHOLDER_PUBLISHER) {
  warn("AppxManifest.xml 的 Identity 仍是占位符，提交前必须替换为 Partner Center 预留的真实值：");
  warn("  Partner Center -> 你的应用 -> 产品管理 -> 产品标识");
  warn("  需要更新 Identity/@Name、Identity/@Publisher、Properties/PublisherDisplayName");
}

if (Number(APP_VERSION.split(".")[0]) === 0) {
  warn(
    `应用主版本号为 0（${APP_VERSION}）。商店首次上传会拒绝以 0 开头的包版本，` +
      "建议先把应用版本提升到 1.0.0 或更高。"
  );
}

// ── 4. 构建（可选） ────────────────────────────────────────────────────────
if (!OPT_NO_BUILD) {
  log("构建 release（npm run tauri build -- --no-bundle）...");
  const npm = process.platform === "win32" ? "npm.cmd" : "npm";
  const r = spawnSync(npm, ["run", "tauri", "--", "build", "--no-bundle"], {
    cwd: ROOT,
    stdio: "inherit",
    shell: process.platform === "win32",
  });
  if (r.status !== 0) die(`构建失败（退出码 ${r.status}）`);
}

// ── 5. 组装 staging ────────────────────────────────────────────────────────
const exePath = join(RELEASE_DIR, EXE_NAME);
if (!existsSync(exePath)) {
  const found = readdirSync(RELEASE_DIR).filter((f) => f.toLowerCase().endsWith(".exe"));
  die(`未找到构建产物 ${exePath}\n  release 目录下的 exe: ${found.join(", ") || "(无)"}`);
}

const staging = join(OUT_DIR, "staging");
rmSync(staging, { recursive: true, force: true });
mkdirSync(staging, { recursive: true });
mkdirSync(join(staging, "images"), { recursive: true });
mkdirSync(join(staging, "resources"), { recursive: true });

// 可执行文件
cpSync(exePath, join(staging, EXE_NAME));
log(`staged exe: ${EXE_NAME} (${(readFileSync(exePath).length / 1048576).toFixed(2)} MB)`);

// 资源目录（Tauri 的 bundle.resources 在完整 bundle 构建后才会出现，
// --no-bundle 构建没有，因此这里对每个必需文件单独回退到源码位置）。
const resourcesDir = join(RELEASE_DIR, "resources");
if (existsSync(resourcesDir)) {
  cpSync(resourcesDir, join(staging, "resources"), { recursive: true });
  log("staged resources/");
}

// 应用图标（Tauri 运行时需要 resources/icon.ico）
const icoCandidates = [join(resourcesDir, "icon.ico"), join(ICONS_DIR, "icon.ico")];
const icoSrc = icoCandidates.find((p) => existsSync(p));
if (!icoSrc) die(`找不到 icon.ico（候选: ${icoCandidates.join(", ")}）`);
cpSync(icoSrc, join(staging, "resources", "icon.ico"));
log(`staged resources/icon.ico`);

// LICENSE / NOTICE / PRIVACY.md 必须随安装包分发
// （MIT 协议署名义务 + 微软商店对用户协议与隐私政策的要求）。
for (const legal of ["LICENSE", "NOTICE", "PRIVACY.md"]) {
  const candidates = [
    join(resourcesDir, legal),
    join(RELEASE_DIR, legal),
    join(ROOT, legal),
  ];
  const src = candidates.find((p) => existsSync(p));
  if (!src) die(`找不到 ${legal}（候选路径: ${candidates.join(", ")}）`);
  cpSync(src, join(staging, "resources", legal));
  log(`staged resources/${legal}`);
}

// 图标
const REQUIRED_ICONS = [
  "StoreLogo.png",
  "Square44x44Logo.png",
  "Square150x150Logo.png",
  "Square71x71Logo.png",
  "Square310x310Logo.png",
];
for (const ic of REQUIRED_ICONS) {
  const src = join(ICONS_DIR, ic);
  if (!existsSync(src)) die(`缺少图标 ${src}`);
  cpSync(src, join(staging, "images", ic));
}
log(`staged ${REQUIRED_ICONS.length} 个图标`);

// manifest（用脚本算出的版本号覆盖 manifest 里的 Version）
const manifestOut = manifestRaw.replace(
  /(<Identity\b[^>]*?\bVersion=")[^"]*(")/s,
  `$1${msixVersion}$2`
);
writeFileSync(join(staging, "AppxManifest.xml"), manifestOut, "utf8");
log(`manifest Version -> ${msixVersion}`);

// ── 6. 打包 ────────────────────────────────────────────────────────────────
const outFile = OPT_OUT
  ? resolve(OPT_OUT)
  : join(OUT_DIR, `${APP_NAME}_${msixVersion}_x64.msix`);
mkdirSync(dirname(outFile), { recursive: true });
rmSync(outFile, { force: true });

log(`打包 -> ${outFile}`);
try {
  execFileSync(MAKEAPPX, ["pack", "/d", staging, "/p", outFile, "/o"], {
    stdio: "inherit",
  });
} catch {
  die("MakeAppx 打包失败。常见原因：\n" +
    "  - AppxManifest.xml 的 Identity 值不合法（Publisher 格式应为 CN=xxx）\n" +
    "  - staging 目录缺少 manifest 引用的文件\n" +
    "  - 目标路径已存在（脚本已用 /o 覆盖）");
}

const size = (readFileSync(outFile).length / 1048576).toFixed(2);
log(`OK: ${outFile} (${size} MB)`);

// ── 7. 本地测试签名（可选） ────────────────────────────────────────────────
// 用自签证书签名后，可在本机双击安装测试。正式提交不需要 —— 商店会重新签名。
if (OPT_SIGN) {
  if (!MAKECERT || !SIGNTOOL) {
    die("--sign 需要 MakeCert.exe 与 signtool.exe（Windows SDK 提供）");
  }
  const pfx = join(OUT_DIR, "Extractr-Test.pfx");
  const pwd = "extractrtest";
  rmSync(pfx, { force: true });

  log("生成自签测试证书...");
  try {
    execFileSync(MAKECERT, ["-n", "CN=Extractr Test", "-r", "Sha256", "-ek", "S", "-ss", "My", "-sr", "CurrentUser", "-sk", pfx, "-n", "CN=Extractr Test"], {
      stdio: "inherit",
    });
  } catch (e) {
    warn(`MakeCert 执行失败：${e.message}`);
  }

  if (existsSync(pfx)) {
    log("签名...");
    try {
      execFileSync(
        SIGNTOOL,
        ["sign", "/fd", "SHA256", "/td", "SHA256", "/f", pfx, "/p", pwd, outFile],
        { stdio: "inherit" }
      );
      log("签名完成（仅供本地测试）");
    } catch (e) {
      warn(`signtool 失败：${e.message}`);
    }
  }
}

// ── 8. 后续步骤提示 ────────────────────────────────────────────────────────
console.log(`
[msix] 打包完成。

后续步骤：
  1. 在 Partner Center 预留应用名（类型选 "MSIX or PWA app"）
  2. 从「产品管理 -> 产品标识」复制三个值到 src-tauri/msix/AppxManifest.xml：
       Identity/@Name, Identity/@Publisher, Properties/PublisherDisplayName
  3. 重新运行本脚本，再上传 .msix
  4. 商店认证最长 3 个工作日

注意：
  - 商店会要求应用内提供「隐私政策」与「用户协议」入口（≤4 次点击可达）
  - 本项目以 MIT 协议开源，LICENSE / NOTICE 需随安装包分发（已在仓库根目录）
`);
