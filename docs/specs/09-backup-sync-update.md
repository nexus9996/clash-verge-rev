# 09 · 备份、WebDAV 与更新

## 1. 本地备份

| 命令 | 行为 |
| --- | --- |
| `create_local_backup` | 生成 zip 到 `<app_home>/clash-verge-rev-backup[-dev]/` |
| `list_local_backup` | 列出备份（名称、大小、时间） |
| `delete_local_backup` | 删除指定备份 |
| `restore_local_backup` | 恢复：覆盖当前配置后重启内核 |
| `import_local_backup(source)` | 导入外部 zip |
| `export_local_backup(filename, destination)` | 导出到用户选择的位置 |

- 文件名格式 `{OS}-backup-{timestamp}.zip`；导入只接受 `.zip`。
- 文件名不得含路径分隔符，否则报 `Backup filename must not contain path separators: {filename}`。
- 包内包含 `profiles/`、`config.yaml`、`verge.yaml`、`dns_config.yaml`、`profiles.yaml`；不含日志、图标缓存与更新包。
- 恢复会覆盖现有配置，属于破坏性操作，前端二次确认。
- 自动备份：`enable_auto_backup_schedule`（默认关）+ `auto_backup_interval_hours`（默认 24）+ `auto_backup_on_change`（默认开，档案保存后触发）。

## 2. WebDAV

WebDAV 是**备份上传/下载**，不是双向同步。

| 命令 | 行为 |
| --- | --- |
| `save_webdav_config(url, username, password)` | 保存配置；密码优先写系统钥匙串 |
| `create_webdav_backup` | 上传备份 |
| `list_webdav_backup` | 列出远端备份 |
| `delete_webdav_backup` | 删除远端备份 |
| `restore_webdav_backup` | 下载并恢复 |

- 前端先做本地校验：`{webdavUrlRequired, invalidWebdavUrl, usernameRequired, passwordRequired}`。
- 状态缓存键 `webdav_status_cache`，值为 `ready` / `failed` / `unknown`；缓存按 `[url, username, password]` 签名，签名不匹配视为未知。
- 失败提示 `settings.modals.backup.messages.{backupFailed,localBackupFailed,…}`，成功 `webdavConfigSaved` / `backupCreated`。

## 3. 更新

| 命令 | 行为 |
| --- | --- |
| `check_update_available` | 返回 `UpdateInfo { currentVersion, version, date, body, rawJson }` 或空 |
| `install_update(version, Channel<DownloadEvent>)` | 下载并安装，进度经通道回传 |
| `cancel_update_download` | 取消进行中的下载 |
| `restart_app` | 安装后重启 |

规则：

- 自动检查：`auto_check_update` 默认开；前端 `staleTime` 1 小时、`refetchInterval` 24 小时，后台不刷新；上次检查时间存 `last_check_update`。
- 降级被拒绝：远端版本低于当前版本时不提示；`x.y.z+build` 形式的构建版允许升级到同版本稳定版。
- 远端版本号解析失败时依次尝试 `rawJson.version`、`tag_name`、`name`。
- 通道：稳定版与 Alpha（切换内核不影响更新通道，通道由远端 manifest 决定）。
- 预下载：`SilentUpdater` 把安装包缓存到 `update_cache/pending_update.bin` 与同名 `.json`，下载后校验签名再提示。
- 镜像回退：GitHub → `update.hwdns.net` → `gh-proxy.org`；吞吐低于 1 MiB / 30 s 视为该镜像失败并换下一个。
- 签名：minisign 公钥内置，`.sig` 随包发布；校验失败不安装。

## 4. 诊断与日志导出

- `export_diagnostic_info`（系统信息插件）把平台、版本、WebView 版本、网络接口、内核状态拼成文本写入剪贴板，用于 issue 反馈。
- 应用日志与内核日志分别位于 `logs/` 与 `logs/sidecar/`（macOS 的 Service 日志在 `service-logs/`），见 [02](02-config-and-data.md)。
