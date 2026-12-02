# 部署与分发手册（桌面端）

> 适用范围：本项目是桌面应用（Tauri + Rust 后端 + React 前端），**没有对外服务端进程**，
> 因此本手册只覆盖「构建 → 签名 → 发布 → 更新」这一条分发链路，不涉及 VPS / PaaS 部署。
> 版本真源：`package.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml`、`Cargo.lock`（四者必须一致）。

## 1. 工具链版本

| 工具 | 版本 | 真源 |
| --- | --- | --- |
| Rust | `1.100.1`（含 `rustfmt`、`clippy`） | `rust-toolchain.toml` |
| Node.js | `26.14.0` | CI workflow（`actions/setup-node`） |
| Bun | `1.4.4` | `package.json` 的 `packageManager` |
| 前端构建 | `tsrs` + `vite` | `package.json` devDependencies |

系统依赖：

- **Linux**：`libclang-dev clang libxslt1.1 libwebkit2gtk-4.1-dev librsvg2-dev patchelf`；
  AppIndicator 契约检查另需 `libayatana-appindicator3-dev`。
- **Windows**：MSVC 工具链（`rustup set default-host x86_64-pc-windows-msvc`）、GNU `patch`；
  Windows ARM 另需 LLVM/clang（`ring` 依赖）。
- **macOS**：最低系统版本 `11.0`（`src-tauri/tauri.macos.conf.json`）。

> CI 里除发布/构建 job 显式写 `1.100.1` 外，其余 workflow 的 Rust 步骤不再指定版本，
> 一律由 `rust-toolchain.toml` 决定；改版本只改这一个文件。

## 2. 本地构建

```bash
bun install --frozen-lockfile        # 安装 JS 依赖
bun run prebuild:download            # 下载 mihomo 内核与服务端二进制到 src-tauri/sidecar/
bun run dev                          # 开发模式（debug，复用已安装 Service，否则 Sidecar）
bun run dev:tauri                    # 同上，额外启用 tauri-dev 特性（devtools）
bun run web:dev                      # 仅前端，vite，端口 3000（Tauri devUrl）
```

> `verge-mihomo-alpha` 不再参与打包：安装包只含 `verge-mihomo`，用户在应用内选择 Alpha 时按需下载，
> 下载结果落在 `<data_dir>/<APP_ID>-cores/`。因此 `prebuild` 不再解析 `Prerelease-Alpha` 版本，
> NSIS 只发布 `verge-mihomo` 一份内核摘要。

产物：

| 命令 | 产物 |
| --- | --- |
| `bun run web:build` | `dist/`（前端静态产物） |
| `bun run build` | `target/<triple>/release/bundle/{nsis,dmg,deb,rpm,appimage}` |
| `bun run build:fast` | `target/<triple>/fast-release/…`（`opt-level = 0`，调试验证用） |
| `bun run build:macos:debug` | `bundle/macos/*.app`（adhoc 签名） |

## 3. 平台与产物矩阵

| 平台 | Target triple | Bundle |
| --- | --- | --- |
| Windows x64 / ARM64 | `x86_64-pc-windows-msvc` / `aarch64-pc-windows-msvc` | `nsis` |
| macOS Intel / Apple Silicon | `x86_64-apple-darwin` / `aarch64-apple-darwin` | `app` + `dmg` |
| Linux x64 | `x86_64-unknown-linux-gnu` | `deb` + `rpm` + `appimage` |
| Linux ARM64 / ARMv7 | `aarch64-unknown-linux-gnu` / `armv7-unknown-linux-gnueabihf` | 仅 `deb` + `rpm`（AppImage 依赖 linuxdeploy，需模拟执行，故排除） |

> 32 位 Windows：仓库保留了 `src-tauri/webview2.x86.json` 与 `scripts/prebuild.mjs` 的 `i686` 映射，
> 但 `release.yml` / `autobuild.yml` 的矩阵都没有 32 位 Windows 目标，README 也不再声明支持 x86。

ARM Linux 交叉编译需设置 `PKG_CONFIG_ALLOW_CROSS=1`、`PKG_CONFIG_PATH`、`PKG_CONFIG_SYSROOT_DIR`，
链接器见 `.cargo/config.toml`。Windows「固定 WebView2」变体在构建时把 `src-tauri/webview2.<arch>.json`
替换为 `tauri.windows.conf.json` 后打包。

## 4. 签名

