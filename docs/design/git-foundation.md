# 设计：数据用 Git，传输两条

状态：2026-12-09 技术验证完成、方案待用户拍板（第 12 节）。路线本身是用户 2026-12-08 定的：本机 Git 仓库是唯一的真相，版本历史和 Agent 安全网合成一套；云端对象改成标准 Git 格式，提交 id 和本机一致；传输分两条：Quiet Cloud 和用户自己的 Git 远端（取代 `feat/cloud-selfhost`）。0.2.4 照现状发，不受这条线影响。

相关文档：`agent-safety-net.md`（现有的 Git 历史）、`cloud-sync.md`（现有云同步，第 2 节对象格式）、`sync.md`（GitHub 同步）、`cloud-self-host.md`（被取代的自部署）。

---

## 0. 结论速览

| 验证项 | 结论 | 依据 |
|---|---|---|
| 1. gix 0.91 能否 push | **不能**：gix 只有 fetch，没有 send-pack。推荐 **(b) gix 管对象和 pack，我们在现有 `Http` trait 上自己实现 smart HTTP**。原型约 230 行，对本机 `git http-backend` 和 GitHub 都推送、拉取成功，`git fsck --strict` 通过；体积只多约 0.9 MB | §1.1 |
| 2. 手机上本机仓库的开销 | **可以接受**。15k 篇（19.7 MB 正文）首次建库 Mac 3.2 秒、效率核 8.6 秒，占盘 12–13 MB；每次提交 9 ms（效率核 21 ms），写 6 个文件约 28 KB。gix 不会整理仓库，要自己写，而且**必须做增量压缩**：一篇笔记改 200 次，不压 677 KB，压后 82 KB | §1.2 |
| 3. GitHub 当远端 | **能用，有硬边界**：单文件 100 MB 拒收；推送建议每仓库每分钟不超过 6 次；git 接口没有 CORS，**网页版不能直连**；授权推荐 GitHub App 只装一个仓库 + 用户令牌（device flow） | §1.3 |
| 4. 服务端转成 Git 格式 | **工作量小于预期**：现有 blob 的 id 已经是 Git 的 blob SHA-1，R2 里约 4 GB 的文件内容一个字节都不用动，只改写 tree、commit 和块列表（都在 Account DO 的 SQLite 里）。超过 32 MB 的文件不用 LFS 指针：分块只是存储方式，不进对象模型 | §1.4 |

**推荐的库**：继续用 gix 0.91（`sha1`、`revision`，加 `gix-pack` 的 `streaming-input`），不引入 libgit2/git2，不开 gix 的联网功能（reqwest）。smart HTTP 客户端、打包、增量压缩、整理仓库由我们自己写在 `crates/core`。

**最大的三个风险**（全表见第 10 节）：

1. **自写的 Git 底层**（push、增量压缩、整理仓库）出错会损坏仓库或推坏远端。缓解：每一步都用 C git 的 `fsck --strict` 和 `index-pack` 对拍，加随机测试；推之前本地自检 pack；整理仓库先写新 pack、校验通过再删旧的。
2. **提交 id 一致这件事让「删历史」变贵**：云端不能再像现在这样随便稀疏提交，永久删除一个文件要改写同步线，所有设备跟着换。缓解：分「只删内容、保留 id」（默认）和「改写历史」两档（第 8 节）。
3. **内测用户数据迁移**：187 个账号、124 个库、约 4.07 GB、29,876 个文件。缓解：只改写小对象，服务端分步做、可重放；旧格式保留 90 天；协议 v1 的客户端在库转换后收到「请更新」而不是出错（第 5.4 节）。

---

## 1. 验证

### 1.1 gix 能否 push 到标准 Git 远端

**结论：gix 0.91 不能 push。**

- `gix-protocol-0.69`（gix 0.91 用的版本）的源码只有 `fetch/`、`ls_refs.rs`、`handshake/`、`command.rs`，没有 send-pack。
- `gix-transport-0.63` 只在 `Service` 枚举里认得 `git-receive-pack` 这个名字（`src/lib.rs:43`），没有实现。
- `gix-0.91/src/push.rs` 只是 `push.default` 配置项的枚举；`remote/connection/` 下只有 `fetch`。

**两条路的比较**：

| | (a) 换 libgit2 / git2 | (b) gix + 我们自己的 smart HTTP（推荐） |
|---|---|---|
| 推送 | 有，成熟 | 自己写。原型 230 行已能推送、增量推送、删分支 |
| 拉取 | 有 | 自己写（协议 v2 的 `ls-refs`、`fetch`），收到的 pack 交给 `gix_pack::Bundle::write_to_directory` 建索引 |
| HTTP 栈 | libgit2 自带：Windows 用 WinHTTP，macOS/iOS 用 SecureTransport，Linux/Android 用 OpenSSL | 走现有的 `Http` trait：桌面 ureq（rustls），iOS NSURLSession，网页 fetch |
| 代理 | 只认 HTTP 代理，不走 0.2.4 的代理设置，不支持 SOCKS | 自动沿用设置里的代理（含 SOCKS） |
| iOS | SecureTransport，苹果从 iOS 13 起标为弃用，不支持 TLS 1.3 | NSURLSession，系统维护 |
| Android | 要交叉编译 OpenSSL。实测：NDK 27 下 `vendored-openssl` 第一次失败（找不到 `aarch64-linux-android-ranlib`），补了工具链软链接才过；以后每次升 NDK 都可能再踩 | 不引入 C 依赖 |
| 网页（wasm） | 不能编 | 对象编码是纯 Rust，可以编（gix 本身在 wasm 不编，网页只用我们的编码函数） |
| 体积（实测，单独编一个 cdylib，strip + thin LTO） | Android arm64 6.2 MB，iOS arm64 4.35 MB，macOS arm64 4.35 MB；这里面 TLS 和 HTTP 都是和应用现有 rustls 重复的一套 | 原型二进制 4.72 MB，对照组（只有应用已有的 gix 对象读写 + ureq + flate2）3.76 MB，**多约 0.97 MB**（主要是 gix-pack 的建索引和遍历）。已知 gix 联网版（reqwest）9.7 MB |
| 维护 | C 库、unsafe 绑定，崩溃难查 | 我们自己的代码要自己测（风险 1） |

**原型和实测**（代码在会话便笺 `gitspike/`，不进仓库；核心逻辑写进方案第 3.9 节的模块划分）：

