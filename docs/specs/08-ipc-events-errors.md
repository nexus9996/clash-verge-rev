# 08 · IPC、事件与错误契约

## 1. 注册与调用方式

- 注册：`src-tauri/src/ipc.rs` 用 `tauri_specta::collect_commands![…]` 收集命令，`lib.rs` 安装为 `invoke_handler`。
- 前端：所有调用经过 `src/services/cmds.ts`（类型来自生成的 `bindings.ts`）；组件不直接 `invoke`。
- 错误模式：`ErrorHandlingMode::Throw` —— 失败以异常抛出，前端 `try/catch` 或统一错误处理。
- 大整数按 number 传给前端（`dangerously_cast_bigints_to_number`）。

共 **111** 个命令，全部返回 `CmdResult<T> = Result<T, CommandFailure>`。

## 2. 命令清单

### 系统信息（3）

| 命令 | 说明 |
| --- | --- |
| `get_system_info` | 平台名、版本与 WebView 版本 |
| `get_app_uptime` | 应用启动至今毫秒数 |
| `export_diagnostic_info` | 诊断文本写入剪贴板 |

### 应用与系统（18）

| 命令 | 说明 |
| --- | --- |
| `open_app_dir` / `open_core_dir` / `open_logs_dir` | 打开应用/内核/日志目录 |
| `get_app_dir` | 返回应用数据目录 |
| `open_devtools` | 切换开发者工具（release 无效果） |
| `exit_app` | 退出应用（先停内核） |
| `restart_app` | 重启应用 |
| `set_native_window_theme` | 设置原生标题栏明暗 |
| `get_system_proxy_state` | 系统代理/AutoProxy 当前状态 |
| `get_embedded_server_port` | 内置服务端口（PAC/单实例） |
| `get_system_hostname` | 主机名 |
| `get_network_interfaces` / `get_network_interfaces_info` | 网卡列表 / 带地址的视图 |
| `check_update_available` | 检查更新，返回 `UpdateInfo` 或空 |
| `install_update` | 下载并安装更新，进度经 `Channel<DownloadEvent>` |
| `cancel_update_download` | 取消下载 |
| `download_icon_cache` / `copy_icon_file` | 订阅图标缓存 |

### 内核与 Clash 配置（27）

| 命令 | 说明 |
| --- | --- |
| `copy_clash_env` | 导出环境变量脚本 |
| `get_clash_info` | 端口、控制器、密钥 |
| `get_external_controller` / `save_external_controller` | 外部控制器读写 |
| `patch_clash_config` | 改内核配置（effects 层） |
| `patch_clash_mode` / `get_clash_mode` | 代理模式读写 |
| `change_clash_core` | 切换内核版本 |
| `restart_core` | 重启内核 |
| `upgrade_clash_core` / `get_core_versions` / `install_core_version` | 内核升级与版本目录 |
| `is_clash_core_installed` / `download_clash_core` / `cancel_clash_core_download` | 按需下载随包之外的内核 |
| `take_core_fallback_notice` | 取走启动时的内核回退提示 |
| `http_get_text` | 后端发起 HTTP（可走代理） |
| `test_delay` | 单 URL 延迟测试 |
| `get_rules_extra` / `update_rules_disable` | 规则附加信息 / 禁用规则 |
| `save_dns_config` / `get_dns_config_content` / `validate_dns_config` / `apply_dns_config` | DNS 覆盖 |
| `set_dns_override` / `take_dns_override_notice` | 按档案 DNS 覆盖 |
| `get_clash_logs` | 内核历史日志 |

### 订阅档案（14）

| 命令 | 说明 |
| --- | --- |
| `get_profiles` | 档案快照 |
| `import_profile` | 导入订阅 |
| `create_profile` / `update_profile` / `delete_profile` / `patch_profile` | 增删改 |
| `reorder_profile` | 拖拽排序 |
| `patch_profiles_config` | 切换当前档案 |
| `enhance_profiles` | 生成增强链并校验 |
| `view_profile` / `read_profile_file` / `save_profile_file` / `resolve_groups_editor` | 查看、编辑正文与代理组编辑器数据 |
| `get_next_update_time` | 下次定时更新时间 |

### 应用配置（2）

`get_verge_config` / `patch_verge_config`。

### 运行时状态（8）

| 命令 | 说明 |
| --- | --- |
| `get_runtime_state` | 运行态视图（模式、TUN 能力等） |
| `get_pending_failures` | 待消费的失败列表 |
| `get_runtime_config` | 裁剪后的运行配置（省略 rules/providers/proxy-groups） |
| `get_runtime_yaml` | 当前运行配置原文 |
| `get_runtime_logs` | 运行日志快照 |
| `take_discarded_keys_notice` | 一次性提示：被丢弃的未知配置键 |
| `get_runtime_proxy_chain_config` / `update_proxy_chain_config_in_runtime` | 链式代理运行时读写 |

### 代理、监听与流（10）

| 命令 | 说明 |
| --- | --- |
| `get_proxy_view` | 策略组视图（`schemaVersion 1`） |
| `switch_proxy_node` / `record_selected_node` | 选择节点 / 记录选择 |
| `probe_listener` / `save_proxy_ports` | 端口探测与保存 |
| `subscribe_connections` / `subscribe_connections_count` / `unsubscribe_connections` | 连接流 |
| `subscribe_logs` / `unsubscribe_logs` | 日志流 |

