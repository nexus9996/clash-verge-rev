# 06 · 内核、Service 与系统接管

## 1. 内核进程

- 路径由 `dirs::clash_core_path` 统一解析，`clash_core` 决定取哪一个：`verge-mihomo` 随包，位于应用可执行文件旁边（Tauri sidecar）；`verge-mihomo-alpha` 按需下载，位于 `<data_dir>/<APP_ID>-cores/`；`clash-rs` 是可选的 sidecar（就绪探针超时 120 s）；其他值报 `invalid clash core: {value}`。
- 未下载的 `verge-mihomo-alpha` 在切换时由 `download_clash_core` 下载，进度经 `Channel<DownloadEvent>` 回传，可取消；包走与内核升级相同的「探测可用路由 → 下载 → 暂存 → 原子发布」路径。
- 启动时若选中的内核不在其路径上（从随包 Alpha 的旧版本升级、或恢复备份后），自动退回 `verge-mihomo` 并记下一次性提示，由 `take_core_fallback_notice` 取走。
- 启动参数：`-d <app_home> -f <app_home>/clash-verge.yaml`，控制器走 Unix socket / 命名管道（见 [02](02-config-and-data.md)）。
- Service 模式使用复制到服务目录内的同版本二进制，不再用应用目录中的那份。切换到下载得到的内核时，若 Service 尚未批准同一份字节，先经 `ensure_approved_core` 提交审批。

## 2. 生命周期

启动、停止、重启都在同一把生命周期锁下串行执行：

~~~text
start_core   → 选择 Service / Sidecar → 生成配置 → 拉起内核 → 就绪探针
restart_core → 受控停止 → start_core → apply_proxy_after_start（恢复系统代理）
stop_core    → 先关系统代理与守卫，再停内核
~~~

- 就绪判定是调用内核 version 接口的探针；失败原文：`Sidecar did not become ready`、`core did not become ready after restart`、`Sidecar has not exited; core handoff is blocked`。
- 混合端口回退失败会阻断启动：`core startup blocked after mixed proxy port fallback failure: {reason}`。
- 启动失败通过 `get_core_startup_error()` 与通知 `core_start::error` 呈现，不在前端拼接文案。

## 3. 配置更新

`patch_clash_config(YamlMapping)` 走 effects 层：逐字段分类 → 按依赖顺序落地 → 持久化后发布可回滚状态 → 通知。失败码 `CLASH_CONFIG_UPDATE_FAILED`，并发更新被拒绝时原文 `configuration update is already running`。

应用方式二选一：

| 场景 | 行为 |
| --- | --- |
| Sidecar | 校验后热重载，必要时整进程重启 |
| Service | 先生成 `RuntimeBundle` 落到服务目录，再由服务切换 |

校验器用随包内核跑一次配置加载（`CoreConfigValidator`），指纹写入 `validation-state`，重复配置不重复校验。

## 4. 内核版本管理

| 命令 | 行为 |
| --- | --- |
| `get_core_versions()` | 返回可用内核版本目录 |
| `install_core_version(version)` | 下载并安装指定版本，返回升级报告 |
| `upgrade_clash_core(force)` | 升级到最新（`force` 时重下当前版本） |
| `get_bundled_core_version()` | 随包版本，用于 Service 漂移检测 |
| `change_clash_core(core)` | 切换稳定/Alpha 内核，校验后重启 |

- `change_clash_core` 先断开全部连接，再重启内核；返回值是 `Option<CommandFailure>`，非空即失败。
- Service 模式运行的内核与随包版本不一致时，前端显示常驻提示 `settings.feedback.notifications.clashService.coreVersionDrift`。
- 失败码：`CORE_CHANGE_FAILED`、`CORE_RESTART_FAILED`、`CORE_UPGRADE_FAILED`、`CORE_VERSIONS_FAILED`、`CORE_INSTALL_FAILED`、`BUNDLED_CORE_VERSION_FAILED`。

## 5. Service 模式

Service 是独立安装的系统服务 `clash-verge-service`，负责以特权身份运行内核与 TUN。