- 推送：`GET info/refs?service=git-receive-pack` 读广告 → 算出远端已有的对象（远端各 tip 在本机能找到的，取它们的闭包）→ 本机 tip 的闭包减去它 → 写不做增量的 pack v2 → `POST git-receive-pack`（`report-status`）。
- 拉取：协议 v2，`ls-refs`（带 `ref-prefix`）→ `fetch`（`want`、`have`、`done`、`ofs-delta`）→ 解 side-band 拿到 pack → `Bundle::write_to_directory`。
- 本机 `git http-backend`（git 2.55）：首次推 6 个对象 342 字节、增量推 4 个对象，`fsck --strict` 通过；空库首次拉取 10 个对象、增量拉取只拿 4 个（`have` 生效），`fsck --strict` 通过。
- **GitHub**（推到 `s1dashu/quiet-md` 的临时分支 `spike/git-foundation-push`，随即删掉）：推送 `unpack ok`，receive-pack 1.4 秒（含 TLS 握手，经本机代理）；拉回空库 `fsck --strict` 通过；`ls-refs` 热连接 0.36–0.40 秒。删分支用同一套代码（新值全 0）。
- 轮询成本：v0 广告（`info/refs?service=git-upload-pack`）对 quiet-md 这种分支多的仓库每次 44 KB；v2 的能力广告只有 191 字节，`ls-refs` 加 `ref-prefix refs/heads/main` 只回一行。**轮询一律用 v2 `ls-refs`**。
- 注意：Git 协议 v2 只覆盖 upload-pack；**推送永远是 v0/v1 的 receive-pack**，一次推送要 GET + POST 两个请求。
- gix 建索引时会留 `.keep` 文件（`Outcome.keep_path`），引用更新后要删掉，否则以后整理仓库不会合并这个 pack。

### 1.2 本机仓库的开销

测试库用 `tools/perf/gen_library.py --vault N`（`N` 篇 Markdown + 200 张图片 + `.obsidian/`），放在临时目录。基准程序照 `git_history::History` 的做法：裸仓库、从「路径 → blob」表建分层 tree、引用在 `refs/quiet/` 下，gix 写松散对象。机器 M5 Pro；「效率核」一行用 `taskpolicy -c background` 把进程压到效率核上跑，近似手机的中小核。

| | 1000 篇（1201 个文件，正文 1.34 MB） | 15k 篇（15201 个文件，正文 19.7 MB） | 15k 篇，效率核 |
|---|---|---|---|
| 首次建库（读文件、写 blob、tree、提交） | 262 ms | 3.21 s | 8.58 s |
| 建库后 `objects/` | 1178 个文件，0.9 MB | 15180 个文件，13.2 MB | 同左 |
| 再扫一遍（按大小和时间复用 blob，不读内容） | 5.6 ms | 45 ms | 102 ms |
| 改一篇、提交一次（中位数 / 最大） | 1.9 / 2.7 ms | 9.2 / 11.8 ms | 20.9 / 28.0 ms |
| 每次提交的 IO | 新增 6 个文件，4.3 KB | 新增 6 个文件，27.6 KB | 同左 |
| 自己整理仓库（全部松散对象写成一个不压增量的 pack，gix 建索引，删松散对象） | 134 ms，0.9 MB | 1.67 s，12.3 MB | 4.03 s |
| 对照：C git `repack -adf`（带增量压缩） | | 0.23 s，11.3 MB | |

**推算到手机**：iPhone 和中高端 Android 的大核接近 M 系列效率核到性能核之间，闪存随机小文件写比 Mac 慢 1.5–3 倍。按效率核数字乘 1–1.5：15k 篇首次建库约 9–13 秒（后台做，不挡界面），每次提交约 20–40 ms，整理仓库约 4–6 秒（充电且空闲时做）；1000 篇首次建库 1 秒以内。

**从数字里得出的设计要求**：

1. **首次建库直接写成 pack，不写 15k 个松散文件**：手机上小文件多了既慢又占 inode。我们已有不压增量的 pack 写法（原型 40 行），建库时边读边写进一个 pack，最后交给 gix 建索引。
2. **整理仓库必须做增量压缩**。单独测了一篇 24 KB 的笔记连改 200 次（每次改一行）：不压增量的 pack 677 KB，`git repack -adf` 82 KB，差 8 倍。gix-pack 只会复用已有 pack 里的增量、不会算新的增量，所以要自己写 Git 的 delta 编码（copy/insert 指令，按块哈希找相同片段，C git 的 `diff-delta.c` 约 500 行）。只对同一路径的相邻版本算增量就能拿到绝大部分收益。
3. **大目录的 tree 很贵**：15k 篇的库每次提交多 27.6 KB，几乎都是重写「这篇所在目录」的 tree（几百个条目）。增量压缩之后很小；但也说明不要把成千上万个文件平铺在一个目录（GitHub 也建议每个目录不超过 3000 个条目，§1.3）。
4. 和现在的逐篇快照比：`.quiet/history/` 每篇最多 20 份原样副本、整个库上限 200 MB；Git 带增量压缩后同样的历史只要十分之一左右。

### 1.3 GitHub 作为远端的限制

都来自 GitHub 官方文档（2026-12-08 查），带「实测」的是本次自己请求过的。