### Service（12）

| 命令 | 说明 |
| --- | --- |
| `install_service` / `reinstall_service` / `repair_service` / `uninstall_service` | 服务安装维护 |
| `continue_with_sidecar` | 确认降级到 Sidecar |
| `get_bundled_core_version` | 随包内核版本 |
| `get_sidecar_failure` | Sidecar 失败快照 |
| `get_core_startup_error` | 内核启动错误 |
| `take_service_fallback_notice` / `take_service_repair_notice` / `take_service_owner_notice` / `take_service_upgrade_state_notice` | 一次性提示 |
| `sync_runtime_providers` | 同步运行态 provider |

### 备份与 WebDAV（11）

见 [09](09-backup-sync-update.md)。

### 其他（5）

| 命令 | 说明 |
| --- | --- |
| `invoke_uwp_tool` | 调用 UWP 网络隔离工具（Windows） |
| `entry_lightweight_mode` | 进入轻量模式 |
| `get_unlock_items` / `check_media_unlock` / `check_media_unlock_item` | 流媒体解锁检测 |

## 3. 事件

事件只从 `src-tauri/src/core/notify/notification.rs` 发出，目标是窗口 `main`，且总在主线程上 emit。

| 事件 | 载荷 | 用途 |
| --- | --- | --- |
| `verge://refresh-batch` | `Vec<Refresh>`（`Clash~/`Verge~/`Profiles~/`Proxies`） | 合并刷新信号，20 ms 合并窗口 |
| `verge://notice-message` | `[NoticeStatus, String]` | 用户可见通知 |
| `profile-changed` | uid | 当前档案变化 |
| `verge://timer-updated` | 档案索引 | 定时更新到期 |
| `profile-update-started` / `profile-update-completed` | `{ uid }` | 订阅更新过程 |
| `verge://run-state-changed` | `RunStateView` | 内核运行态变化 |
| `verge://pending-failures-changed` | `null` | 提示前端去拉取失败列表 |
| `tauri://theme-changed` | `Theme` | 仅 Linux，系统主题变化 |

前端契约类型由 `VergeEventPayloads` 生成，事件名与载荷在 `services/bus` 统一订阅。

## 4. 错误

### 命令失败

`CommandFailure { code?: string, detail: string, operation?: FailedOperation }`，序列化为 `{ code?, detail }` 抛出。前端按 `code` 映射到 i18n key（`CODED_ERROR_TRANSLATION_KEYS`），未知 code 回落到 `shared.feedback.errors.operationFailed`。

已知 code（按域）：

- 配置与内核：`CLASH_CONFIG_UPDATE_FAILED`、`CLASH_MODE_UPDATE_FAILED`、`CORE_CHANGE_FAILED`、`CORE_NOT_INSTALLED`、`CORE_RESTART_FAILED`、`CORE_UPGRADE_FAILED`、`CORE_VERSIONS_FAILED`、`CORE_INSTALL_FAILED`、`BUNDLED_CORE_VERSION_FAILED`、`EXTERNAL_CONTROLLER_SAVE_FAILED`、`LATENCY_TEST_FAILED`
- 档案：`PROFILE_IMPORT_FAILED`、`PROFILE_REORDER_FAILED`、`PROFILE_CREATE_FAILED`、`PROFILE_UPDATE_FAILED`、`PROFILE_DELETE_FAILED`、`PROFILE_SWITCH_FAILED`、`PROFILE_ENHANCE_FAILED`、`PROFILE_OPEN_FAILED`、`PROFILE_READ_FAILED`
- 服务：`SERVICE_INSTALL_FAILED`、`SERVICE_UNINSTALL_FAILED`、`SERVICE_REINSTALL_FAILED`、`SERVICE_REPAIR_FAILED`、`SERVICE_SIDECAR_FAILED`
- DNS：`DNS_OVERRIDE_UPDATE_FAILED`
- 系统代理：`SYSPROXY_PRIVILEGE_REQUIRED`、`SYSPROXY_DIRECT_FALLBACK`、`SYSPROXY_SIDECAR_WHILE_SERVICE_READY`、`SYSPROXY_GUARD_STOPPED`、`SYSPROXY_CORE_NOT_READY`、`SYSPROXY_SYSTEM_CALL_FAILED`

系统代理类 code 的优先级高于操作本身：一个失败同时带两者时，前端展示系统代理的解释。

### 通知状态

`NoticeStatus` 是 33 个固定字符串（`config_validate::yaml_syntax_error`、`core_start::error`、`mixed_port::fallback` 等），后端只发 key，文案在前端。未登记的 key 记一条 `未处理的通知状态: <status>` 日志并且不展示。

### 失败提示的落点

| 场景 | 方式 |
| --- | --- |
| 命令失败 | 抛出的 `CommandFailure`，按 code 映射 |
| 后台失败（内核、代理、订阅定时更新） | `verge://notice-message` |
| 需要用户决策（提权、服务安装、系统代理被拒） | 对话框，对应 code 被抑制为 toast |
| 启动期失败 | `get_core_startup_error` / `get_sidecar_failure` 拉取 |
