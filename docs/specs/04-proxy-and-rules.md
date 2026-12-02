# 04 · 代理组、规则与测速

## 1. 代理模式

三种模式：`rule`（规则）/ `global`（全局）/ `direct`（直连）。

- 命令 `patch_clash_mode(mode)`，失败码 `CLASH_MODE_UPDATE_FAILED`。
- 读取 `get_clash_mode()` 返回内核当前模式；内核返回未知值时前端按 `rule` 处理。
- 切换后立即刷新代理视图（`refreshClashConfig`）。

## 2. 代理视图

`get_proxy_view() -> ProxyViewV1` 一次返回策略组、节点与延迟所需的全部结构，前端按 `schemaVersion === 1` 校验；不匹配时抛 `Unsupported proxy view schema: …`。

- 刷新节奏：代理页每 15 s，首页每 60 s；页面隐藏时停止。
- 后端按运行时 `revision` 缓存策略组布局，`revision` 变化才重建。
- 排序与过滤是纯前端行为，不落盘（`use-filter-sort`）。

### 选择节点

| 命令 | 行为 |
| --- | --- |
| `switch_proxy_node(group, proxy, unfix)` | 切换策略组选中节点；`unfix` 时解除固定 |
| `record_selected_node(group, node)` | 记录选择结果，供重启后恢复 |

选择结果同时写入 `profiles.yaml` 对应档案的 `selected` 字段，内核重启后由 `activate_selected_nodes` 恢复。

- 解除固定只对自动选择组生效：`URLTest` 组中被点成员同时等于 `fixed` 与 `now` 时，前端把该成员作为 `fixed` 交给选择逻辑，后端以 `unfix=true` 调用 `unfixed_proxy`（`DELETE /proxies/{group}`）；`Selector` / `Fallback` 组没有自动目标，点击同一成员只是重新选中，固定保持不变（`shouldUnfixSelection`，`src/hooks/use-proxy-selection.ts`）。
- 解除固定时 `forget_selected_node` 删除该组在 `profiles.yaml` 的 `selected` 记录，重启后不再恢复。

## 3. 规则

- 列表来自内核 `getRules`，附加信息由 `get_rules_extra()` 提供（规则类型、命中计数等）。
- 命中计数每 15 s 刷新，仅在页面可见时执行。
- 禁用/启用单条规则走 `update_rules_disable([{ index, disabled }])`，前端按 `index` 维护 pending 集合，请求返回前不允许重复提交。
- 规则搜索与过滤是纯前端行为。

## 4. Provider

- 代理集合与规则集合由内核 `getProxyProviders` / `getRuleProviders` 提供，更新走插件 `updateProxyProvider` / `updateRuleProvider`。
- 结果提示：`proxies.feedback.notifications.provider.{updateFailed,none,allUpdated,genericError}` 与 `rules.feedback.notifications.provider.*`。
- 「全部更新」只对支持更新的 provider 发起，逐个调用，失败不中断其余项。

## 5. 延迟与测速

### 节点延迟

`src/services/delay.ts` 是模块级单例：

| 规则 | 取值 |
| --- | --- |
| 默认测试地址 | `http://cp.cloudflare.com/generate_204` |
| 默认超时 | `10000` ms（`verge.default_latency_timeout` 优先） |
| 缓存有效期 | 30 分钟 |
| 测试中标记 | `-2` |
| 失败标记 | `1e6` |
| 批量并发 | 20 |

- 节点属于某个 provider 时用 `healthcheckNodeInProvider`，否则用 `delayProxyByName`。
- 超时结果重试一次后才落定；批量测试在 `finally` 中释放批次，失败不会卡住排序；中止测试会清掉残留的 `-2` 标记。
- 测试 URL 非法时从 `urlMap` 删除并提示 `proxies.feedback.warnings.invalidTestUrl`。

### 网站测速

外部网站走命令 `test_delay(url)`（后端发起，失败码 `LATENCY_TEST_FAILED`），并发硬上限 3（`src/services/website-test.ts`）。

## 6. 链式代理

链式代理是「按档案持久化」的意图，不是内核原生能力：

- 存储：`profiles.yaml` 中 `PrfItem.proxy_chain: Option<Vec<String>>`；前端另有 `localStorage` 草稿键 `proxy-chain-{mode-enabled,exit-node,items,group}`。
- 读取运行时链配置：`get_runtime_proxy_chain_config(exit_node)`；写回运行时：`update_proxy_chain_config_in_runtime(Option<YamlValue>)`。
- 校验拒绝的输入与原文：`proxy chain must be a list of node names`、`proxy chain entries must be node names`、`proxy chain contains a cycle at {name:?}`。
- 运行时视图只暴露 `proxies`/`proxy-groups` 之外的裁剪视图（`get_runtime_config` 会省略 `rules`、`rule-providers`、`proxy-providers`、`proxy-groups`）。
- 方向与阶段见 [ADR-0005](../adr/0005-proxy-chain-persistence.md)；实现进度以代码为准。

## 7. 相关设置

| 设置 | 作用 |
| --- | --- |
| `auto_switch_selector_group` | 策略组自动切换（默认开） |
| `auto_close_connection` | 关闭代理时断开全部连接（默认开） |
| `default_latency_test` / `default_latency_timeout` | 默认测速地址与超时 |
| `enable_auto_delay_detection` | 周期自动测速（默认关，5 分钟） |
| `menu_order` | 侧边栏顺序，以路径为 key |
