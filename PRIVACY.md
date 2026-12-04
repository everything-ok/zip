# 隐私政策 / Privacy Policy

**Extractr** · 最近更新：2026-12-04

## 摘要

Extractr 是一款**完全离线运行**的桌面解压工具。它不上传、不收集、不共享任何用户数据。

## 我们不收集什么

Extractr **没有**服务器端、**没有**账号系统、**没有**遥测、**没有**广告 SDK、**没有**崩溃上报。

具体来说，我们不会收集：

- 任何个人身份信息（姓名、邮箱、电话等）
- 任何文件内容、文件名或文件路径
- 任何使用统计（解压次数、启动次数、崩溃频率等）
- 任何设备标识、IP 地址或位置信息

## 应用会写到本地的东西

Extractr 需要在磁盘上工作，但它写入的数据全部留在你自己的机器上：

| 内容 | 位置 | 说明 |
| --- | --- | --- |
| 用户设置（主题、语言、解压策略） | 系统应用数据目录 | 纯本地，不上传 |
| 密码记忆 | 系统应用数据目录 | 仅在你勾选"记住密码"时写入 |
| 最近使用的目标目录 | 系统应用数据目录 | 仅本地，用于快速选择 |
| 解压产物 | 你选择的目标目录 | 由你决定放在哪 |

解压功能按需读取你主动选择或拖入的压缩包。应用不会扫描你的磁盘、不会读取压缩包以外的文件。

## 唯一一次网络访问

「检查更新」功能会访问 GitHub Releases API (`api.github.com`) 查询是否有新版本。这个请求**不包含**任何个人信息，只是拉取公开的版本号和下载链接。

你可以在「设置 → 自动检查更新」中关闭它。关闭后应用不会发起任何网络请求。

## 反馈功能

应用内的「反馈问题」表单会生成一封邮件并用你本机的默认邮件客户端打开。**邮件内容由你自己填写和发送**，我们（这个项目）无法自动接收、也无法在你发送前看到任何内容。你也可以完全不使用这个功能。

## 第三方组件

Extractr 使用了若干开源库（完整清单见 [NOTICE](NOTICE)）。这些库在本应用中**仅用于本地解压运算，不发起任何网络请求**。

如果你的系统缺少 Microsoft Edge WebView2 运行时（Windows 上用于渲染界面），安装程序会从微软官方渠道下载该运行时。这是微软组件的行为，与 Extractr 无关。

## 儿童隐私

Extractr 不面向儿童收集数据，因此不存在收集儿童个人信息的问题。

## 开源透明

Extractr 以 MIT 协议开源，源代码完全公开。你可以自行审计本应用的每一条网络访问与磁盘写入行为 —— 这正是开源的意义所在。

## 变更

本政策如有变更，会在仓库的提交历史中留下记录，并同步更新本文件顶部的日期。

## 联系方式

- 问题反馈：应用内「帮助与反馈 → 反馈问题」
- 源码与 Issue：https://github.com/everything-ok/zip

---

# Privacy Policy (English)

**Extractr** is a **fully offline** desktop archive extractor. It does not upload, collect, or share any user data.

## What we do not collect

Extractr has **no server side**, **no accounts**, **no telemetry**, **no advertising SDKs**, and **no crash reporting**.

Specifically, we never collect:

- Any personally identifying information (name, email, phone, etc.)
- Any file contents, file names, or file paths
- Any usage statistics (extraction counts, launch counts, crash frequency, etc.)
- Any device identifiers, IP addresses, or location data

## What the app writes locally

Extractr needs to work on disk, but everything it writes stays on your machine:

| Item | Location | Notes |
| --- | --- | --- |
| User settings (theme, language, overwrite policy) | App data directory | Local only, never uploaded |
| Saved passwords | App data directory | Only written when you tick "remember password" |
| Recent target folders | App data directory | Local only, for quick selection |
| Extracted output | The destination folder you choose | You decide where it goes |

Extraction reads only the archives you explicitly select or drag in. The app never scans your disk and never reads files outside the archive you asked it to open.

## The only network request

The "check for updates" feature contacts the GitHub Releases API (`api.github.com`) to see whether a newer version exists. That request carries **no personal information** — it only fetches a public version number and download link.

You can disable it in "Settings → auto check updates". Once disabled, the app makes no network requests at all.

## Feedback form

The in-app "Report an issue" form generates an email and opens it in your system's default mail client. **You write and send the email yourself**; the project cannot receive it or see it before you send. You are equally free not to use the feature.

## Third-party components

Extractr uses several open source libraries (full list in [NOTICE](NOTICE)). Within this application they are used for **local decompression only and make no network requests**.

If your system lacks the Microsoft Edge WebView2 runtime (used on Windows to render the interface), the installer downloads it from Microsoft's official channels. That is Microsoft component behaviour, not Extractr's.

## Children's privacy

Extractr does not collect data from children, so there is no collection of children's personal information.

## Openness

Extractr is MIT licensed with fully public source code. You are welcome to audit every network request and disk write in this app yourself — that is precisely the point of open source.

## Changes

Any change to this policy is recorded in the repository's commit history, and the date at the top of this file is updated accordingly.

## Contact

- In-app feedback: "Help & feedback → Report an issue"
- Source code and issues: https://github.com/everything-ok/zip
