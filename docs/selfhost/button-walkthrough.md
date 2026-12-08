# 「Deploy to Cloudflare」按钮实测（2026-12-09）

在真实的 Cloudflare 账号（免费计划）和 GitHub 账号 s1dashu 上，把按钮这条路从头走到同步成功。资源一律用 `quiet-sync-buttontest` 前缀，建出的仓库是私有的，测完全部删掉（见文末）。服务端是分支 `feat/cloud-selfhost` 的 332cc8e9（临时推到分支 `quiet-sync-buttontest` 给按钮用，已删）。Quiet 端用临时文档库（`QUIET_MD_HOME`），没碰真实库。

结论：**按钮这条路能走通，不用绑卡、不用 Workers Paid、不用命令行**。点「Deploy」到 Worker 能访问约 40 秒，用户自己要点的约 8 下。三个坑都在 Cloudflare 和 GitHub 那边，已写进 [cloud/selfhost/README.md](../../cloud/selfhost/README.md)：

- 「Invalid repository URL」其实是 GitHub 匿名额度用完；
- 连 GitHub 后 Cloudflare 跳到别的页；
- GitHub 账号开了两步验证时，装 App 要输一次验证码。

## 步骤

| # | 在哪里 | 做什么 | 等了多久 | 人工 |
|---|---|---|---|---|
| 1 | README 上的按钮 | 点「Deploy to Cloudflare」，已登录 Cloudflare 的直接进部署设置页 | 几秒；GitHub 匿名额度用完时报「Invalid repository URL」（见下） | 是 |
| 2 | 部署设置页 | Git account 选「New GitHub connection」 | — | 是（只第一次） |
| 3 | GitHub | 「Authorize」Cloudflare Workers and Pages | 按钮要等鼠标在页面上动一下才可点 | 是 |
| 4 | GitHub | 「Install & Authorize」，仓库范围保持「All repositories」（要建新仓库，只选已有仓库不行） | — | 是 |
| 5 | GitHub | 开了两步验证的账号：输验证码或用 passkey（sudo mode） | 用户输码 | 是，只能本人 |
| 6 | Cloudflare | **回来后落在「Select a repository」页，不是按钮的设置页**。不要选已有仓库，重新点一次按钮链接 | — | 是 |
| 7 | 部署设置页 | Git account 下拉里选自己的 GitHub 账号；其余不改（项目名、D1 名默认 `quiet-sync`，本测试改成了前缀名）；想要私有仓库就勾「Create private Git repository」 | — | 是 |
| 8 | 部署设置页 | 「Deploy」 | 建仓库 + 构建 38 秒（初始化 16 s、克隆 7 s、安装 3 s、部署 13 s），点完约 40 秒 Worker 上线 | 是 |
| 9 | 构建页 | 打开日志末尾的 `https://<项目名>.<子域>.workers.dev` | 新子域名有时要几分钟证书，本次立即能开 | 是 |
| 10 | Worker 网页 | 「设置这台服务器」 | 1 秒内出链接页 | 是 |
| 11 | 链接页 | 「在 Quiet 中打开」→ 浏览器确认 → Quiet 里「连接」；或复制链接粘贴进「设置 › 同步 › 自己的服务器」 | 连接 + 首次上传 1 个文件约 4 秒 | 是 |
| 12 | 别的设备 | 已连上的电脑上「添加设备」，手机扫码 | 本次用第二个临时库配对 + 克隆，几秒 | 是 |

本次用 `quiet sync connect -` 读链接页上的同一条链接代替第 11 步的「在 Quiet 中打开」。原因是 `quietmd://` 会交给装好的正式版，正式版开的是真实文档库。两者在应用里走同一段连接代码。

全程没有出现绑卡、升级 Workers Paid、接受新条款或人机验证。

截图（`button-shots/`）：

