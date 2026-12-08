# 自部署：门槛降到最低的部署方式（2026-12-09）

前提（用户 12-08/09 定的 C 路线）：云同步协议不变，云端是唯一的真相；自部署就是把开源的服务端（`cloud/api`，`MODE=selfhost`）部署到用户自己的 Cloudflare，功能和官方一样（实时推送、网页版、手机）。服务端、应用里的部署、`quiet sync deploy` 都已在本分支（设计见 [../design/cloud-self-host.md](../design/cloud-self-host.md)）。

## 1. 三种方式比较

| | (a) Deploy to Cloudflare 按钮 | (b) 发给 Agent 的 Skill | (c) 应用里的向导（已做） |
|---|---|---|---|
| 用户要有 | Cloudflare 账号 **和 GitHub/GitLab 账号** | Cloudflare 账号、一个 Agent、Node.js | Cloudflare 账号 |
| 授权 | 在 Cloudflare 连 GitHub、授权建仓库 | `wrangler login` 点一次 Allow | 令牌页点「继续 › 创建令牌 › 复制」 |
| 自动建资源 | 能：D1、R2、KV、Durable Objects 等按 wrangler 配置自动建 | 能（`quiet sync deploy` 调 API 建） | 能（同左） |
| 迁移 | 能：`package.json` 的 deploy 脚本里跑；我们的 Worker 首次访问时自己迁移 | 自己迁移 | 自己迁移 |
| Secret | 能：`.dev.vars.example` 里列出，设置页让用户填（`QUIET_KEY`） | 应用生成，随脚本上传 | 同左 |
| 接到 Quiet | 用户要手动把地址 + 自己填的密钥拼成链接粘贴 | Agent 跑完这台电脑已连上，`quiet sync pair` 给手机 | 部署完这台电脑已连上 |
| 升级 | 跟着上游合并 GitHub 仓库 | `quiet sync upgrade-server --wrangler` | 设置页「升级服务器」 |
| 中国大陆 | 还得自己在 Cloudflare 里绑域名 | Agent 问一句域名 | 自动识别大陆，显示域名框 |

