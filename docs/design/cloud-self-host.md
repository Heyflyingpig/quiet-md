# 设计：把同步服务部署在自己的 Cloudflare 上

状态：2026-12-05 定稿并施工（用户授权：方案定了直接做）。官方云同步见 [cloud-sync.md](cloud-sync.md)，安全审查见 [cloud-security-review.md](cloud-security-review.md)。

用户原话：「完全不依赖我们的账号体系，然后直接能够一键自己部署到 CF 上面去，完全基于自己的账号……它不需要注册账号了，它只需要有自己的 CF 账号」，并且全世界都要快。

> **状态（2026-12-08）**：服务器和各端代码都在 main，但应用里开始使用自部署的入口（设置 › 同步 的「自己的服务器」、手机登录页的「使用自己的服务器」、扫码或 `quietmd://…&connect=` 连接、「添加设备」）默认藏起来，设了 `QUIET_SELFHOST=1` 才显示（网页端在地址后加一次 `?selfhost=1`，记在 localStorage）。已经连着自己服务器的设备照常使用，也能切回 Quiet 账号。CLI 的 `quiet sync deploy/connect/pair` 不受影响。后续改进（简化部署流程等）在长期分支 `feat/cloud-selfhost` 上做，用户同意后再合。

## 0. 一句话

同一份服务端代码，多一个**单用户模式**（`MODE=selfhost`）：不要 Google、Apple，也没有 Quiet 账号；部署时生成一把**服务器密钥**，设备凭「服务器地址 + 密钥」（一条连接链接）换一个设备会话，之后和官方同步完全一样走 `/v1`。部署有三条路，推荐第一条：

1. **在 Quiet 里一键部署**（设置 › 同步 › 自己的服务器 › 部署到 Cloudflare，或 `quiet sync deploy`）：用户在 Cloudflare 网页上按我们预填好的权限建一个 API 令牌，贴回 Quiet；Quiet 直接调 Cloudflare 的 API 建好全部资源、上传 Worker、生成密钥，并把这台设备连上。不用装 Node、wrangler，不用 GitHub。
2. **Deploy to Cloudflare 按钮**（`cloud/selfhost/README.md`）：Cloudflare 把 `cloud/selfhost/` 复制进用户的 GitHub 仓库并部署，部署时提示用户填一个密钥（`QUIET_KEY`）。适合想自己管代码、跟着上游合并更新的人。
3. **wrangler**：`cd cloud/selfhost && npx wrangler deploy`，同 2。

三条路部署出来的是同一个东西，之后可以互相接手（比如按钮部署的，也能在 Quiet 里升级）。

## 1. 用户看到的

### 1.1 桌面端：设置 › 同步

页面顶部多一个分段选择：**Quiet 账号** / **自己的服务器**。各自的登录和同步状态分开存（`<数据目录>/cloud/<服务器主机名>/`，本来就是按服务器分开的），切换不丢；同一时刻只用一个（见 §7「为什么不同时用两个」）。

「自己的服务器」未连接时（2026-12-08 简化，`feat/cloud-selfhost`）：

- 一张卡片：标题「用你自己的服务器同步」、一句说明（一键部署到自己的 Cloudflare 账号，免费套餐够用，不要 Quiet 账号），主按钮 **部署到 Cloudflare**（§3.1），下面一个小链接「已经有服务器？连接它」。
- 点了小链接（或正在连接）才展开 **连接已有的服务器**：一个输入框粘贴连接链接，「连接」。
- 切到「自己的服务器」时剪贴板里正好是连接链接，直接问「连接到 <主机>？」，不用再粘贴。
- 手机和网页端没有部署（Cloudflare 的 API 不接受它们的调用），只有说明和连接框。

已连接时：

