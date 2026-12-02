# 规格索引

本目录记录**已实现的行为**，由代码反推，不是规划。每条行为都能指回源码位置；文档与代码冲突时以代码为准，并按 `CONTRIBUTING.md` 的流程先改本目录再改代码。

| 文件 | 覆盖 |
| --- | --- |
| [01-product-scope.md](01-product-scope.md) | 产品边界、支持平台、运行时形态、进程组成 |
| [02-config-and-data.md](02-config-and-data.md) | 磁盘目录与文件、配置模型、默认值、密钥、备份 |
| [03-profiles.md](03-profiles.md) | 订阅导入/更新/切换、增强链、脚本、校验与回滚 |
| [04-proxy-and-rules.md](04-proxy-and-rules.md) | 代理组、规则、provider、延迟与测速、链式代理 |
| [05-traffic-views.md](05-traffic-views.md) | 连接表、日志流、解锁检测 |
| [06-core-and-service.md](06-core-and-service.md) | 内核生命周期、Service/Sidecar、TUN、DNS、系统代理 |
| [07-shell-settings-i18n.md](07-shell-settings-i18n.md) | 应用壳、设置项、主题、i18n、托盘/热键/窗口 |
| [08-ipc-events-errors.md](08-ipc-events-errors.md) | IPC 命令、事件、错误码与通知 |
| [09-backup-sync-update.md](09-backup-sync-update.md) | 本地备份、WebDAV、更新器 |

相邻文档：[部署与分发](../deployment-guide.md) · [前端架构](../frontend-architecture.md) · [ADR](../adr/) · [否决记录](../out-of-scope/non-goals.md)

## 约定

- 行为描述只写代码里能验证的内容；不确定的写「未验证」，不写推测。
- 失败提示写 key 或原文，数据留存写落盘路径，二者必须能在源码中找到。
- 前端结构（分层、路由、状态边界）不在本目录重复，见 [前端架构](../frontend-architecture.md) 与 [ADR-0003](../adr/0003-state-boundary.md)。
