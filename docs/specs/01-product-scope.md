# 01 · 产品边界与运行时形态

## 1. 定位

Clash Verge Rev 是 Clash.Meta（mihomo）内核的桌面图形界面：Rust 后端（Tauri）+ React 前端，负责订阅管理、内核进程管理、系统代理/TUN 开关与流量可视化。应用本身不实现代理协议，全部转发能力来自外部 mihomo 二进制。

- 应用版本真源：`package.json` 与 `src-tauri/tauri.conf.json`（当前 `2.6.0`），`src-tauri/Cargo.toml` 必须同步。
- 框架版本：Tauri 3.0.0-alpha、React 19、react-router 8、MUI 9（`package.json`、`src-tauri/Cargo.toml`）。

## 2. 支持平台

| 平台 | 架构 | 安装包 |
| --- | --- | --- |
| Windows | x64、ARM64 | NSIS（可选「固定 WebView2」变体） |
| macOS 11+ | Intel、Apple Silicon | `dmg` + `app` |
| Linux | x64 | `deb`、`rpm`、`AppImage` |
| Linux | ARM64、ARMv7 | `deb`、`rpm`（不提供 AppImage） |

## 3. 运行时形态

内核有三种运行方式，由 `RunningMode` 表示：

| 形态 | 含义 | 判定 |
| --- | --- | --- |
| `Service` | 特权服务 `clash-verge-service` 拉起内核，TUN 与系统代理无需每次提权 | 服务已安装且应答正常 |
| `Sidecar` | 内核作为应用子进程运行（`src-tauri/sidecar/` 中的二进制） | 服务未安装、启动失败或被主动降级 |
| `NotRunning` | 内核未启动 | 未启动或启动失败后停止 |

启动规则：

1. 已安装 Service 且健康时优先使用 Service。
2. Service 不可用（未安装、版本不匹配、被拒绝）时回退 Sidecar，并通过 `ServiceFallbackNotice` 提示原因（`Unavailable` / `CoreRejected` / `NotAutoStarted`）。
3. 安装/升级 Service 返回 `status: "sidecar"` 不算硬失败：前端弹出常驻提示 `settings.feedback.notifications.clashService.permissionFallback`，并跳过重启内核。

## 4. 进程与组件

| 组件 | 位置 | 职责 |
| --- | --- | --- |
| 主进程 | `src-tauri/src/main.rs`、`lib.rs` | 窗口、托盘、配置、内核生命周期、IPC |
| 前端 WebView | `src/` | 8 个页面，见 [07](07-shell-settings-i18n.md) |
| 内核 | `verge-mihomo`（随包）/ `verge-mihomo-alpha`（按需下载）/ `clash-rs`（可选） | 订阅解析、代理、规则、TUN |
| Service（可选） | `clash-verge-service`（安装到系统） | 以特权身份运行内核并代理 IPC |
| 内置 HTTP 服务 | `warp`，端口见 `get_embedded_server_port` | PAC 文件、单实例转发、深链入口 |

## 5. 边界

- **全部数据本地**：配置、日志、备份只写应用数据目录（见 [02](02-config-and-data.md)）。没有账号体系、没有遥测、没有厂商云同步；WebDAV 备份指向用户自填的服务器。
- **单实例**：第二个实例不启动完整应用，而是通过本机回环把「显示窗口」或深链参数交给首个实例（`utils/server.rs`）。
- **深链**：`clash://` 与 `clash-verge://` 两种 scheme，参数 `url`（仅 http/https，最多两次百分号解码）与 `name`。
- **不做的事**：见 [../out-of-scope/non-goals.md](../out-of-scope/non-goals.md)。

## 6. 代码入口

| 关注点 | 入口 |
| --- | --- |
| IPC 注册 | `src-tauri/src/ipc.rs`（105 个命令） |
| 应用启动 | `src-tauri/src/lib.rs` 的 `run()` |
| 前端启动 | `src/main.tsx` |
| 路由表 | `src/config/navigation.ts` + `src/app/route-pages.ts` |
| 通知契约 | `src-tauri/src/core/notify/` + `src/services/notice-service.ts` |