- 头部：服务器图标、主机名（`quiet-sync.alice.workers.dev`）、「自己的服务器 · Cloudflare」、已用空间（有上限时画用量条）。
- 文件夹列表、云端有本机没有的文件夹、最近删除、版本历史：和官方一样。
- **已连接的设备**：列表（名字、平台、最后使用），别的设备每行「移除」，这台是「断开」。
- **添加设备**：生成一次性配对码（10 分钟、只能用一次），显示二维码和链接；手机扫码或在另一台电脑粘贴就连上，不用再输入服务器密钥。
- **服务器**：版本、存储位置（Durable Objects / R2）、区域；「升级到 x.y.z」（服务器比应用旧时出现，§6）；「更换密钥…」（确认后旧链接立即失效，已连接的设备不受影响，新链接只显示一次）；页尾「断开连接」（这台设备不再同步，文件留在本机）。
- 导出数据照旧（服务器端打包 zip）。没有「注销账号」（服务器是自己的，要删就到 Cloudflare 删 Worker）、没有登录方式。
- 「连接已有的服务器」页上的文本框、部署用的令牌和域名框由窗口提供（`ui::own::inputs`），页面本身只由 `CloudStatus` 画（`server`、`setup` 两个字段），组件库里有「自己的服务器 / 等令牌 / 部署中 / 已连接 / 添加设备」五种状态。

### 1.2 iPhone / iPad

登录页（`ui::mobile`）的登录按钮下面多一行「使用自己的服务器」：点了读剪贴板里拷贝好的连接链接直接连接；剪贴板里没有就说怎么拿到一个。电脑上「添加设备」的二维码本身就是 `quietmd://open?view=sync&connect=<配对链接>`（iOS 的 Info.plist、安卓的 AndroidManifest 都注册了 `quietmd`），系统相机提示「在 Quiet 中打开」；Quiet 收到后在登录页（或 设置 › 同步）问「连接到 <主机>？」，用户点「连接」才连（`Setup::Offer`；手机上断开自己的服务器后回到官方服务器，登录页的 Google/Apple 按钮登官方账号，「使用自己的服务器」再连回去；`quietmd://` 只导航，不替用户做决定，网页上的链接也没法让应用悄悄连到别的服务器）。连上以后和官方账号一样，云端的文件夹自己下来。

### 1.3 网页

