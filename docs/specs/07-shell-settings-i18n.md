# 07 · 应用壳、设置与 i18n

## 1. 页面与路由

8 个页面，路由表由 `src/config/navigation.ts` 的导航目录生成，映射在 `src/app/route-pages.ts`：

| 路径 | 页面 | 加载 |
| --- | --- | --- |
| `/` | `src/pages/home.tsx` | 首屏静态 |
| `/proxies` | `src/pages/proxies.tsx` | 路由级 lazy |
| `/profile` | `src/pages/profiles.tsx` | 路由级 lazy |
| `/connections` | `src/pages/connections.tsx` | 路由级 lazy |
| `/rules` | `src/pages/rules.tsx` | 路由级 lazy |
| `/logs` | `src/pages/logs.tsx` | 路由级 lazy |
| `/unlock` | `src/pages/unlock.tsx` | 路由级 lazy |
| `/settings` | `src/pages/settings.tsx` | 路由级 lazy |
| `*` | `RouteNotFound` | — |

- 没有登录、没有路由守卫；页面级渲染异常由 `RouteError` 接管，外壳（侧边栏）保留。
- 侧边栏 hover/focus 时预取目标页的 chunk 与语言分片。
- 侧边栏顺序可由 `verge.menu_order` 调整，key 是路径。

## 2. 启动

1. `preloadAppData()` 读取主题模式与语言。
2. 渲染 Provider 栈：主题 → AppStore → 更新状态 → 错误边界 → SWR → 路由。
3. 预载失败时用回退语言（`zh`）与系统主题继续渲染，不白屏。
4. 关闭窗口默认隐藏到托盘；真正退出走 `exit_app`。

## 3. 设置

设置页分四块：系统、Clash、Verge 基础、Verge 高级；对话框在 `src/components/setting/mods/`。

- 搜索由 `settings-catalog.ts` + `data-setting-target` 属性驱动，不维护第二份索引。
- 修改统一走 `patch_verge_config`，同一资源串行，失败回滚到上一次确认值。
- 关键默认值见 [02](02-config-and-data.md) §3。

| 分区 | 包含 |
| --- | --- |
| 系统 | 开机自启、静默启动、托盘事件与图标、语言、主题、系统代理、TUN、DNS、端口、轻量模式 |
| Clash | 内核切换与版本、外部控制器、CORS、混合端口、Web UI |
| Verge 基础 | 主题预设与配色、布局（通知位置、侧边栏折叠、系统标题栏、菜单顺序） |
| Verge 高级 | 日志清理、自动备份、WebDAV、快捷键、诊断信息导出、开发者工具 |

## 4. 主题

- token 与预设集中在 `src/config/theme/`（`tokens.ts`、`presets.ts`、`defaults.ts`），6 套预设 × 明暗。
- 组件禁用裸色值，统一 `theme.palette` 或语义 token；`bun run check:hex-budget` 的预算是 0。
- 亮/暗可分别设置（`light_theme_setting` / `dark_theme_setting`），未设置时回退 `theme_setting`。
- 支持自定义 CSS（`@scope`）、背景图与窗口透明度；`theme_mode = system` 时跟随系统明暗。

## 5. i18n

- 前端：14 个语言目录（`en ru zh fa tt id ar ko tr de es jp zhtw pt`），每个 10 个分片（`connections home layout logs profiles proxies rules settings shared tests`）。
- 解析：小写化、`_` 转 `-`，`zh-tw` 映射 `zhtw`、`zh-cn` 映射 `zh`，再按别名（`ja*` 映射 `jp`、`zh-hant|zh-hk|zh-mo` 映射 `zhtw`）回落，最终回退 `zh`。
- 加载：`import.meta.glob` 按语言/分片懒加载；启动只加载 `layout home shared settings profiles proxies tests`，页面分片由 `PAGE_LANGUAGE_SECTIONS` 声明。
- key 类型由 `bun run i18n:types` 从 `src/locales/en` 生成；`bun run i18n:verify` 是 CI 门禁（`--check`，未使用 key 会非零退出）。
- 后端：`crates/clash-verge-i18n/locales/<lang>.yml`，`rust-i18n`，`zh` 为基准。
- 新增页面必须同时补 `PAGE_LANGUAGE_SECTIONS`，否则页面会带着原始 key 渲染。

## 6. 通知

- 通道：后端 `verge://notice-message`（`[NoticeStatus, detail]`）与命令失败码，前端统一进 `notice-service`。
- 时长：成功 3000 ms、信息 5000 ms、警告 6000 ms、错误 8000 ms；`0` 表示常驻。
- 文本上限 500 字符；同 code 的旧通知被新通知替换。
- `SYSPROXY_PRIVILEGE_REQUIRED`、`SYSPROXY_SIDECAR_WHILE_SERVICE_READY`、`SERVICE_SIDECAR_FAILED` 不出 toast，改由对话框/常驻提示承载。
- 位置由 `verge.notice_position` 决定，非法值回落 `top-right`。

## 7. 托盘、热键与窗口

- 托盘菜单由后端构建（代理组子菜单、模式、系统代理、TUN、退出）；前端只写 `tray_event`（5 个取值）与图标开关。
- 全局热键 8 项：`open_or_close_dashboard`、`clash_mode_rule`、`clash_mode_global`、`clash_mode_direct`、`toggle_system_proxy`、`toggle_tun_mode`、`entry_lightweight_mode`、`reactivate_profiles`；存储格式 `func,key`，`+` 编码为 `PLUS`。
- `enable_global_hotkey` 默认开；macOS 的 `Cmd+Q`/`Cmd+W` 只在窗口聚焦时注册。
- 热键操作默认不弹系统通知（`enable_hotkey_notification` 默认关），托盘图标已反映结果。
- 窗口尺寸与位置存 `window_state.json`；`start_page` 决定启动页。
- 轻量模式销毁窗口、只留托盘，再次打开时恢复。
- `enable_auto_light_weight_mode`（默认关）在闲置 `auto_light_weight_minutes` 后自动进入轻量模式。

## 8. 单实例、深链与自启

- 第二个实例不渲染界面：读 `singleton-instance.json` 拿到端口与令牌，POST `/commands/visible` 或 `/commands/scheme` 后退出。
- 深链 `clash://`、`clash-verge://`：参数 `url` 仅接受 http/https（最多两次解码），拒绝其他 scheme。
- 自启：Windows 用计划任务，macOS 用 LaunchAgent，Linux 用 xdg autostart；`enable_silent_start` 决定是否隐藏主窗口。