1. [部署设置页（已填好）](button-shots/01-setup-form.png)
2. [GitHub 授权](button-shots/02-github-authorize.png)
3. [安装 App、仓库范围](button-shots/03-github-install.png)
4. [两步验证](button-shots/04-github-2fa.png)
5. [构建日志](button-shots/05-build-log.png)
6. [Worker 首页「设置这台服务器」](button-shots/06-worker-page.png)
7. [链接页（钥匙已遮）](button-shots/07-link-page.png)
8. [匿名额度用完时的报错](button-shots/08-invalid-url.png)

## 核对过的

- 构建日志里的绑定：4 个 Durable Object（Library、Account、Limiter、Blobs）、D1、`CF_VERSION_METADATA`、`MODE=selfhost`。没有 R2。
- 建出的 GitHub 仓库是私有的，只有 `cloud/selfhost` 的 4 个文件（`README.md`、`package.json`、`worker.js`、`wrangler.jsonc`）。
- `/v1/status`：`mode: selfhost`、`storage: do`、`key: set`。
- 设置后再 `POST /setup` 回 409，首页不再有「设置这台服务器」。
- 第二台设备用配对码连上，`list-remote` 看到文件夹，`clone` 下来的笔记内容一致。

## 发现的问题和处理

1. **「Invalid repository URL」**：Cloudflare 的页面在浏览器里不登录直接调 `api.github.com` 查分支，GitHub 回 403（每个 IP 每小时 60 次匿名额度），页面把它显示成「Invalid repository URL」，连 Cloudflare 自己的模板也一样。
   - 连上 GitHub 之后也还是匿名查。Cloudflare 文档里没有用登录身份读仓库的模式。
   - 这台机器走代理，出口 IP 轮换且和别人共用，额度经常是 0，重试几次碰到有额度的出口就过了。
   - 处理：README 排障里写明原因和办法（过一会儿再试或换网络）。
2. **连 GitHub 后跳错页**：GitHub 装完 App 跳回 Cloudflare 的通用「Select a repository」页，列出用户已有的仓库。用户在这里选了已有仓库，就会直接把那个仓库接上部署，不会新建。
   - 处理：README 第 2 步写明要回到按钮链接。
3. **按钮会建一个 API 令牌**：「quiet-sync-buttontest build token」（用户级，Workers Builds 用）。删 Worker 不会删它，卸载说明要提到。
4. **多上传了无关文件**：构建时 wrangler 把 `node_modules/miniflare` 里的 3 个文件（263 KB）当附加模块传了上去。原因是 `no_bundle` 默认会找附加模块。
   - 处理：`wrangler.jsonc` 加 `"find_additional_modules": false`，上传从 494 KB 降到 231 KB（本地 `wrangler deploy --dry-run` 核对过）。
   - 同时加 `"preview_urls": false`，去掉预览网址的警告：自部署不需要每个版本一个公开网址。
5. 部署设置页默认开着「Enable Preview builds」：用户仓库的其他分支也会构建，对单人自部署无害，不改。

## 清理（2026-12-09 01:3x）

删之前逐个核对名字带 `quiet-sync-buttontest`：

| 资源 | 怎么删 | 结果 |
|---|---|---|
| Worker `quiet-sync-buttontest`，连同 4 个 DO 命名空间 `quiet-sync-buttontest_*` | `wrangler delete` | API 查不到，网址 404 |
| D1 `quiet-sync-buttontest` | `wrangler d1 delete` | D1 列表和测试前一致 |
| 用户 API 令牌 `quiet-sync-buttontest build token` | 控制台 My Profile › API Tokens › Delete | 已删 |
| GitHub 仓库 `s1dashu/quiet-sync-buttontest` | GitHub 设置页删除 | 已删 |
| `s1dashu/quiet-md` 的临时分支 `quiet-sync-buttontest` | `git push origin --delete` | 已删 |
| GitHub App「Cloudflare Workers and Pages」的安装和授权 | GitHub Settings › Applications › Uninstall；Authorized GitHub Apps › Revoke | 都已移除 |

R2 桶列表和测试前一致（按钮没建 R2）。别的 Worker、D1、R2、DNS 都没动。