- 服务器自己的首页（`https://<服务器>/`）：状态（版本、是否已设密钥、存储、区域）、怎么在 Quiet 里连上、配对页（`/pair`，见 §2.5）。没有登录，不显示任何用户数据。
- app.quiet.md 的网页客户端：没登录时，设置 › 同步 顶部同样有「Quiet 账号 / 自己的服务器」（`ui::own::shows_chooser`；网页一次只用一个，所以只在还没连上时显示）。选「自己的服务器」→ 粘贴连接链接（`https://<服务器>/pair#<密钥或配对码>`，或地址和密钥）→「连接」。没有「部署到 Cloudflare」：Cloudflare 的 API 不接受网页跨源调用，部署要在 Quiet 应用里或用 `quiet sync deploy`。
  - **配对**：页面（`src/cloud/web.rs` 的 `connect`）把链接交给同步 Worker（`web/sync-worker.js` 的 `connect` 请求），Worker 里的引擎（`crates/web-sync` 的 `core::connect`）跨源调 `/v1/status`、`/v1/auth/pair`，把会话令牌存在 `<数据目录>/cloud/<主机>/session`、选中的服务器存在 `<数据目录>/cloud/server.json`（和桌面同一套 `local::connect_in` / `local::select`），都写进这个浏览器的 OPFS；然后页面重新载入到 设置 › 同步，Worker 按 `server.json` 改连这台服务器（`core::server_base`），云端的文件夹自己下来。已经登录 Quiet 账号（或者账号的副本还在）时不让连，先退出。
  - **同步**：Worker 的 `Xhr`（同步 XMLHttpRequest）跨源发到用户的服务器，不带 cookie，引擎照常带 `Authorization: Bearer <令牌>`（`Worker::api`/`run` 用这个服务器 Home 里的令牌；官方服务没有令牌，还是走 app.quiet.md 的 cookie）。实时通道连 `wss://<服务器>/v1/libraries/<id>/live`，子协议 `quiet, bearer.<令牌>`（浏览器的 WebSocket 不能加请求头；服务器回 `quiet`，见 `cloud/api/src/auth.ts` 的 `socketBearer`）。页面自己的调用（设备列表、最近删除、导出、新建文件夹、添加设备、更换密钥）也带令牌直连服务器；`/v1/status` 给服务器卡片的版本、存储、区域。数据不经过 quiet.md。
  - **已连接时**：和桌面一样的服务器卡片（添加设备的二维码和链接、更换密钥；没有「升级」）、文件夹、设备、最近删除、导出；侧栏账号行显示「自己的服务器」和主机名。**断开连接**：先在服务器上结束这个会话（`POST /v1/auth/logout`），再清掉这个浏览器的副本（OPFS，只留设备 id），令牌和 `server.json` 随之清掉，页面回到没登录的状态。会话在别处被移除时和官方一样：没上传的文件先让用户导出，再清。
  - **跨源**：服务器默认只允许 `https://app.quiet.md`（`ALLOWED_ORIGINS` 可改，逗号分隔）；连不上时提示检查地址和 `ALLOWED_ORIGINS`（CORS 被拒在浏览器里和断网看起来一样）。app.quiet.md 的 CSP `connect-src` 因此放开到任意 `https:`/`wss:` 地址，外加本机的 `http://localhost:*`、`http://127.0.0.1:*`（开发用）。
  - **本地开发**：`cd cloud && npx wrangler dev -c api/wrangler.selfhost.jsonc --persist-to .wrangler/selfhost --port 8790 --var ALLOWED_ORIGINS:http://localhost:8788`（即 `npm run dev:selfhost` 加端口和本地源；测试密钥是配置里的 `QUIET_KEY`），网页端 `web/build-cloud.sh` + `npm run dev:web`（8788，需要同时跑 `npm run dev`），然后粘贴 `http://localhost:8790/pair#qk_test_key_for_the_tests_only_000000`。

### 1.4 CLI

```text
quiet sync deploy [--token-stdin] [--name quiet-sync] [--domain sync.example.com] [--storage auto|do|r2] [--region apac|weur|…] [--quota-gb N]
                                                没有 --token-stdin 时读 CLOUDFLARE_API_TOKEN；都没有就打印预填权限的令牌页
quiet sync connect <连接链接> | connect <地址> <密钥> | connect -    连接自己的服务器（并切换过去；- 从标准输入读，免得进 shell 历史）
quiet sync server [official | <地址>]          看 / 切换当前用的服务器（切回连过的服务器要它的会话还在）
quiet sync pair                                 生成配对码，终端里用半格字符画二维码
quiet sync devices / quiet sync devices sign-out <id>
quiet sync rotate-key                           更换服务器密钥
quiet sync upgrade-server [--token-stdin] [--name N]   把服务器升到这个版本带的代码
```

其余 `quiet sync status/on/off/now/clone/history/restore` 不变，作用于当前服务器。

## 2. 身份：单用户 + 服务器密钥 + 设备会话

### 2.1 数据

服务器上只有一个用户 `u_owner`（第一次配对时建，`plan = 'self'`），沿用 `users`、`sessions` 表和全部按 `user_id` 隔离的代码，库、对象、版本历史、GC、导出一行不改。新表（迁移 `0006_selfhost.sql`，官方环境里是两张空表）：

```sql
selfhost(k TEXT PRIMARY KEY, v TEXT NOT NULL)   -- key_hash, key_set_at, created_at
pair_codes(hash TEXT PRIMARY KEY, created_at, expires_at, used_at, by_session)
```

### 2.2 服务器密钥