| 项 | 事实 | 来源 |
|---|---|---|
| git 操作的频率 | 唯一官方数字是推荐上限：每仓库读（clone、fetch）每秒 15 次，**推送每分钟 6 次**。文档没说 git 操作算不算 REST 的每小时 5000 次，也没给 `ls-remote` 的数字 | [repository-limits](https://docs.github.com/en/repositories/creating-and-managing-repositories/repository-limits) |
| REST 的限额 | 用户令牌每小时 5000 次；次级限速每分钟 900 点、创建内容每分钟 80 次；文档说 "subject to change without notice" | [rate-limits-for-the-rest-api](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api) |
| 轮询 | 官方建议用 webhook 不要轮询；必须轮询时遵守 `x-poll-interval`；带 `Authorization` 的条件请求回 304 不计入主限额 | [best-practices](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api) |
| 单文件 | 50 MiB 警告，**100 MiB 拒收**；网页上传 25 MiB | [about-large-files](https://docs.github.com/en/repositories/working-with-files/managing-large-files/about-large-files-on-github) |
| 单次推送 | 2 GB | repository-limits |
| 仓库大小 | 建议小于 1 GB，强烈建议小于 5 GB；`.git` 推荐上限 10 GB；每个目录不超过 3000 个条目，深度不超过 50 | about-large-files、repository-limits |
| LFS | 免费账号存储 10 GiB、流量每月 10 GiB；超了 LFS 停用到下个月 | [git-lfs billing](https://docs.github.com/en/billing/concepts/product-billing/git-lfs) |
| 授权：OAuth App | device flow 要在 App 设置里手动开；作用域 `repo` = 用户全部仓库，无法限定单个仓库 | [authorizing-oauth-apps](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps)、[scopes](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/scopes-for-oauth-apps) |
| 授权：GitHub App 用户令牌 | 权限 = 用户能访问的 ∩ App 装了的仓库；令牌 8 小时过期，refresh token 6 个月；支持 device flow 和授权码 + PKCE；**原生应用不能内置私钥、不能自己签安装令牌** | [generating-a-user-access-token](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app)、[best-practices](https://docs.github.com/en/apps/creating-github-apps/about-creating-github-apps/best-practices-for-creating-a-github-app) |
| 授权：细粒度 PAT | 可只选一个仓库、Contents 读写；有效期 1–366 天或不过期，默认 30 天；组织可要求审批；可直接当 git 密码 | [managing-your-personal-access-tokens](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens) |
| 令牌当 git 密码 | 安装令牌写法 `x-access-token:<令牌>`；用户令牌文档没明说，**实测** OAuth 令牌（`gho_`）按这个写法推送成功 | [authenticating-as-an-installation](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/authenticating-as-a-github-app-installation) |
| 浏览器跨域 | **git smart HTTP 没有 CORS**：实测带 `Origin` 的 `info/refs` 回 200 但没有 `Access-Control-*` 头，对 `git-upload-pack` 的 OPTIONS 回 405；OAuth 端点也不支持预检。REST API 支持任意来源的 CORS | [using-cors](https://docs.github.com/en/rest/using-the-rest-api/using-cors-and-jsonp-to-make-cross-origin-requests)、[isomorphic-git 的 CORS 表](https://github.com/isomorphic-git/isomorphic-git#cors-support) |
| 一年没用的令牌 | 自动吊销；推到公开仓库里的令牌也会被吊销 | [token-expiration-and-revocation](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/token-expiration-and-revocation) |

**其他托管**：

- Gitea / Forgejo：git HTTP 的跨域由 `[repository] ACCESS_CONTROL_ALLOW_ORIGIN` 控制，默认不发（[config cheat sheet](https://docs.gitea.com/administration/config-cheat-sheet)）；实测 codeberg.org 也不发。令牌可当 Basic 密码；Forgejo 的令牌可以限定到指定仓库（[token-scope](https://forgejo.org/docs/latest/user/token-scope/)）。两家的 OAuth2 只有授权码 + PKCE、没有 device flow，而且要在每个实例上先注册应用，所以默认走令牌。
- GitLab：PAT 要 `write_repository`；OAuth 有 device flow（17.9 起）；gitlab.com 的 git 接口也没有 CORS（实测）。
- Codeberg：只给自由软件，私有内容 100 MB，[FAQ](https://docs.codeberg.org/getting-started/faq/) 明说不做私有托管。**不推荐给笔记用户**。

### 1.4 服务端改成标准 Git 格式的工作量

**现状**（`cloud-sync.md` §2）：blob 已是 Git 的 blob SHA-1（`"blob <长度>\0" + 内容`）；tree 和 commit 是紧凑 JSON，也按 `"<kind> <长度>\0"` 算 SHA-1，所以 id 看着像 Git、内容不是；超过 32 MB 的文件额外有 `chunks` 对象列出 8 MB 的块。

**要动的代码**：

| 位置 | 行数 | 改什么 |
|---|---|---|
| `cloud/shared/objects.ts` | 158 | 换成 Git tree/commit 的编码和解析（二进制 tree：`<mode> <name>\0<20 字节 id>`；文本 commit：`tree`、`parent`、`author`、`committer`、空行、说明）。约 200 行 |
| `cloud/api/src/account.ts` | 435 | 17 处 `decodeTree` / `decodeCommit`：tree 里不再有 `size`，改从对象索引表取；`chunks` 改成 blob 的存储属性 |
| `cloud/api/src/jobs.ts` | 524 | GC 标记、`file_versions` 写入、导出：遍历逻辑不变，换解析函数；块列表从对象种类变成 blob 的附表 |
| `cloud/api/src/index.ts`、`library.ts` | | `Quiet-Protocol: 2` 分流；`/changes` 回答里的 `size` 从索引取 |
| `crates/core/src/remote/cloud/object.rs`、`client.rs`、`fake.rs` | 290 + 725 + 377 | 客户端不再自己拼 JSON 对象，改成上传本机仓库里现成的 Git 对象 |
| `cloud/shared/vectors.json` 和两边测试 | | 用 C git 生成的对象当测试向量 |

**超过 32 MB 的文件**：不用 LFS 指针，也不保留自定义的 `chunks` 对象种类。Git tree 里照常写这个文件的 blob id（现在的 `Item.sha` 本来就是整个文件的 blob id）；服务端在对象索引里给这个 blob 记一张块表（块的 sha 和大小），R2 里按块存。上传和下载时分块、续传都是传输层的事；服务端在最后一块到齐时按流算整个 blob 的 SHA-1（Workers 的 `crypto.DigestStream` 支持 SHA-1），对上才接受。这样对象模型是纯 Git，标准 Git 接口出 pack 时把块串起来就是 blob。理由：LFS 指针会让「本机提交 id = 云端提交 id」在大文件上不成立（本机 tree 里是内容，云端 tree 里是指针），而且标准 git 客户端要另装 git-lfs。代价：服务端要能流式拼接大 blob（只在标准 Git 接口里用到）。

**正式环境现有数据**（2026-12-09 只读查 D1）：187 个账号；124 个库（123 个非空）属于 100 个账号；当前文件合计 4.07 GB、29,876 个；最大的库 1.15 GB / 5,894 个文件；`file_versions` 56,782 行；超过 32 MB 的文件 3 个、超过 100 MB 的 1 个（最大 120 MB，GitHub 会拒收）。

**转换**：对象 id 只在 tree 和 commit 上变，blob 不变，所以每个账号的工作量 = 它的 tree 数 + commit 数，在 Account DO 自己的 SQLite 里完成，不读 R2。按提交从旧到新：

1. 每个旧 tree 按 Git 格式重写（`dir` → `40000`，`file` → `100644`，名字按 Git 的规则排序，见 §7），得到新 id，记一张「旧 id → 新 id」表；
2. 每个旧 commit 重写成 Git commit：`tree` 和 `parent` 换成新 id，作者和提交者写设备名，时间用原来的，`device`、`format`、`app`、`enc` 写进说明末尾的尾注（`Quiet-Device: …`）；
3. 换 `libraries.head`、Library DO 的日志、`file_versions.commit_sha`；旧对象打上 `fmt=json` 标记，90 天后交给 GC。

和现有的后台任务一样放在 DO 闹钟里分步做，可以中断重来（映射表就是进度）。估计：最大的账号几千个 tree，一步处理一千个，几十步、几分钟。

**协议 v2 下新旧客户端共存**：见 §5.4。

---

## 2. 总体结构

```text
每个顶层文件夹                          本机 Git 仓库（唯一的真相）
  笔记、画板、数据表 …  ── 停笔 / Agent 一轮 ──▶  refs/quiet/<库 id>/work    本机细粒度，可改写
                                                refs/quiet/<库 id>/sync    同步线，= 远端的 main
                                                refs/quiet/<库 id>/names/* 命名版本（tag 对象）
                                                       │
                       ┌───────────────────────────────┴──────────────────────────────┐
                 传输一：Quiet Cloud                                          传输二：自己的 Git 远端
       现有 /v1 接口，协议 v2，搬运标准 Git 对象                GitHub、Gitea、Forgejo、任意 smart HTTP
       实时推送、打包、配额、网页版、手机                       我们的 smart HTTP 客户端（push v0 + fetch v2）
       以后加标准 Git 接口：git clone Quiet Cloud 上的库         轮询，无实时；不支持网页版
```

一个文件夹同一时间只接一种传输（和现在「GitHub 同步与云同步二选一」一样）。

---

## 3. 本机

### 3.1 仓库放哪、什么时候建

**每个顶层文件夹一个仓库，默认在后台建，不弹窗。** 这取代 `agent-safety-net.md` 里「用 Git 记录这个文件夹的改动？」的提示和 `git-history.json` 里的逐个文件夹选择：版本历史本来就默认开着，换成 Git 存以后同样默认开。设置里保留一个总开关（关了就退回「只在本机、不记历史」，同步照常，合并基准临时存在仓库里）。

位置沿用 `git_history::find` / `History::init` 的三种：

| 文件夹 | 仓库位置 | 写哪些引用 |
|---|---|---|
| 普通本机文件夹 | `<文件夹>/.git`（裸仓库，带 `quiet-made` 标记） | 我们的全部引用；`HEAD` 指 `refs/quiet/<库 id>/sync`，用户在文件夹里 `git log` 能看到同步线 |
| 在 iCloud、Dropbox、OneDrive、Google Drive 等云盘里（`cloud_kept` 的名单），或开了 Quiet 云同步、自己的 Git 远端 | 应用数据目录 `<本机数据>/quiet-md/git/<库 id>.git`，文件夹里不放 `.git` | 同上 |
| 已经是用户自己的 Git 仓库（文件夹或它的上层有 `.git`） | 用户的仓库 | **只写 `refs/quiet/…`**，不碰用户的分支、`HEAD`、暂存区、工作区、tag |

- 开了 Quiet 云同步的文件夹改放外面，是因为同步会把 `.git` 当成普通文件传上去；同步引擎和扫描本来就跳过 `.git`（`remote::engine::synced`、`shown::SKIP`）。
- 外置仓库和文件夹的对应靠库 id（`.quiet/` 里的），文件夹搬家、改名不断。
- 建库在后台线程做，首次建库直接写一个 pack（§1.2 要求 1），期间界面照常，版本历史面板显示「正在建立历史…」。
- 用户自己的仓库里不默认开「自己的 Git 远端」：推拉用户的分支是用户自己的事，我们只记历史。

### 3.2 提交粒度，以及和「云端与本机提交 id 一致」怎么兼顾

两条线：

- **`work`（本机细粒度）**：每次停笔（现在的保存节奏，停手约 0.5 秒保存，停笔一会儿合成一次提交）、每一轮 Agent 改动（`agent-safety-net.md` 的规则不变）都是一次提交，作者写「你」或 Agent 名。只在本机，**可以改写**（压缩旧历史时直接重建这条线）。
- **`sync`（同步线）**：每次同步推送时生成一个提交：父提交 = 远端当前的 head，tree = 合并后的整棵树，说明里列出这期间 `work` 上的作者（「你、Claude Code」）。**这个提交在本机生成、原样上传**，服务端只校验不重写，所以云端和本机 id 天然一致。推送节奏和现在一样（停笔 1.5 秒、最多攒 30 秒），在线时两条线几乎同步，离线一天回来就是一个合并提交。

为什么不把 `work` 的每个提交都推上去：推送量和服务端的提交日志都会翻几倍，GitHub 还有每分钟 6 次推送的建议上限；更重要的是一旦推上去 id 就固定了，本机就不能再压缩旧历史。版本历史界面把两条线按时间合起来显示（同一时刻 tree 相同的只显示一条），用户看不出两条线。

`work` 线的提交以最近一次 `sync` 提交为父：同步拉到别的设备的改动时，`work` 也记一个提交（作者是对方设备），这样 `work` 线自己就是完整的本机时间线，撤回某次改动（`revert`）只在 `work` 上算、结果照常同步出去。

### 3.3 版本历史并进 Git

现在有两套：逐篇快照（`crates/core/src/versions.rs`，`.quiet/history/<文档 id>/<毫秒>-*`，每篇最多 20 份、至少隔 5 分钟、整库 200 MB）和 Agent 安全网（`git_history.rs`）。合并后：

- **「版本历史」界面改从 Git 读**：一个文档的历次版本 = 沿 `work` 和 `sync` 两条线，这个路径的 blob 变了的提交（`git log -- <路径>`），每条显示时间、作者（你、Agent 名、对方设备名）。差异和恢复照旧：恢复单个文档 = 把旧 blob 写回去，记一次提交（可撤回）。
- **按路径还是按文档 id**：Git 按路径，现在的快照按文档 id。改名、移动后历史要接得上：查历史时沿提交往回走，遇到这个路径在父提交里不存在，就按 blob 相同或文档 id 相同（DocxXML 文档里有 id，`file_ids` 有本机的文件 id）找到旧路径继续走，和引擎的 `follow_moves` 用同一套判断。
- **命名版本用 tag**：给某个版本起名 = 建一个 tag 对象（名字、时间、说明），指向那次提交，引用放在 `refs/quiet/<库 id>/names/<名字>`。我们自己的仓库里同时写 `refs/tags/<名字>`，用户用 git 也看得到；用户自己的仓库里不写 `refs/tags/`，免得混进用户的 tag。命名版本永不被清理（§3.5）。
- **回收站**：删掉的文档还在历史里（删除前的最后一个提交里有它），`history-trash/` 不再需要；从回收站恢复 = 从那次提交取回。
- **数据表（`.sqlite`）**：照样进 Git，受单文件上限（§3.6）。SQLite 按页改，增量压缩效果尚可；数据表自己的按行合并不受影响。
- 「最多 20 份」「至少隔 5 分钟」这些设置项去掉，换成空间上限（§3.5）。

### 3.4 老快照的迁移

新版本第一次打开一个文件夹时，在后台把 `.quiet/history/` 导进 Git：

1. 按快照时间从旧到新，每份快照做一个提交，挂在一条单独的引用 `refs/quiet/<库 id>/imported` 上；提交的 tree 只有这一个文件，放在它现在的路径（按文档 id 找），提交时间 = 快照的毫秒时间，作者「你」，说明「从旧版本历史导入」。
2. 快照的名字（`<快照>.name`）导成 tag。
3. `history-trash/` 里的快照同样导入，路径用回收站里记的原路径。
4. 版本历史界面把 `imported` 当作第三条线一起读。导入的提交只在本机，从不推送（它们的 id 和别的设备不同，也不需要相同）。
5. 导完写一个标记；`.quiet/history/` 保留两个版本（旧版本还读它），之后由新版本删除。旧版本打开这个文件夹不受影响：它照样读写 `.quiet/history/`，新版本下次打开时把新增的快照补导进来（按文件名去重）。

不改文档库格式，不升 `store::FORMAT`。

### 3.5 空间上限和清理旧历史

- **上限**：每个文件夹的仓库默认取「200 MB 和文件夹自身大小的一半，两者取大」，设置里可调；手机上默认减半。界面里显示「历史占用」。
- **整理仓库（我们自己的 gc）**：空闲时（电脑：没有编辑 30 秒以上；手机：充电且在后台）做：标记全部引用可达的对象 → 写一个带增量压缩的新 pack → 校验（逐个对象能读出、sha 对得上）→ 换上新 pack、删旧 pack 和松散对象。松散对象超过 1000 个或 pack 超过 20 个时触发。15k 篇约 1.7 秒（Mac）/ 4–6 秒（手机推算）。
- **稀疏旧历史**（超过上限，或按保留策略）：
  - `work` 线和 `imported` 线：直接重建（本机独有，可改写），保留策略和云端一样：30 天内全留，30 天到 1 年每小时一个，1 年以上每天一个；命名版本指向的提交永远保留。
  - `sync` 线：已经推出去的提交 id 不能变，所以不稀疏中间的提交，而是**整体截断**：把某个较早的提交标成浅边界（Git 的 `shallow` 文件，gix 能读浅仓库），比它旧的提交和只被它们用到的对象删掉。远端（云端或 GitHub）上的历史不受影响，本机需要时再拉。
- **大文件**：超过 `git_history::MAX_FILE`（20 MB）的文件，tree 里照常写它的 blob id（保证和云端 id 一致），但**本机对象库不存它的内容**：当前版本就是磁盘上的文件，旧版本在云端。这是 Git 的部分克隆（partial clone）的做法：仓库配置 `extensions.partialClone`，缺的 blob 视为「在远端」。推到自己的 Git 远端时，缺的 blob 从工作区文件现读（sha 对得上才发），对不上（文件又改了）就只能推新的一版。用户自己的仓库不这么做（不改用户的仓库配置），大文件照现在一样不进历史。

### 3.6 单文件上限

- 本机历史：内容超过 20 MB 不存内容只存 id（§3.5）。
- Quiet Cloud：1 GB（不变）。
- 自己的 Git 远端：GitHub 100 MB 拒收，超过 50 MB 先提示；超过的文件不推，状态里列成「这个文件太大，不同步到 GitHub」，其余照常（和现在「Windows 非法文件名」的处理一样）。Git LFS 列为以后的可选项（第 11 节）。

### 3.7 撤回和 Agent 安全网

不变（`agent-safety-net.md`）：Agent 一轮一个提交，撤回 = revert，撤回本身也是提交。唯一的变化是这些提交在 `work` 线上，原来的 `refs/quiet/history/<库 id>` 改名为 `refs/quiet/<库 id>/work`（第一次打开时搬过去，旧名留一个符号引用两个版本）。

### 3.8 用户在外面改了文件

文件监听照旧。外面的改动（别的编辑器、iCloud 同步下来的）在下一次提交里以「在 Quiet 之外修改」记进 `work`（`git_history::outside_message` 已有）。

### 3.9 代码放哪

全在 `crates/core`（不依赖 GPUI），按职责拆：

- `git/repo.rs`：打开、建库、三种位置（从 `git_history.rs` 搬来）；
- `git/commit.rs`：两条线的提交、命名版本；
- `git/pack.rs`：写 pack、Git delta 编码、整理仓库、浅边界；
- `git/smart_http.rs`：push（receive-pack v0）和 fetch（upload-pack v2），只依赖 `remote::Http`；
- `git/objects.rs`：纯 Rust 的 tree / commit 编码（网页版也用，不依赖 gix）；
- `versions.rs` 留一层薄壳，接口不变、内部改从 Git 读，界面代码不用大改。

---

## 4. 同步引擎

- **合并基准改从 Git 取**：三方合并的基准 = 本机 `sync` 线上次同步到的那个提交里这个路径的 blob（`repo.find_object`）。`engine::keep_base` / `keep_base_batched` 写的 `bases/<sha>` 目录和 `sync_base.rs` 的 `state.json` 不再需要：路径 → 哈希的表就是那个提交的 tree，加上现有的「大小和修改时间」缓存。基准找不到（浅边界之外、大文件不存内容）时照现在一样向远端取（`base_blob` 的兜底保留）。
- **远端接口变了**：现在的 `SyncRemote::commit(branch, parent, changes, message)` 让远端生成提交（GitHub REST 由 GitHub 生成，云端由客户端拼 JSON），id 因远端而异。改成两步：本机生成 `sync` 提交，远端只做「拿到我缺的对象」（fetch）和「上传你缺的对象、比较后交换 head」（push）。`changed`、`tree`、`blob` 改为读本机仓库，只有本机缺的对象才向远端要。
- **`State.sending` 和「回答丢了的提交」**：推之前本机已经有了这个提交，下一轮看远端 head 是否等于它或以它为祖先（Git 的祖先判断，`descends` 不再需要沿 50 个父提交现查远端）。
- **冲突处理不变**：按块合并、冲突记录、反向记录（`cloud-sync.md` §6.5、§6.6）都照旧，输入从「基准文件 + 两边内容」变成「三个 blob」，合并器不用改。
- 合并结果是线性的：`sync` 提交的父提交只有远端 head 一个（和现在一样），不做 Git 的合并提交，所以 `git log` 是一条直线。被本机覆盖的对方改动由冲突记录保存，`Quiet-Kept-Mine` 尾注照旧。

---

## 5. 传输一：Quiet Cloud

### 5.1 保留什么

接口、实时推送（WebSocket）、`/commit` 一次推送、`/changes` 一次拉取、`/objects/batch` 打包下载、配额、限流、GC、导出、删除账号、网页版、手机：全部保留。变的只是对象的字节格式和「谁生成提交」。

### 5.2 协议 v2

- 请求头 `Quiet-Protocol: 2`；`/v1/status` 返回服务端支持的协议范围。
- 对象种类只剩 `blob`、`tree`、`commit`、`tag`，全是标准 Git 格式；服务端收到 tree / commit 用 Git 的解析器校验（格式、排序、引用的对象存在），重新算 sha，不改字节。
- 大 blob：分块上传（`PUT /v1/objects/:sha/parts/:n`），最后一块到齐时服务端流式校验整个 blob 的 sha（§1.4）。
- `/changes` 的回答里每个文件的 `size` 从服务端对象索引取（Git tree 里没有大小）。
- 客户端：上传的是本机仓库里现成的对象；`/objects/batch` 回答里的对象直接写进本机仓库（松散对象或一个小 pack）。
- 网页版：没有本机 Git 仓库（OPFS 里存文件和对象缓存），用 `git/objects.rs` 的纯 Rust 编码生成和本机一样的 tree / commit，id 一致。

### 5.3 服务端历史

- 提交日志、`file_versions`、`/history`、`/restore`：不变（`/restore` 照样写一个新提交）。
- **稀疏化要改**：现在每日 GC 会把稀疏掉的提交从日志里删掉。Git 格式下提交之间靠 `parent` 相连，删中间的提交会让链断开，标准 git 客户端会报错。改成：**提交和 tree 永远保留**（都很小，增量压缩后更小），稀疏化只删「被稀疏掉的版本独有的 blob」；这些提交在 Quiet 的版本历史里照样隐藏。标准 Git 接口（§5.5）只提供「blob 全都还在」的那段历史，更早的部分按浅克隆处理。
- 删掉的文件只留 30 天（`KEEP_DELETED`）：同上，删内容不删提交。

### 5.4 内测用户的迁移和新旧客户端共存

1. **服务端先上线双协议**：v1 和 v2 的接口都在；每个库多一个字段 `objfmt`（`json` | `git`），新建的库是 `git`。
2. **转换按库进行**：一个库第一次被 v2 客户端访问时，服务端排一个转换任务（§1.4 的步骤），期间对这个库的写入回 503 `converting`（附 `retry_after`），读照常。几十个提交的库几秒，最大的库几分钟。
3. **转换后 v1 客户端**：对这个库的请求回 426 `upgrade_required`，客户端显示「请更新 Quiet 以继续同步」（0.2.x 已有错误码到人话的映射，加一条）；桌面版有静默更新，手机走 TestFlight，内测用户都能很快更新。v1 客户端访问还没转换的库照常同步，不受影响。
4. **v2 客户端本机**：第一次连上已转换的库时，把云端的 `sync` 线拉进本机仓库（只拉 tree 和 commit，blob 本机都有），以后照常。
5. **旧对象**：转换后标记 `fmt=json`，保留 90 天（这期间可以回滚转换），然后交给 GC。
6. **回滚**：映射表保留，转换可以反向（新 id → 旧 id），所以发现问题时能把库退回 `json`，让 v1 客户端继续用。

不做「服务端同时维护两套格式、互相翻译」：内测只有几十个活跃用户，强制更新的代价远小于双写的复杂度。

### 5.5 以后：标准 Git 接口

让用户 `git clone https://git.quiet.md/<库 id>.git`（令牌当密码）拿到自己的库：

- **第一步只读**（clone、fetch，upload-pack v2）。服务端要出 pack：Workers 免费计划每次调用只有 10 ms CPU，现场压缩几千个对象做不到。做法：Account DO 的闹钟在库空闲时预先把对象打成 pack 存进 R2（不压增量也行，blob 已经 zlib 过），clone 时直接流式发出；增量 fetch 的 pack 小，可以现场生成。**付费计划（Workers Paid，每月 5 美元起，CPU 上限 30 秒）会让这件事简单很多，要用户拍板**。
- 第二步可写（receive-pack）：服务端解 pack 要把每个对象 inflate 一遍、算 sha，同样受 CPU 限制，放在付费计划之后。
- 认证：在账号页生成一个只读或读写的「Git 令牌」，不复用登录会话。

---

## 6. 传输二：自己的 Git 远端

取代 `feat/cloud-selfhost`（部署到用户自己的 Cloudflare）：自部署的用户想要的是「数据在我自己手里」，一个 GitHub 私有仓库或自建 Gitea 比一套 Worker + D1 + R2 + DO 简单得多，也不用我们维护第二套服务端。现在 `remote/github.rs`（REST API 的 GitHub 同步）一并被取代。

### 6.1 支持的远端

- GitHub（含 GitHub Enterprise）、Gitea、Forgejo、GitLab、任意 smart HTTP 远端（`https://…/仓库.git`）。
- 只用 HTTPS smart HTTP，不支持 SSH（手机上没有 ssh，也不想管密钥）。
- 推到远端的一个分支（默认 `main`，可选）。远端仓库可以是空的；不是空的、而且和这个文件夹没有共同历史时，问「合并进去」还是「换一个空仓库」。

### 6.2 授权

| 远端 | 默认 | 备选 |
|---|---|---|
| GitHub | **GitHub App「Quiet Sync」**，用户装到他选的那一个仓库上，用户令牌用 device flow 拿（桌面、手机、CLI 一样：显示 8 位码，用户在浏览器里输入）。令牌 8 小时过期，refresh token 6 个月，存钥匙串，到期自动续 | 细粒度 PAT（只选一个仓库、Contents 读写），给不想装 App 的人和 GitHub Enterprise |
| Gitea / Forgejo / GitLab | 访问令牌（界面里给一个直达「新建令牌」页的链接和要勾的权限） | GitLab 可用 OAuth device flow |
| 其他 | 用户名 + 密码或令牌 | |

- GitHub App 要我们在 GitHub 上注册（名字、权限 Contents: read & write、Metadata: read、开启 device flow），不用服务器，也不需要 webhook。
- device flow 的取令牌端点不支持浏览器跨域，所以只在原生端做；网页版不支持这条传输（§6.4）。

### 6.3 轮询节奏

GitHub 没有给原生应用的推送通知（webhook 要一台服务器收），所以靠轮询。每次轮询是一个 v2 `ls-refs`（带 `ref-prefix`，回一行，热连接约 0.4 秒）：

| 情形 | 节奏 |
|---|---|
| 窗口回到前台、手机回到前台 | 马上一次 |
| 本机刚推送 | 不轮询（刚推的就是最新） |
| 窗口在前台 | 每 60 秒 |
| 窗口在后台 | 每 5 分钟 |
| 电池供电且在后台、手机在后台 | 不轮询（手机靠系统的后台刷新） |
| 连续失败 | 指数退避，最长 15 分钟 |

推送：停笔 10 秒后推，同一仓库每分钟最多 6 次（GitHub 的建议上限），超出的改动攒到下一次。远端回 429 / 403 限速时遵守 `Retry-After`。按这个节奏一台设备一小时最多 60 次轮询，远低于每秒 15 次读的建议上限。

以后可选：Quiet Cloud 提供「GitHub 变更通知中转」（我们的 GitHub App 收 webhook，经现有 WebSocket 推给设备），这样 GitHub 远端也能近实时，但这需要用户登录 Quiet 账号，作为增值项，不在这次范围。

### 6.4 不支持的情况

- **网页版**：GitHub、GitLab、Codeberg 的 git 接口都没有 CORS，浏览器不能直连。可以由我们开一个代理，但代理会经手用户的令牌和全部笔记，和「数据在我自己手里」的初衷相反，**不提供**。网页版只支持 Quiet Cloud。
- **超过 100 MB 的文件**（GitHub）：不同步，列出来（§3.6）。
- **实时**：只有轮询（§6.3）。
- **服务端历史、配额、导出、删除账号**：由托管方负责。
- **用户自己的代码仓库**：文件夹在用户自己的仓库里时不提供这条传输（§3.1）。
- **SSH、Git LFS、子模块**：不支持（LFS 见第 11 节）。

---

## 7. Git 格式本身的坑

| 坑 | 处理 |
|---|---|
| **空文件夹**：Git 不记空目录 | 用户建的空文件夹里放一个 `.quiet-keep`（隐藏，扫描不显示）；文件夹有了别的文件就删掉。现在云同步的 tree 有 `dir` 条目所以没这个问题，转换时空目录补这个文件 |
| **tree 排序**：Git 比较名字时目录名后面当作有 `/`（`a.md` 排在目录 `a` 前面，因为 `.` < `/`） | `git/objects.rs` 和 `cloud/shared/objects.ts` 都按 Git 的规则排；测试向量用 C git 生成 |
| **大小写**：macOS、Windows 默认不分大小写，Git 分 | 同一个 tree 里只差大小写的两个名字：拉下来时后到的加 ` (2)`（现有 `cloud-sync.md` §6.6 规则）；本机提交时按磁盘上的真实大小写写；只改大小写的改名，按改名处理 |
| **Unicode 规范化**：macOS 文件名常是 NFD，Git 按字节存 | 写进 tree 一律用 NFC（现有同步引擎已经按 NFC 比较）；磁盘上是 NFD 的照旧，读写时按 NFC 对应；用户自己的仓库遵守它的 `core.precomposeUnicode` |
| **Windows 非法文件名**（`CON`、`aux.md`、结尾的点和空格、`<>:"\|?*`） | 现有 `safe_path`：本机有就留在本机不上传，远端有就不落盘，都列成「需要处理」。Git 里照存，所以 Mac 上的 `a:b.md` 推到 GitHub 没问题，只是 Windows 设备上不出现 |
| **symlink**（用户已有仓库里的，mode `120000`） | 不跟随、不写：读历史时显示「链接」，不提供恢复；我们自己的提交跳过 symlink（`git_history` 的 `walk` 现在就跳过，读树的 `flatten` 也只取普通 blob） |
| **submodule**（mode `160000`，gitlink） | 不进入、不显示；用户自己的仓库里保持原样（我们的树只记我们管的文件；`git_history::flatten` 已跳过 gitlink，推送原型的对象闭包也跳过） |
| 文件权限 | 一律 `100644`，不记可执行位；用户仓库里原有的 `100755` 保持 |
| `.gitignore` | 用户自己的仓库遵守（现有）；我们自己的仓库不读，全部记 |
| 行尾、`.gitattributes` 过滤 | 不做任何转换，按字节存。用户仓库里有 `text=auto` 时我们的 `refs/quiet` 记的是磁盘原样，不影响用户的提交 |

---

## 8. 删除和隐私

### 8.1 永久删除一个文件（误存的密钥、大图）

两档，界面里在版本历史的「永久删除」下面选：

**一、只删内容（默认，快）**

- 本机：从对象库删掉这个 blob（下次整理仓库时真正删掉），仓库里记一个「已删除」清单；历史里这一版显示「内容已永久删除」。提交 id 不变，`work` / `sync` 都不用改写。
- Quiet Cloud：新接口 `POST /v1/libraries/:id/purge {sha}`，服务端删掉 R2 里的内容和全部块，对象索引留一条墓碑；所有设备下次同步时也删本机的副本。标准 Git 接口遇到墓碑按缺失处理（只能 `--filter=blob:none` 克隆这段历史）。
- 适用：大图、误存的私密内容，绝大多数情况够用（只留下一个 SHA-1，反推不出内容）。

**二、改写历史（彻底，慢）**

- 本机：把含这个文件的全部提交重写（新 id），`work`、`sync`、命名版本都换；
- Quiet Cloud：服务端在一个 DO 事务里换 head 并把库的 `epoch` 加一；其他设备下次同步看到 epoch 变了，就把本机 `sync` 线换成新的，把还没推的改动在新线上重新提交一次（和离线回来的合并一样）；
- 自己的 Git 远端：force push。**GitHub 上的旧提交可能还留在缓存视图、fork 和 PR 引用里**，我们在界面上说明，并附 GitHub 官方的「从仓库删除敏感数据」页面，告诉用户要联系 GitHub 支持清缓存；密钥类内容提示立刻作废密钥本身。

### 8.2 端到端加密

和「标准 Git 对象、可以 `git clone`」不能兼得：服务端要校验 tree / commit、算稀疏化、写 `file_versions`、生成 pack，都得看懂对象。

| | 不加密（推荐默认） | 加密库（以后的可选项） |
|---|---|---|
| 服务端能看到 | 文件内容和文件名 | 只有加密的块和大小 |
| `git clone` Quiet Cloud | 能 | 不能（clone 下来是密文，类似 git-remote-gcrypt） |
| 服务端版本历史、单文件历史、导出 | 有 | 只有客户端能做，服务端只按时间保留整包 |
| 网页版 | 登录就能用 | 要先输入密钥 |
| 提交 id 一致 | 一致 | 本机 id 照旧，云端只存「加密包 → 本机 id」 |

建议：默认不加密（和现在 `enc: "none"` 一样），以后按需加「加密库」，开了就失去 `git clone` 和服务端历史。对「自己的 Git 远端」，选托管方就是选信任谁，我们不另外加密。

---

## 9. 和现有功能的关系

| 现有 | 之后 |
|---|---|
| `versions.rs` 逐篇快照 | 并进 Git（§3.3），导入老快照（§3.4） |
| `git_history.rs` Agent 安全网 | 成为 `git/` 模块的一部分；不再弹「用 Git 记录？」 |
| `engine::keep_base`、`sync_base.rs` | 删掉，基准从 Git 取（§4） |
| `remote/github.rs`（REST） | 被 smart HTTP 取代（§6） |
| `remote/cloud/object.rs`（JSON 对象） | 换成 Git 对象（§5.2） |
| `feat/cloud-selfhost` | 不再合并，被「自己的 Git 远端」取代 |
| 云同步的服务端稀疏化 | 只删 blob 不删提交（§5.3） |

---

## 10. 劣势和风险

| # | 风险 | 影响 | 缓解 |
|---|---|---|---|
| 1 | 自写 push / pack / delta / gc 出错 | 本机仓库损坏、推坏远端 | 用 C git 对拍（`fsck --strict`、`index-pack --strict`、`verify-pack`）；随机测试（随机树、随机改动、随机中断）；推送前本地用 gix 把将要发的 pack 读一遍；gc 先写新 pack、校验后再删旧的；CI 里加一个跑真 git 的集成测试 |
| 2 | 提交 id 一致让删历史变贵 | 服务端不能再删中间提交；彻底删除要所有设备换线 | 只删 blob 不删提交（§5.3）；永久删除分两档（§8.1） |
| 3 | 内测数据迁移出错 | 用户历史乱掉 | 只改写小对象、blob 不动；映射表可反向；旧对象留 90 天；先在 staging 拿 prod 的匿名化副本演练（D1 和 DO 导出），再按账号分批 |
| 4 | gix 升级破坏 API | 每次升级要改代码 | 锁到精确版本（`gix = "=0.91.0"`，现在写的是 `0.91`）；我们用到的面很窄：对象读写、引用事务、pack 索引 |
| 5 | 手机首次建库慢、占电 | 15k 篇约 10 秒 | 后台做、可中断续做；首次直接写 pack；1000 篇以内 1 秒内 |
| 6 | 仓库占盘 | 小设备空间紧 | 默认上限 + 增量压缩 + 大文件只存 id + 浅截断（§3.5）；设置页显示占用 |
| 7 | GitHub 限制和政策变化 | 推送被限速、规则改 | 遵守每分钟 6 次推送；只用公开的 smart HTTP；轮询用最便宜的 v2 `ls-refs`；限速时退避 |
| 8 | 用户用 git 命令同时操作我们的仓库 | 引用冲突 | 引用更新走 gix 锁文件、按旧值比对（现有）；拿不到锁就下次再提交；用户自己的仓库只写 `refs/quiet/` |
| 9 | 云盘把外置仓库和文件夹弄错位（换电脑、库 id 冲突） | 历史对不上 | 外置仓库里记文件夹路径和库 id；对不上时不复用，新建；重复的库 id 已有修复（`reid.rs`） |
| 10 | 网页版不能用自己的 Git 远端 | 部分用户期待 | 明确写进说明；网页版只走 Quiet Cloud |
| 11 | 版本历史按路径、旧快照按 id | 改名后历史断开 | 沿提交按 blob / 文档 id 找回旧路径（§3.3） |
| 12 | 标准 Git 接口受 Workers 免费计划 CPU 限制 | clone 做不了或慢 | 预先打包存 R2；或升级付费计划（待拍板） |
| 13 | 大文件不存内容（partial clone）让本机历史不完整 | 离线时看不了大文件的旧版本 | 界面标明「旧版本在云端」；可在设置里把上限调高 |

---

## 11. 分阶段计划和工期

按本项目「传统团队 12 个月 ≈ 12 天」换算（1 人月 ≈ 1 天）。每个阶段结束都能单独发版。

| 阶段 | 内容 | 传统工作量 | 我们 | 可并行 |
|---|---|---|---|---|
| P0 Git 底层 | `git/` 模块：对象编码、首次建库写 pack、Git delta 编码、整理仓库、浅边界、smart HTTP push/fetch（基于 `Http` trait，三端）；C git 对拍和随机测试 | 3 人月 | 3 天 | 与 P3 服务端部分并行 |
| P1 本机历史 | 每个顶层文件夹默认建仓库（三种位置）；`work` / `sync` 两条线；版本历史界面改读 Git；命名版本 tag；回收站；老快照导入；空间上限和清理；安全网并入、去掉弹窗 | 2.5 人月 | 2.5 天 | 依赖 P0 |
| P2 同步引擎 + 自己的 Git 远端 | 基准从 Git 取、删 `bases/`；`SyncRemote` 改成 fetch / push；GitHub App + device flow、PAT、Gitea/GitLab 令牌；轮询节奏；大文件和非法文件名的提示；设置页、CLI（`quiet sync add-remote` 等）；替换 `github.rs` | 3 人月 | 3 天 | 依赖 P0 |
| P3 Quiet Cloud 协议 v2 | 服务端 Git 对象解析和校验、大 blob 分块校验、`objfmt`、转换任务和回滚、426 / 503；客户端 v2；网页版用纯 Rust 编码；staging 演练 prod 副本；按账号分批迁移内测数据 | 3 人月 | 3 天 | 服务端部分可和 P0 并行 |
| P4 手机和收尾 | iOS / Android 上的后台建库和整理（充电、后台任务）；性能回归（15k 篇库）；文档、指南、七种 README | 1 人月 | 1 天 | |
| P5 标准 Git 接口（只读） | upload-pack v2、预打包、Git 令牌 | 2 人月 | 2 天 | 视付费计划而定，可后置 |

合计约 14.5 人月 ≈ 14.5 天；按两三条线并行，P0–P4 约 8–9 天日历时间，P5 另算。

---

## 12. 需要用户拍板

1. **本机仓库默认开、不弹窗**，取代 Agent 安全网 12-06 定的「用 Git 记录这个文件夹？」提示（§3.1）。建议：默认开，设置里留总开关。
2. **不引入 libgit2，自己写 smart HTTP 和 gc**（§1.1）。建议：自己写。
3. **云端稀疏化改成「删内容不删提交」**，以及永久删除的两档（§5.3、§8.1）。
4. **内测迁移用「转换后旧客户端提示更新」**，不做双格式互译（§5.4）。
5. **端到端加密暂不做**，默认标准 Git 对象（§8.2）。
6. **标准 Git 接口是否等 Workers 付费计划（每月 5 美元起）**再做（§5.5）。
7. **GitHub App 用 Quiet 的名义注册**（名字、图标、权限），以及是否放弃 `feat/cloud-selfhost`（§6）。
8. **自己的 Git 远端不支持网页版**、不提供代理（§6.4）。
