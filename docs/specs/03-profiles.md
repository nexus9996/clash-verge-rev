# 03 · 订阅与配置档案

## 1. 数据模型

`profiles.yaml` 对应 `IProfiles { current: Option<String>, items: Vec<PrfItem> }`（`src-tauri/src/config/profiles.rs`）。单个 `PrfItem`：

| 字段 | 含义 |
| --- | --- |
| `uid` | 唯一标识，也是文件名 |
| `itype` | `remote` / `local` / `script` / `merge` |
| `file` | `profiles/<uid>.yaml` 或 `.js` |
| `url` | 订阅地址（`remote`） |
| `selected` | 该档案下被选中的策略组节点 |
| `updated` | 上次更新时间（Unix 秒） |
| `option` | `{ with_proxy, self_proxy, update_interval? }` |
| `home` | 订阅首页地址，用于图标与站点信息 |
| `proxy_chain` | 链式代理意图，见 [04](04-proxy-and-rules.md) |

远程档案导入时会自动补建配套的 `merge` / `script` / `rules` / `proxies` / `groups` 条目，用于该订阅的局部增强。

## 2. 导入

命令 `import_profile(url, option: Option<PrfOption>)`。

- 前端默认带 `{ with_proxy: true }`：由内核代理下载订阅。
- 首次失败后**自动重试一次**，参数改为 `{ with_proxy: false, self_proxy: true }`，并把提示换成 `shared.feedback.notifications.importWithClashProxy`；失败详情里含 `legacy tls` 时不重试，直接报原错误。
- URL 不通过 `isValidUrl` 时提示 `profiles.page.feedback.errors.invalidUrl`。
- 窗口拖入文件只接受 `.yaml`/`.yml`：创建 `local` 档案（`with_proxy: false, self_proxy: false`）后立即执行 `enhance_profiles`；其他扩展名提示 `profiles.page.feedback.errors.onlyYaml`。
- 后端失败码 `PROFILE_IMPORT_FAILED`，详情模板 `导入订阅失败: {}`。

## 3. 更新

- 单个更新：`update_profile(index, option)`，失败码 `PROFILE_UPDATE_FAILED`。
- 全部更新：仅对 `remote` 类型生效，前端并发上限 8（与后端 `worker_limit` 一致），并对档案缓存的刷新做 2000 ms 节流。
- 定时更新：`get_next_update_time(uid)` 取下次时间；到点由后端更新，事件 `verge://timer-updated` 携带档案索引。
- 过程事件：`profile-update-started` / `profile-update-completed`，载荷 `{ uid }`。

## 4. 切换

`patch_profiles_config(ProfileSelection)` 切换当前档案并应用。

- 返回 `ValidationOutcome`；已有切换在飞时返回 `busy`，前端提示 `profiles.page.feedback.notifications.switchBusy`。
- 失败会回滚到切换前的档案（失败码 `PROFILE_SWITCH_FAILED`）。
- 前端把切换请求压入串行队列，只保留最后一个目标；转圈延迟 400 ms 出现，避免闪烁；成功提示只在目标仍是最新请求时弹出。
- 切换成功、内核启动后，后端把该档案 `selected` 里的节点重新应用到策略组（`activate_selected_nodes`）。

## 5. 增强链

`clash-verge.yaml` 的生成顺序（`src-tauri/src/enhance/mod.rs`）：

```text
process_seq_items（订阅自带的 seq 项）
  → merge_default_config
  → apply_builtin_scripts（enable_builtin_enhanced）
  → use_tun
  → apply_dns_settings
  → 全局 merge / script
  → 当前档案的 merge / script（process_override_items）
  → 权威字段强制（端口、控制器等以 Verge 设置为准）
  → cleanup_proxy_groups / use_sort
```

- 脚本在 QuickJS（`rquickjs`）中执行，入口必须是 `main`；扩展名只接受 `.js`，否则报 `unsupported script extension: {path}`，文件缺失报 `script not found: {path}`。
- 档案文件统一存为 YAML；`merge` 做深合并，`script` 做函数式改写。
- Groups 覆写的 `fallback-order` 把订阅中 `type: fallback` 组名映射到节点优先级：生成运行时配置时按该顺序重排组内 `proxies`，未列入的节点保持订阅顺序。订阅刷新时先按新成员重算优先级并写回覆写文件，再落盘订阅，因此刷新失败不会留下比订阅更新的顺序。

## 6. 校验与回滚

编辑档案正文走 `save_profile_file(index, file_data, expected_content)`：

1. 传入 `expected_content` 且与当前正文不一致时拒绝写入，失败码 `PROFILE_GROUPS_CHANGED`，前端提示重新打开编辑器。
2. 原子写临时文件后替换。
3. 用随包内核做语法与语义校验，指纹写入 `validation-state`。Groups 覆写额外做 `fallback-order` 解析校验，先于落盘。
4. 校验失败**恢复原文件**并返回失败，前端提示 `shared.feedback.validation.config.failed`（含回滚说明）。

其他校验入口：`enhance_profiles()` 生成整链并校验，失败码 `PROFILE_ENHANCE_FAILED`；DNS 片段另有 `validate_dns_config`（见 [06](06-core-and-service.md)）。

## 7. 文件编辑

| 命令 | 行为 |
| --- | --- |
| `view_profile(index)` | 返回查看器数据（不落盘） |
| `read_profile_file(index)` | 读正文；文件不存在报 `file not found "{path}"`，字段为空报 `the file field is null` |
| `save_profile_file(index, file_data, expected_content)` | 见 §6 |
| `resolve_groups_editor(source)` | `source` 为 `{subscription: uid}` 或 `{override: text}`；返回「编辑代理组」需要的 `proxy-groups` / `proxies` / `proxy-providers` 名称列表，覆写无法解析时返回 `null` |

编辑器为 CodeMirror 6（`src/components/base/codemirror/`），YAML 高亮与补全由本地语言包提供。

## 8. 删除与排序

- `delete_profile(index)`：失败码 `PROFILE_DELETE_FAILED`；前端批量删除逐个调用后统一提示 `profiles.page.feedback.notifications.batchDeleted`。
- `reorder_profile(active_id, over_id)`：拖拽排序，失败码 `PROFILE_REORDER_FAILED`。排序只改 `items` 顺序，不改 `current`。