- 形如 `qk_` + 52 个 base32 字符（256 位随机），只存 SHA-256。
- 来源：D1 `selfhost.key_hash` 优先；没有时用 Worker 的 secret `QUIET_KEY`（按钮和 wrangler 部署时用户填）。一键部署直接把哈希写进 D1，不设 secret。
- 用户自己填的 `QUIET_KEY` 少于 16 个字符时拒绝配对，首页和错误信息说明原因（防弱口令）。
- 校验用常数时间比较哈希；每个 IP 每分钟 20 次（沿用 `Limiter`）。
- **更换**：`POST /v1/selfhost/key`（已连接的设备）→ 生成新密钥写进 D1 并返回一次；旧密钥（含 `QUIET_KEY`）立即失效。忘了密钥又没有已连接的设备：在 Cloudflare 上把 `QUIET_KEY` 改掉并删掉 D1 里的 `key_hash`（首页写了一行命令），或在 Quiet 里用 API 令牌「重设密钥」（部署向导会直接写 D1）。

### 2.3 连接链接

`https://<服务器>/pair#<密钥或配对码>`：

- 井号后面不发给服务器，误点开只看到配对页，不会进日志。
- 二维码就是这条链接；`quiet sync connect`、设置页、iOS 都认它，也认分开填的地址 + 密钥。
- 配对码形如 `qp_` + 26 个 base32 字符（128 位），10 分钟、一次有效。

### 2.4 接口（只在 `MODE=selfhost` 时有）

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/v1/auth/pair` | `{secret, device_id, device_name, platform}` → `{token, user}`（和 `/v1/auth/google` 一样的 `SignedIn`）。`secret` 是服务器密钥或配对码 |
| POST | `/v1/pair` | 已连接的设备：→ `{code, link, expires}` |
| POST | `/v1/selfhost/key` | 已连接的设备：换密钥 → `{key, link}` |
| GET | `/v1/status` | 多 `mode: "selfhost"`、`server: {version, storage, region, key: "set"\|"weak"\|"missing", quota}` |

- `/v1/auth/google`、`/v1/auth/apple`、`/v1/me/sign-ins` 在自部署里一律 404；`DELETE /v1/me` 禁止（没有可删的账号）。
- 设备管理沿用 `GET/DELETE /v1/sessions`，撤销后实时通道立即断开（4401）。
- 会话：应用 365 天、CLI 90 天，滑动续期，和官方一样。

### 2.5 配对页

`GET /pair` 是服务器上一个无脚本的静态页（CSP `default-src 'none'`）。井号后的密钥或配对码不会发给服务器，页面也拿不到，所以它只说明「复制这个页面的地址，粘贴到 Quiet 的 设置 › 同步 › 连接已有的服务器」。

两种链接各有用处：

- 文字链接（给电脑粘贴、给 CLI）用 `https://<服务器>/pair#…`；
- 二维码（给手机扫）编码成 `quietmd://open?view=sync&connect=<URL 编码的 https 链接>`：iOS 相机直接提示「在 Quiet 中打开」，Quiet 打开 设置 › 同步 并填好链接，用户点「连接」才连。

## 3. 部署

### 3.1 在 Quiet 里一键部署（`fdl_core::remote::cloud::deploy`）

点「部署到 Cloudflare」后不再是多步向导（2026-12-08 简化）：

1. **拿令牌**：应用打开预填好权限的令牌页
   `https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys=[…]&name=Quiet%20Sync&accountId=*&zoneId=all`
   （Workers Scripts 编辑、D1 编辑、Workers R2 Storage 编辑、Account Settings 读取、Workers Routes 编辑、Zone 读取），设置页换成「等你复制令牌…」（`Setup::Token`）。用户点「继续 › 创建令牌 › 复制」，回到 Quiet：应用回到前台时读一次剪贴板（`ui::own::watch`，每 0.4 秒看一次有没有活动窗口），像 Cloudflare 令牌（40–120 位字母数字和 `-_`，`deploy::looks_like_token`）且没试过就直接部署。读不到时有个备用的令牌框和「部署」按钮，还有「重新打开 Cloudflare」「取消」。令牌存在钥匙串里（服务 `md.quiet.cloud`、账户 `cloudflare@<服务器主机名>`），只用来升级。