| 对象 | 机制 | 所需配置 |
| --- | --- | --- |
| macOS 应用 | Apple Developer ID + 公证 | `APPLE_CERTIFICATE`、`APPLE_CERTIFICATE_PASSWORD`、`APPLE_SIGNING_IDENTITY`、`APPLE_ID`、`APPLE_PASSWORD`、`APPLE_TEAM_ID`；entitlements 见 `packages/macos/entitlements.plist` |
| Windows 安装包 | SignPath（`signpath-test.yml` 为手动冒烟） | `SIGNPATH_API_TOKEN` |
| 更新包 | minisign | `TAURI_SIGNING_PRIVATE_KEY`、`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`；公钥在 `src-tauri/tauri.conf.json` |
| 构建溯源 | GitHub attestation | `actions/attest-build-provenance`（release job 内置） |

仓库内提交的 `signingIdentity` 为 `null`；本机私钥放在 `src-tauri/keys/`（已 gitignore）。
**签名私钥、密码与证书绝不入库**，只放 CI secrets 或本机未跟踪目录。

## 5. 发版流程

1. **准备版本**：`prepare-release.yml` 由 `dev` 分支 PR 触发（`edited`/`closed`），或手动
   `workflow_dispatch`（输入 `channel`=`rc`/`stable`、`release_tag`）。它校验版本四处一致，
   生成 `release/` PR 与 `next-dev/` PR。
2. **打 tag**：`vX.Y.Z`（稳定）或 `vX.Y.Z-rc.N`（预发布）。tag 必须等于四处版本号。
3. **构建发布**：`release.yml` 在 tag 上运行 `prepare_release` → 五路 `release` matrix（`tauri-action`）
   → Linux ARM（deb/rpm）→ 固定 WebView2 变体 → `update_tag`（合并 Changelog、汇总
   `kernel-version-*` 产物、写 `release.txt`、执行 `verify-target`、PATCH 草稿为正式 release）
   → `next-dev` / `updater` / winget / Telegram 通知。
4. **滚动构建**：`autobuild.yml` 每日 06:00 与 18:00（UTC+8）检查是否有需要构建的提交，
   发布到 `autobuild` 预发布 tag，版本形如 `X.Y.Z+autobuild.MMDD.<sha>`。
5. **手工调试构建**：`dev.yml` 产出 `deploytest` tag 的工件，不发布 release。

## 6. 更新器

- 客户端端点（按顺序回退）：`…/releases/download/updater/update.json` →
  `https://update.hwdns.net/…` → `https://gh-proxy.org/…`（`src-tauri/tauri.conf.json`）。
- 发布：`updater.yml`（手动 `workflow_dispatch`）执行 `bun run updater`，写 `update.json` 与
  `update-proxy.json` 到 `updater`（稳定）与 `updater-alpha` tag；固定 WebView2 变体另写
  `update-fixed-webview2.json`。
- `createUpdaterArtifacts: true`，因此每次构建产出 `.sig`；`windows.installMode = passive`。

## 7. 发布前验证

在仓库根目录执行，任何一条失败即停止：

```bash
bun run typecheck && bun run lint && bun run test
bun run format:check && bun run knip:check
bun run i18n:types && git diff --exit-code -- src/types/generated
bun run arch:check && bun run check:hex-budget
(cd src-tauri && cargo clippy-all && cargo fmt --all -- --check)
```

构建后核对：

1. 平台产物齐全（见 §3），每个安装包同目录存在 `.sig`。
2. 版本号四处一致（`package.json` / `tauri.conf.json` / `src-tauri/Cargo.toml` / `Cargo.lock`）。
3. 在目标平台实机冒烟：启动、切换 profile、开启系统代理 / TUN、Service 模式安装与卸载、检查更新。
4. 更新器：从上一稳定版升级到新版本，确认下载、签名校验、passive 安装与重启。

> 本手册只描述步骤，不代替实机结果。发布证据（安装包哈希、冒烟截图、升级日志）留在 PR 或 release 说明里。

## 8. 依赖与工具链策略

- **工具链单一真源**：`rust-toolchain.toml`（`1.100.1`）。CI 的 Rust 步骤不写版本，本地 `rustup` 同样读取该文件。
- **包管理器单一真源**：`bun.lock` + `package.json` 的 `packageManager`（`bun@1.4.4`）。CI 统一用 `bun install --frozen-lockfile`。
- **依赖来源策略**：`deny.toml` 的 `allow-git` 只列 `Cargo.lock` 里现存的 8 个 git 源，`unknown-git = "deny"`；
  新增 git 依赖必须显式加入，否则 `cargo deny check sources` 失败。`cargo-deny.yml` 在依赖变更的 PR 和每周一执行。
- **漏洞公告**：`cargo-audit.yml` 每周一跑 RustSec；许可证检查暂未启用（`deny.toml` 没有 license allow-list）。
