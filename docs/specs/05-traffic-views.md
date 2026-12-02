# 05 · 连接、日志与解锁检测

## 1. 连接表

数据来自内核控制器，但走**后端转发的订阅通道**，不是前端直连 WebSocket。

| 命令 | 说明 |
| --- | --- |
| `subscribe_connections(Channel<String>)` | 返回订阅 id，开始推送连接快照 |
| `subscribe_connections_count()` | 返回订阅 id，只推连接数 |
| `unsubscribe_connections(id)` | 取消订阅 |
| `closeConnection(id)` / `closeAllConnections()` | 内核插件调用，断开连接 |

规则：

- 已关闭连接最多保留 500 条（`MAX_CLOSED_CONNS_NUM`）。
- 通道断开后 1000 ms 重连；最后一个订阅者离开时关闭内核连接，不常驻。
- 只在页面可见时订阅（`enabled: pageVisible`）。
- 布局（`table` / `list`）存 `localStorage` 的 `connections-setting`；过滤条件存 `connections-filters`，读取时校验结构（缺 `field`/`value` 的条目丢弃）。
- 排序：`default`（开始时间倒序）/ `uploadSpeed` / `downloadSpeed`；网络类型过滤 `all|tcp|udp` 是模块态，不落盘。
- 搜索字段：`host`、`destinationIP`、`process`。

## 2. 日志

| 命令 | 说明 |
| --- | --- |
| `subscribe_logs(level, Channel<LogBatch>)` | 按级别订阅内核日志 |
| `unsubscribe_logs(id)` | 取消订阅 |
| `get_clash_logs()` | 取历史日志用于首屏 |

规则：

- 前端内存上限 1000 行（`MAX_LOG_NUM`），批量合并刷新间隔 50 ms。
- 级别映射：`DEBUG` 全部；`INFO` info/warning/error；`WARNING` warning/error；`ERROR` 仅 error；`SILENT` 不显示。
- 默认升序；只有滚动位置距底部 20 px 内才自动跟随。
- 历史日志加载成功一次后不再重复请求。
- 丢弃的批次只记录调试日志 `[Logs] dropped N lines`，不提示用户。

## 3. 解锁检测

流媒体可用性检测由 `crates/clash-verge-media-unlock` 提供探测实现，命令在 `cmd/media_unlock_checker`。

| 命令 | 说明 |
| --- | --- |
| `get_unlock_items()` | 返回探测项清单与默认结果 |
| `check_media_unlock(Channel<UnlockItem>)` | 全量检测，流式回传每项结果 |
| `check_media_unlock_item(name)` | 单项重测 |

规则：

- 结果按名称不区分大小写去重；非 `Pending` 的结果覆盖 `Pending`。
- 结果写入 `localStorage` 的 `clash_verge_unlock_results`，页面加载时与后端默认清单按归一化名称合并。
- 失败提示：`tests.unlock.page.messages.detectionTimeout`（整体超时）与 `tests.unlock.page.messages.detectionFailedWithName`（单项，带 `{name}`）。
- 探测依赖当前代理链路，内核未运行时结果为不可用，不发起直连绕过。

## 4. 流量统计

- 首页流量图由内核 `traffic` 流驱动，前端 `use-traffic-monitor` 维护滚动窗口。
- `pause_render_traffic_stats_on_blur`（默认开）在窗口失焦时暂停渲染，减少后台开销。
- `enable_memory_usage`（默认开）决定是否显示内存占用。
- `traffic_graph`（默认开）控制首页是否显示流量卡片。