2. **域名只在需要时问**：等令牌的同时查 `https://www.cloudflare.com/cdn-cgi/trace` 的 `loc`（`deploy::country_here`），在中国大陆（`CN`）就直接显示域名框和原因（workers.dev 在大陆访问不了，§4.2），这时剪贴板里的令牌先放进令牌框，等填了域名再部署；别处默认不问，「使用自己的域名…」可以展开。其余取推荐值：名字 `quiet-sync`、账号取令牌能用的第一个、存储自动（账号开了 R2 用 R2，否则 Durable Objects）、区域自动（同一个 `loc` 换算，§4）。CLI 全部可调。
3. **部署**：进度条逐项走，实测 19 秒（§9）：
   1. 列出令牌能用的账号，取 workers.dev 子域名（没有就建一个 `quiet-<随机>`）；
   2. 建 D1 `quiet-sync`（`primary_location_hint` = 区域）；同名已存在就复用（重装、升级）；
   3. 存储选 R2 时建桶 `quiet-sync-objects`（`locationHint`）；
   4. 上传 Worker（内嵌在应用里的打包好的脚本，`cloud/selfhost/worker.js`；绑定 D1、R2 或 Blobs DO、Library/Account/Limiter/Blobs 四个 DO、`MODE=selfhost`、配额、区域；DO 迁移标签；`placement: smart`；`observability` 关）；
   5. 打开 workers.dev 路由；有自定义域名就挂上（`/workers/domains`）；
   6. 不设 Cron（免费套餐每账号只有 5 个，可能已经用完）：到期的工作由请求顺手派发（§5）；
   7. 等 `/v1/status` 回 `mode: selfhost`（新的 workers.dev 子域名证书最多要一两分钟，最多等 240 秒），Worker 第一次被访问时自己跑 D1 迁移（§6.2）；
   8. 密钥由应用生成（`qk_` + 52 位 base32，256 位），作为 `QUIET_KEY` 的 secret 绑定随脚本一起上传；再部署一次就换一把新的，并清掉 D1 里旧的 `key_hash`（`DELETE FROM selfhost WHERE k='key_hash'`），让新的生效；用它把这台设备连上，切换到「自己的服务器」。升级时只传脚本和普通变量，`keep_bindings: ["secret_text"]` 保住密钥。

  失败时说清哪一步、为什么（如「这个令牌没有 D1 的权限」），点重试从失败的那步接着做，已建的资源复用，不会重复建。

### 3.2 Deploy to Cloudflare 按钮

`cloud/selfhost/` 自成一体：`worker.js`（打包好的脚本，由 `npm run build:selfhost` 生成并提交，`npm test` 检查和源码一致）、`wrangler.jsonc`（D1 不写 id，部署时自动创建；不绑 R2，因为开 R2 要先在 Cloudflare 里加付款方式，按钮流程里会失败）、`.dev.vars.example`（列出 `QUIET_KEY`，部署页会让用户填）、`package.json`、`README.md`。按钮链接：

```
https://deploy.workers.cloudflare.com/?url=https://github.com/s1dashu/quiet-md/tree/main/cloud/selfhost
```

### 3.3 免费套餐

全部资源都在 Workers 免费套餐内，不需要付款方式：

| 资源 | 免费额度 | 一个人用的量 |
|---|---|---|
| Workers 请求 | 10 万次/天 | 一次编辑 1–2 个请求，几台设备一天几千次 |
| Durable Objects（SQLite） | 10 万次/天、5 GB 存储 | 默认的文件存储 |
| D1 | 500 万行读/天、10 万行写/天、5 GB | 会话、库、版本索引 |
| R2（可选） | 10 GB、100 万次写/月 | 开了 R2 才用 |