| 命令 | 结果 |
| --- | --- |
| `install_service` / `reinstall_service` / `repair_service` / `uninstall_service` | `ServiceInstallOutcome::{Installed, Sidecar{reason}}` |
| `continue_with_sidecar` | 用户选择降级后继续 |
| `take_service_fallback_notice` / `take_service_repair_notice` / `take_service_owner_notice` | 取一次性提示 |
| `get_sidecar_failure` | 当前 Sidecar 失败快照 |

- 提权方式：Windows `runas`；macOS `osascript … with administrator privileges`；Linux 先 `pkexec`，失败回落 `sudo`。
- 安装/卸载由外部安装器二进制完成（`clash-verge-service-install[.exe]` / `-uninstall`），找不到时报 `uninstaller not found: {path:?}`。
- 安装返回 `Sidecar{reason}` 不是异常：前端提示 `…clashService.permissionFallback`（常驻），且不重启内核。
- 失败码：`SERVICE_INSTALL_FAILED`、`SERVICE_UNINSTALL_FAILED`、`SERVICE_REINSTALL_FAILED`、`SERVICE_REPAIR_FAILED`、`SERVICE_SIDECAR_FAILED`。

## 6. TUN

- 开关是 `verge.enable_tun_mode`，写入走 `patch_verge_config`，由 effects 层转换为内核 `tun` 字段。
- TUN 需要特权：未安装 Service 时前端直接打开服务安装对话框（`requestService({reason:'tunNeedsService'})`），而不是先失败再提示。
- 内核不支持 TUN（`runState.tunCapable === false`）或启动失败自动关闭时，提示 `settings.sections.system.notifications.tunMode.{autoDisabled,autoDisableFailed}`。

## 7. DNS

- 覆盖片段存 `dns_config.yaml`，原子写入（临时文件 + rename）。
- 命令：`save_dns_config(YamlMapping)`、`get_dns_config_content()`、`validate_dns_config()`、`apply_dns_config(apply)`。
- 按档案覆盖：`set_dns_override(profile_uid, enabled, confirmation)`，状态存在 `verge.profile_dns_settings`；失败码 `DNS_OVERRIDE_UPDATE_FAILED`。
- 冲突时自动关闭并提示 `dns_override::auto_disabled`；文件缺失报 `DNS config file not found`。
- macOS 额外在启停时同步系统公共 DNS。

## 8. 系统代理

`core/sysopt.rs` 封装系统代理与 PAC 写入，`core/proxy_control.rs` 负责守卫与错误分类。

- 顺序：先清 PAC 再写全局代理（Windows 必须），反向关闭时对称执行。
- 守卫（`enable_proxy_guard`）在设定时长（`proxy_guard_duration`，默认 30 s）内维持代理，退出前最多等待 10 s 排空。
- 写入结果按「是否真的落地」判定，而不是按调用是否返回成功。
- 错误码：`SYSPROXY_PRIVILEGE_REQUIRED`、`SYSPROXY_DIRECT_FALLBACK`、`SYSPROXY_SIDECAR_WHILE_SERVICE_READY`、`SYSPROXY_GUARD_STOPPED`、`SYSPROXY_CORE_NOT_READY`、`SYSPROXY_SYSTEM_CALL_FAILED`。
- 内核未运行时开启系统代理被拒绝，提示 `settings.feedback.errors.sysproxy.coreNotReady`。
- 状态是算出来的，不存储：PAC 模式下比较 `autoproxy.url` 与内置服务的 PAC 地址，否则比较 `sysproxy.server` 与当前混合端口。

## 9. 端口与外部控制器

- `probe_listener(ListenerProbe)` 检查端口占用与可达性；`save_proxy_ports(ProxyPortSettings)` 保存混合/SOCKS/HTTP 端口。冲突提示 `settings.modals.clashPort.messages.*`（`portInUse`、`duplicatePort`、`invalidPort` 等）。
- 默认混合端口 `7897`，SOCKS `7898`，HTTP `7899`，均可在设置里改。
- 外部控制器：`get_external_controller()` / `save_external_controller(settings)`，地址按 `SocketAddr` 校验，空值报 `controller address cannot be empty` / `controller secret cannot be empty`；失败码 `EXTERNAL_CONTROLLER_SAVE_FAILED`。
- 对外暴露需显式打开 `enable_external_controller`（默认关），CORS 单独配置。