按钮的依据：[Deploy buttons](https://developers.cloudflare.com/workers/platform/deploy-buttons/)。它会把仓库复制进用户的 GitHub/GitLab（仓库要公开），支持子目录（`?url=…/tree/main/cloud/selfhost`）。

**结论（12-09 用户补充后改定）**：(a) 按钮是必做的主路线和兜底，(b) Skill 和 (c) 应用内向导是额外的路。按钮做不到的「生成密钥、接到 Quiet」，改成部署完打开 Worker 网址，由页面自己完成（见 §1.1）。

- (c) 不要 GitHub、不要 Node、不要命令行，部署完这台电脑直接连上，是门槛最低的一条（已在本分支：一个按钮，剪贴板自动拿令牌，大陆才问域名）。
- (b) 给本来就用 Claude Code / Codex 的人，走同一个 `quiet sync deploy`。新加的 `--wrangler` 用 wrangler 的登录，点一次 Allow 就行，比在令牌页点三下还少一步；Agent 还顺手做冒烟测试、给手机出配对码。草稿：[agent-skill.md](agent-skill.md)。
- (a) 需要 GitHub 账号，最后还要手动拼连接链接，不当主推。

### 1.1 按钮这条路（零命令行）

按钮能做到的（[Deploy buttons](https://developers.cloudflare.com/workers/platform/deploy-buttons/)）：按 `cloud/selfhost/wrangler.jsonc` 自动建 D1 和 Durable Objects（不绑 R2，所以不用绑卡）；跑 `package.json` 的 deploy 脚本。D1 迁移不靠按钮：Worker 首次收到请求时自己迁移。

按钮做不到的，由 Worker 自己的网页完成：

- **密钥**：不再让用户在设置页编一个 `QUIET_KEY`（已删 `.dev.vars.example`）。部署后打开 Worker 网址，页面上只有一个「设置这台服务器」按钮，点了由服务器生成密钥（256 位），当场显示连接链接。
- **防抢注**：只在部署后 60 分钟内、第一个点的人能设置。部署时间来自 `version_metadata` 绑定的时间戳；数据库里用 `INSERT OR IGNORE` 保证只成功一次。设置后这个入口永久关闭。过了时间，页面告诉用户在 Cloudflare 里加机密 `QUIET_KEY`，再回页面填它拿链接。
- **接到 Quiet**：链接页有「在 Quiet 中打开」按钮（`quietmd://open?view=sync&connect=…`），浏览器问一次「打开 Quiet？」，Quiet 问「连接到这台服务器？」，点「连接」。按钮没反应时，复制页面上的链接粘贴进设置页。
- 页面按浏览器语言显示中文或英文。

实测（12-09）：真实 Cloudflare 免费账号 + GitHub 上从点按钮走到两台设备同步成功，不用绑卡、不用 Workers Paid。点「Deploy」后约 40 秒上线，坑和截图见 [button-walkthrough.md](button-walkthrough.md)。

用户的完整路径：

| # | 在哪里 | 点什么 | 要等 | 人工 |
|---|---|---|---|---|
| 1 | README、quiet.md 自部署页、或 Quiet 设置 › 同步 › 自己的服务器 | 「Deploy to Cloudflare」 | — | 是 |
| 2 | Cloudflare | 登录；没有账号就注册并点验证邮件 | 收邮件 | 是（已有账号跳过） |
| 3 | Cloudflare → GitHub | 连接 GitHub：Authorize → Install（All repositories）→ 开了两步验证的要输码；回到 Cloudflare 若落在「Select a repository」，重新点按钮链接，在 Git account 里选自己 | 约 1 分钟 | 是（只第一次） |
| 4 | 部署设置页 | 其余不改，点「Deploy」 | 实测约 40 秒 | 是 |
| 5 | 部署完成页 | 打开 Worker 网址（一小时内） | — | 是 |
| 6 | Worker 网页 | 「设置这台服务器」→「在 Quiet 中打开」→ 浏览器确认 → Quiet 里「连接」 | 几秒 | 是 |
| 7 | Quiet | 手机：「添加设备」扫码 | — | 是 |

不用绑卡、不用 Workers Paid、不用命令行。中国大陆：`workers.dev` 打不开，第 5 步前要在 Worker 的「设置 › 域和路由」里加自定义域名（人工，域名要先托管在 Cloudflare）。

**按钮放哪里**：

- README（七种语言）的自部署一节放按钮。
- quiet.md 官网的自部署页放按钮和上面这张步骤表。
- 应用的「设置 › 同步 › 自己的服务器」：主按钮「用 Cloudflare 一键部署」在浏览器里打开按钮链接，部署后由 Worker 页面的「在 Quiet 中打开」回到应用。现在的令牌方式（不需要 GitHub）放在「其他部署方式」里，和「已经有服务器？连接它」并列。
- 「设置 › Agent」：加一句「部署自己的同步服务器」，复制 Skill。

## 2. 必须用户本人做的步骤

| # | 步骤 | 点哪里 | 能不能免 |
|---|---|---|---|
| 1 | 注册 Cloudflare、验证邮箱 | dash.cloudflare.com/sign-up，填邮箱密码，点邮件里的链接 | 不能（已有账号的跳过）。文档只说注册后会发验证邮件，没说不验证就不能部署 Workers（[create-account](https://developers.cloudflare.com/fundamentals/setup/account/create-account/)），要用新账号实测 |
| 2 | 授权 | (c) 应用打开的令牌页：「继续」→「创建令牌」→「复制」；(b) `wrangler login` 打开的页面点「Allow」 | 不能：这是账号主人的同意。(b) 只要一次点击 |
| 3 | 只在中国大陆：一个托管在 Cloudflare 上的域名 | 在 Cloudflare 添加域名并改 NS，填 `sync.example.com` 这样的地址 | 不能：`workers.dev` 在大陆访问不了 |
| 4 | 连别的设备 | 电脑上「添加设备」或 `quiet sync pair`，手机相机扫码 →「在 Quiet 中打开」→「连接」 | 部署的那台电脑免（部署完已连上） |

不需要用户做的：

- **付款方式**：不需要。默认把文件存在 Durable Objects（SQLite），不用 R2。R2 要先在账户里「开通 R2 订阅」（[R2 get started](https://developers.cloudflare.com/r2/get-started/)），只在用户自己要更大空间时才用。
- **Workers Paid**：不需要。免费计划只能用 SQLite 版 Durable Objects，正是我们用的（[DO pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/)）。免费额度：请求 10 万/天（WebSocket 收到的消息 20 条算 1 次请求），时长 13,000 GB-s/天，行读取 500 万/天，行写入 10 万/天，存储共 5 GB。D1 免费 5 GB、10 个库（[D1 pricing](https://developers.cloudflare.com/d1/platform/pricing/)）。
- **workers.dev 子域名**：部署时没有就自动建一个（`quiet-<随机>`）。
- **登录**：不用 Google、不用建 OAuth 客户端、不发邮件。服务器只有一个主人，靠部署时生成的服务器密钥和一次性配对码连接（设计 §2）。也不走邮箱验证码：免费计划的 Email Sending 只能发给已验证的收件地址，发件域名还要先接入 Email Service；发给任意地址要 Workers Paid（[Email Service](https://developers.cloudflare.com/email-service/platform/pricing/)）。

## 3. 风险和待实测

- **免费计划每个请求只有 10 ms CPU**（[Workers limits](https://developers.cloudflare.com/workers/platform/limits/)）：首次上传大批文件、导出 zip、合并大文档，要在免费账号上实测有没有 1102 / 超时，必要时把重活拆小。
- **Durable Object 单个对象的上限**：文档一处写 10 GB，一处写免费计划 1 GB，要实测。存储满了的提示已有（「空间已满」）。
- **wrangler 的 OAuth 令牌**：`wrangler login` 默认申请全部 scope，`wrangler auth token --json` 输出 `{"type":"oauth","token":…}`（本机 wrangler 4.171 核实过格式，没打印令牌）。`quiet sync deploy` 用它调的 Cloudflare API（账号、子域名、D1、脚本上传、自定义域名）要在测试账号上跑一遍。OAuth 令牌会过期，升级时让 Agent 先重新 `wrangler login`。
- 实测要一个**独立的 Cloudflare 测试账号**（不碰用户的账号），注册和邮箱验证要用户本人或给一个邮箱。

## 4. 工期（按 agentic 换算）

| 项 | 估计 |
|---|---|
| `--wrangler`（已做）、Skill 草稿（已做） | 0.5 天 |
| 在新的免费测试账号上全流程实测：(c) 向导、(b) Agent 跑 Skill（Claude Code、Codex 各一遍）、(a) 按钮 | 1 天 |
| 免费计划 CPU 和单对象上限实测，必要时拆分重活 | 1–2 天 |
| 按钮的 `package.json` `cloudflare.bindings` 说明和 `.dev.vars.example`，部署完页面显示连接链接 | 0.5 天 |
| 「设置 › Agent」加「部署自己的同步服务器」一句话（复制 Skill），README 七种语言 | 0.5 天 |
| 网页版、iOS、Android 连自部署再走一遍端到端 | 1 天 |
| **合计** | **约 4–5 天** |

## 5. 要用户拍板的

1. **真实按钮全流程的测试账号**：要一个 Cloudflare 账号和一个 GitHub 账号（按钮会在 GitHub 里建仓库）。用新邮箱注册、验证，以及可能出现的人机验证，只能用户本人做。也可以允许我用现有 Cloudflare 账号 + s1dashu 的 GitHub，测完删掉建出来的 Worker、D1 和仓库。
2. 默认只用 Durable Objects 存文件、不碰 R2（不用绑卡，空间上限约 5 GB）：同意吗？
3. 中国大陆只支持「自己的域名」，没有别的绕法（不提供官方中转）：同意吗？
4. 不在应用里冒用 wrangler 的 OAuth 客户端去做「点一下 Allow」（Cloudflare 不对第三方开放 OAuth 应用注册）。应用里保留令牌页三下点击，Agent 路线用 wrangler：同意吗？