- 默认配额：Durable Objects 存储 4 GiB、R2 9 GiB（都在免费额度以下，不会被意外收费），满了就像官方一样提示「空间已满」；想要更多就在 Cloudflare 改 `QUOTA_BYTES`（向导和 `quiet sync deploy --quota` 也能改）。
- Durable Objects 存文件：一个 `Blobs` 对象，按 1 MiB 分片存在它的 SQLite 里（单个值上限 2 MB），对外是 R2 的同一组方法（get/put/delete/list/分片上传），所以 GC、导出、按范围读都不用改（`api/src/blobs.ts`）。

## 4. 全球访问速度

### 4.1 做法

- **Worker 在全球 300 多个边缘节点运行**，TLS 在离用户最近的节点终结。
- **数据只有一份，放在离主人近的地方**：D1 建库时带 `primary_location_hint`，Durable Objects 用 `locationHint`（`LOCATION_HINT`），都取部署时这台电脑所在的区域（向导用 `https://www.cloudflare.com/cdn-cgi/trace` 的国家对应到 `wnam enam sam weur eeur apac oc afr me`；也可手选）。单用户的数据只需要靠近这一个人；出差时多一次跨洲往返，但不影响正确性。
- **Smart Placement**：Worker 自动放到离 D1 和 DO 近的节点上跑，一个请求里的多次 D1/DO 调用不再每次跨洲，边缘到 Worker 之间只走一次 Cloudflare 内网。
- **所有 DO 都放进选定的区域**：`LOCATION_HINT` 设了时（只有自部署会设），`withObjects` 给 `ACCOUNT`、`LIBRARY`、`LIMITER` 三个命名空间套一层，`get` 默认带 `locationHint`，所以不管第一个请求从哪里来，对象都建在数据区域里（实测前没有这一层，欧洲区域的服务器因为第一次是从新加坡访问的，DO 建在了亚太，欧洲访问反而慢）。官方不设这个变量，行为不变。
- **少往返**：同步本来就是一次编辑一个请求（`/commit`）、拉取一个请求（`/changes`），推送走 WebSocket；自部署原样受益。`/v1/status`（客户端最常问、最先问）不等迁移检查，只查一次 D1；迁移在 `waitUntil` 里跑，其他请求照旧先等迁移。迁移检查本身先读 `d1_migrations`，表不存在才建，平时一次往返。

### 4.2 中国大陆

- `*.workers.dev` 在大陆被 DNS 污染 / SNI 阻断，基本不能用。**在大陆用必须绑自定义域名**：域名托管在 Cloudflare（免费套餐即可），向导里选上，或之后 `quiet sync deploy --domain sync.example.com`。
- 绑了自定义域名之后，大陆的请求走 Cloudflare 的国际网络（多数落在美西、香港、新加坡、东京的节点），能用，但延迟较高、晚高峰可能丢包。
- **Cloudflare 中国网络**（京东云合作，节点在大陆境内）需要 **Enterprise 套餐 + ICP 备案**，个人用户基本拿不到；而且它只加速缓存和边缘，Workers 的 D1/DO 仍在境外。所以我们不把它当方案，只在文档里写明。
- 对大陆用户的建议：选 `apac` 区域（数据放在香港/新加坡/东京一带），绑自定义域名；客户端本来就离线优先，网络慢只影响同步快慢，不影响编辑。

### 4.3 实测

