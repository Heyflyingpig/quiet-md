# 自部署 Quiet 同步服务

把 Quiet 的云同步服务部署到你自己的 Cloudflare 账号上，用它在自己的几台设备之间同步笔记：

- 不需要 Quiet 账号，也不用 Google 登录；
- 文件只经过你自己的 Cloudflare 账号；
- 免费计划就够用，不用绑卡；
- 功能和官方云同步一样：实时同步、手机、网页版（app.quiet.md）都能用。

最省事的是方式一，点一个按钮，全程不用敲命令。另外三种方式适合已经装好 Quiet、习惯用 Agent 或命令行的人。

## 方式一：一键部署（推荐）

[![Deploy to Cloudflare](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/s1dashu/quiet-md/tree/main/cloud/selfhost)

需要准备：一个 Cloudflare 账号（没有就用邮箱免费注册），一个 GitHub 或 GitLab 账号。

1. **点上面的按钮**，登录 Cloudflare。
2. **连接 GitHub**：Cloudflare 会把服务端代码复制到你名下的一个新仓库，以后更新也靠它。
   - 在 Git account 里选「New GitHub connection」，到 GitHub 点「Authorize」，再点「Install & Authorize」。
   - 仓库范围保持「All repositories」。只选已有仓库的话，新仓库建不出来。
   - GitHub 开了两步验证的，这里要输一次验证码。
3. **回到按钮链接**：授权完 Cloudflare 常常会跳到「Select a repository」页面。**不要在这里选你已有的仓库**，选了会把那个仓库接上部署。重新打开一次第 1 步的按钮链接，在 Git account 下拉里选你的 GitHub 账号。
4. **点 Deploy**：其余设置都不用改，想要私有仓库就勾上「Create private Git repository」。数据库和存储会自动建好，不用填任何密钥，也不用绑卡。大约 40 秒部署完成。
5. **设置服务器**：部署完成一小时内，打开你的服务器网址 `https://quiet-sync.<你的子域>.workers.dev`（构建日志最后一行就是），点「设置这台服务器」。它会生成这台服务器的密钥。
6. **连上 Quiet**：点「在 Quiet 中打开」，Quiet 问要不要连接时点「连接」。也可以复制页面上的链接，粘贴到 Quiet 的 设置 › 同步 › 自己的服务器。

到这里，这台电脑就开始同步了。

### 添加别的设备

在已经连上的电脑上，打开 设置 › 同步，点「添加设备」：手机用相机扫二维码，在打开的页面上点「在 Quiet 中打开」，再点「连接」；另一台电脑把显示的链接粘贴到 设置 › 同步 › 自己的服务器 › 连接已有的服务器。链接 10 分钟内有效，只能用一次，新设备拿不到服务器的密钥。

### 超过了一小时才去设置？

在 Cloudflare 控制台给这个 Worker 加一个 secret，名字叫 `QUIET_KEY`，值是你自己定的一串字符（至少 16 位）。然后打开服务器网页，输入这串字符拿到连接链接。

## 方式二：在 Quiet 里部署

在 Quiet（电脑版）里打开 设置 › 同步 › 自己的服务器，点「部署到 Cloudflare」。Quiet 会打开 Cloudflare 生成 API 令牌的页面，权限都已经选好。复制令牌回到 Quiet，它会替你部署，并把这台电脑连上。

## 方式三：交给你的 Agent

把 [agent-skill.md](agent-skill.md) 里的整段 prompt 发给 Claude Code、Codex 等 Agent，它会替你部署并连上这台电脑。必须你本人做的只有两件事：在弹出的网页里登录（或注册）Cloudflare，然后点一次「Allow」。在中国大陆，还要提供一个托管在 Cloudflare 上的域名（见下文）。

## 方式四：命令行

```sh
npx wrangler login
quiet sync deploy --wrangler
```

或者用 API 令牌：`quiet sync deploy --token-stdin < token.txt`。不用 Quiet 的命令行、直接用 wrangler 部署，见 [cloud/selfhost/README.md](../../cloud/selfhost/README.md)。

## 在中国大陆使用

中国大陆打不开 `*.workers.dev` 的网址，需要给服务器绑定一个你自己的域名，这个域名要托管在 Cloudflare 上：

- 一键部署的，在 Cloudflare 控制台打开 Workers & Pages › quiet-sync › Settings › Domains & Routes，添加自定义域名，比如 `sync.example.com`，之后都用这个地址。
- 在 Quiet 里部署或用命令行部署的，可以直接指定域名：`quiet sync deploy --domain sync.example.com`。

没有 ICP 备案时，从国内访问会走 Cloudflare 离你最近的境外节点（通常是香港、东京或新加坡），同步照常可用，只是延迟高一些。

## 免费额度够不够

| 项目 | 免费额度 | 说明 |
|---|---|---|
| Worker 请求 | 每天 10 万次 | 一台设备整天同步，大约用几千次 |
| D1 数据库 | 5 GB，每天 500 万次读 | 存设备、登录和文件夹列表 |
| Durable Objects 存储 | 合计 5 GB | 存各文件夹的历史和文件；用到 4 GB 时 Quiet 会停止新的上传 |
| R2（可选） | 10 GB 免费 | 需要在 Cloudflare 账户里绑一张付款方式；空间不够时再加 |

## 安全

- 服务器的密钥是唯一的入口。设备只在连接时用它换一次自己的登录，之后可以在 设置 › 同步 里单独移除某台设备。
- 点「更换密钥」会换一把新密钥，已经连上的设备不受影响。
- 默认只允许网页版 `https://app.quiet.md` 从浏览器访问你的服务器。
- 端到端加密跟着设备走：自部署的服务器默认允许（`opt-in`），设备加密了的文件夹，服务器（和你的 Cloudflare 账号）只存密文。想关掉就给 Worker 设变量 `E2EE=off`，想让新文件夹默认加密就设 `E2EE=default`。
- 所有设备都断开了、连接链接也没存：在电脑上的 Quiet 里打开「设置 › 同步 › 自己的服务器」，粘贴服务器地址（比如 `https://quiet-sync.你的名字.workers.dev`），点「用 Cloudflare 找回…」，在打开的 Cloudflare 页面登录部署它的账号、复制令牌，Quiet 会生成一把新钥匙并连上，同时显示新的连接链接。命令行：`quiet sync recover https://quiet-sync.你的名字.workers.dev --token-stdin`。手动做法：在 Cloudflare 给 Worker 设一个新的 `QUIET_KEY`，再在 D1 数据库 `quiet-sync` 的控制台里运行 `DELETE FROM selfhost WHERE k = 'key_hash'`。

## 删除

在 Cloudflare 控制台删掉这三样，就清理干净了：

1. Worker `quiet-sync`（它的 Durable Objects 会一起删掉）；
2. D1 数据库 `quiet-sync`；
3. API 令牌 `quiet-sync build token`（在 My Profile › API Tokens 里）。删 Worker 不会自动删掉它。

GitHub 上一键部署建的那个仓库，以及 Cloudflare 的 GitHub 应用（GitHub › Settings › Applications），不再需要的话也可以删掉。

## 常见问题

**「连接链接」是哪个链接？**
长这样：`https://quiet-sync.你的名字.workers.dev/pair#qk_…`。「#」前面是服务器地址，后面是服务器的钥匙。在 Quiet 里部署完成时，Quiet 会显示它，并请你复制或存成文件；之后任何时候，在已经连上的设备上点「设置 › 同步 › 添加设备」，都能拿到一条一次性的新链接（手机直接扫它的二维码）。只粘贴服务器地址（没有「#…」）时，Quiet 会说明还差什么、去哪里拿。

**更新后显示「连接断开了」**
文件夹和同步记录都还在。先点「重新连接」或在已连接的设备上点「添加设备」拿一条链接粘贴进来；没有已连接的设备，就点「用 Cloudflare 找回…」。新版本起，代理、VPN 或 Cloudflare 自己返回的拒绝页不会再被当成「连接断开」，钥匙串一时读不到也会自动重试。

**点按钮后报「Invalid repository URL」**
这不是仓库地址错了。Cloudflare 的页面会不登录直接读 GitHub，而 GitHub 每个网络地址每小时只允许 60 次这样的读取。在公司网络、VPN 这类多人共用出口的网络上，额度可能已经被用完了。过一会儿再试，或者换个网络。在 Cloudflare 里连上 GitHub 也解决不了这个问题。

**连完 GitHub 后不在部署设置页了**
见方式一第 3 步：重新打开按钮链接，不要在「Select a repository」里选已有仓库。

**打不开服务器网址**
刚建好的子域名有时要等几分钟证书生效。在中国大陆要绑定自定义域名，见上文。