部署后用 [Globalping](https://globalping.io) 的公开探针从各地对 `/v1/status` 和一次带鉴权的 `/v1/me` 发 HTTPS 请求（含 DNS、TCP、TLS、首字节），结果见 §9。

## 5. 后台任务

官方靠每小时一个 Cron 派发到期的工作（GC、清理删除超过 30 天的库、导出过期）。免费套餐每账号只有 5 个 Cron，用户可能已经用完，所以自部署不设 Cron：每个 isolate 每小时最多一次，在处理请求时用 `waitUntil` 跑同一个 `ops.due`（`selfhost.lazyDue`，排在迁移之后），效果一样，只是没人用的时候不会跑（也不需要跑）。想要准点可以自己在 Cloudflare 加一个 Cron 触发器，`scheduled` 照样能用。

## 6. 升级和协议兼容

### 6.1 服务器

- `GET /v1/status` 报 `server.version`（构建时的仓库版本号）和 `protocol`。
- 应用内嵌着同版本的 `worker.js`。设置页发现服务器版本比应用旧，显示「升级服务器」；点了用钥匙串里的 Cloudflare 令牌重新上传脚本（沿用现有绑定，读 `/workers/scripts/<名字>/settings`），几秒钟，期间同步照常（Cloudflare 原子切换版本）。令牌删了就提示再贴一次。
- 按钮部署的：用户在 GitHub 上把自己的仓库与上游同步（GitHub 的 Sync fork），Cloudflare 的 Workers Builds 自动重新部署。也可以在 Quiet 里升级（同名 Worker 直接覆盖）。
- 服务器**从不自动降级**：服务器版本比应用新时什么也不做。

### 6.2 数据库迁移

自部署的 Worker 自己迁移 D1：迁移 SQL 打包在脚本里（`api/src/migrations.gen.ts`，由 `migrations/*.sql` 生成），每个 isolate 第一次处理请求时比对 `d1_migrations` 表（和 wrangler 的表同名同结构，用 wrangler 迁移过的也认），缺的在一个 `batch` 里执行并登记（D1 的 batch 是事务，两个 isolate 同时迁移时后到的失败、重读即可）。官方环境不走这段，照旧 `wrangler d1 migrations apply`。

### 6.3 协议

- 协议版本仍是 1，新接口都是加出来的。旧服务器没有新接口时回 `404 no route`，客户端按现有机制退回旧请求（`/commit`、`/changes` 已经这样做）。
- 应用比服务器新、需要服务器的新能力时：客户端看 `server.version`，提示升级，不硬失败。
- 服务器比应用新：`min_app` 机制照旧（服务器认为应用太旧时 426，应用提示更新）。
- 对象格式、库格式（FORMAT）与官方完全相同：一个文件夹可以从官方搬到自己的服务器（在新服务器上「同步到云端」即可），反过来也一样。

## 7. 取舍

- **为什么不同时用两个服务器**：可以做到「这个文件夹走官方、那个走自己的」，但桌面状态、侧栏图标、网页客户端、iOS 的「先登录」流程都要从一个账号改成多个，用户也要多理解一层。实际需求是「用我自己的」，二选一、切换不丢已经覆盖；状态模型留了口子（`Home` 本来按服务器分开）。
- **为什么不用 Cloudflare Access / OAuth 当身份**：Access 免费 50 人，但要配置 Zero Trust、登录流程走网页，CLI 和 iOS 都要再做一套；一把随机密钥 + 设备会话最简单、最可靠，撤销和更换也清楚。
- **为什么默认不用 R2**：开 R2 必须先绑付款方式。Durable Objects 的 SQLite 存储在免费套餐里就有 5 GB。
- **为什么不嵌 Cloudflare 的 OAuth 登录**：Cloudflare 没有给第三方应用开放 OAuth 客户端注册；用 wrangler 的客户端 id 冒充 wrangler 不合适。预填权限的 API 令牌页是官方支持的做法。

## 8. 安全

- 密钥 256 位、只存哈希、常数时间比较、按 IP 限流；用户自填的少于 16 字符拒绝。
- 配对码 128 位、10 分钟、一次有效、只存哈希、只有已连接的设备能发。
- 自部署没有多租户：所有设备都是同一个用户的；撤销设备 = 作废它的会话 + 断开实时通道。
- CORS 只对 `ALLOWED_ORIGINS`（默认 app.quiet.md）开放，`Authorization` 头必须显式带；没有 cookie。
- Cloudflare API 令牌只存钥匙串，只在部署和升级时发给 `api.cloudflare.com`。
- 官方服务的行为不变：所有新代码在 `MODE !== "selfhost"` 时不生效（`api/wrangler.jsonc` 没改；`newSession` 从 `open()` 里抽出来，审计记录的文字和原来一字不差）。`test/security.test.ts` 断言官方环境下：`/v1/status` 没有 `mode`/`server`，`/v1/auth/pair` 401，`/v1/pair`、`/v1/selfhost/key` 404，没有 HTML 页面，跨源预检不放行。

## 9. 实测记录（2026-12-05）

在我们自己的 Cloudflare 账号（免费套餐的用法，资源名带 `selfhost-test`）上从零部署：`quiet sync deploy` 一次 19 秒（账号已开 R2，自动选 R2；区域 apac）；另部署了 DO 存储、weur 区域的两台，以及绑自定义域名的一台。两台临时 `QUIET_MD_HOME` 的设备：配对码连上第二台、双向同步、3 MB 附件（`.assets/` 下）走 DO 存储、更换密钥后旧链接被拒而已连的设备照常同步、`upgrade-server` 都正常。

延迟用 [Globalping](https://globalping.io) 公开探针测，每个地区 2 个探针，单位毫秒，是一次 HTTPS 请求的全部时间（DNS + TCP + TLS + 首字节 + 读完），探针机房到 Cloudflare 的距离也算在里面。`/v1/status` 不需要登录，最轻；`/v1/me` 带会话，一次要走 D1 和几个 DO，和官方服务完全相同的代码。

| 地区 | apac 区域 `/v1/status` | apac `/v1/me` | weur 区域 `/v1/status` | weur `/v1/me` |
|---|---|---|---|---|
| 香港 | 160–176 | 767–786 | 348–414 | 1620–1940 |
| 东京 | 109–125 | 653–714 | 359–372 | 1990–2030 |
| 新加坡 | 203–207 | 740–757 | 314–459 | 1530–1540 |
| 德国 | 356–399 | 1470–1710 | 226–227 | 432–448 |
| 伦敦 | 321–344 | 1470–2720 | 197–204 | 409–420 |
| 美东 | 237–256 | 1310–1380 | 218–279 | 746–849 |
| 美西 | 193–223 | 1140–1330 | 268–297 | 1165–1244 |
| 圣保罗 | 361–424 | 1730–1810 | 302–424 | 1270–1540 |
| 悉尼 | 196–205 | 910–1030 | 391–407 | 2170–2500 |
| 印度 | 223–383 | 1000–1240 | 342–568 | 1790–1920 |
| 约翰内斯堡 | 471–629 | 2070–2300 | 261–262 | 1440–1580 |
| 中国大陆（workers.dev） | 全部超时 | 全部超时 | 全部超时 | 全部超时 |

- **数据区域决定一切**：离数据区域近的地方，带会话的请求在 0.4–0.8 秒，跨洲 1–2.5 秒（一次请求里 D1、DO 各几次往返，每次都要回到数据区域）。同步是后台的、离线优先，跨洲只影响「多久同步到」，不影响编辑。所以向导按这台电脑的位置选区域，出差时慢一点是可以接受的取舍。
- **DO 要跟着区域走**：修之前（DO 建在第一个请求的地方，那次来自新加坡），weur 区域的服务器在欧洲 `/v1/me` 是 560–985；修之后 410–450。`/v1/status` 从串行三次 D1 改成一次后，apac 服务器在欧洲从约 850 降到 320–400。
- **中国大陆**：`*.workers.dev` 8 个大陆探针（北京、上海、广州、武汉、成都、长沙、郑州）全部连不上。同一台服务器绑自定义域名（`selfhost-test.sidasoftware.com`，apac 区域）后 8 个大陆探针全部 200：`/v1/status` 0.3–4.9 秒，多数 0.9–1.4 秒（上海、广州、南宁、台山快，长沙、个别上海晚上慢，TCP/TLS 握手就占了 1 秒以上）。和 §4.2 的判断一致：能用，但比境外慢，偶尔抖动。

