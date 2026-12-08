# 云同步测试矩阵（2026-12-05 起）

0.2.3 一天里出了 5 个线上同步问题（见文末），这份矩阵把「同步要测什么、在哪测、自动还是手测」定下来。新功能或修复改到同步，就在这里补一行，标明由哪个测试覆盖。

只用 staging（`staging.api.quiet.md`）或本机 workerd / FakeCloud，不碰 prod 数据。staging 的测试登录密钥在钥匙串 `quiet-cloud-test-secret`（account `staging`），同一份也在 `~/.config/quiet/staging-test-secret`；e2e 用的邮箱域名 `@test.quiet.md` 要在 staging 白名单里。

## 分层

| 层 | 在哪 | 多久跑 | 覆盖 |
|---|---|---|---|
| 引擎单元 | `crates/core/src/remote/engine/tests.rs`（FakeRemote） | `scripts/check.sh` | 合并、冲突、首次三种情况、元数据分片、簿记文件 |
| 运行时 + 假服务 | `crates/core/src/remote/cloud/local_tests.rs`（FakeCloud） | `scripts/check.sh` | 首次上传/下载、分批、断线续传、暂停、实时计划、慢链路 |
| 多端模糊 | `local_tests.rs` `devices_converge_through_a_bad_network`（`FDL_FUZZ_SEEDS`，默认 4） | check.sh 4 个种子；nightly 用 `FDL_FUZZ_SEEDS=500` | 三端随机编辑/删除/移动/图片/同步/暂停，网络丢请求、丢回包、500，最后收敛且最后写的都在 |
| 网页客户端 | `crates/web-sync/src/tests.rs` | check.sh | OPFS 库、合并打开、断线 |
| staging e2e | `crates/core/tests/cloud_staging.rs`、`cloud_live_staging.rs`（`--ignored`） | 改同步时手动；发版前必跑 | 真服务：两端、并发、断点续传、大文件分块、配额、账号隔离、抢先提交 format.json、慢链路 |
| 慢链路 | `cloud_staging.rs` `a_slow_flaky_link_still_gets_there` + 代理（下） | 改网络层时、发版前 | 30 KB/s、连接随机掐断 |
| 桌面 UI | `docs/testing/desktop-sync-e2e.md`（harness 两实例） | 改同步界面时 | 登录、打开同步、冲突界面、暂停按钮 |
| 移动 / 网页 UI | `docs/testing/mobile-e2e-cases.md`、`web-e2e-cases.md` | 发 TestFlight / 网页前 | |
| 发布包验收 | 下面「发版前同步验收」 | 每次发版 | 用最终的包实测 |

慢链路代理：`python3 tools/sync-chaos/slow_proxy.py <端口> <字节每秒> <平均断连秒数>`（CONNECT 代理，所有连接共用带宽，每条连接活到一个随机时长就掐断），然后

```sh
QUIET_SLOW_PROXY=http://127.0.0.1:<端口> QUIET_CLOUD_BASE=https://staging.api.quiet.md \
QUIET_CLOUD_TEST_SECRET="$(security find-generic-password -s quiet-cloud-test-secret -w)" \
  cargo test --release -p fdl_core --test cloud_staging a_slow_flaky -- --ignored --nocapture
```

## 矩阵

图例：**A** = 自动（写明测试名），**M** = 手测清单，**—** = 还没有，标了负责的下一步。

### 场景 × 端

| 场景 | 引擎/假服务 | staging e2e | 桌面 macOS | 桌面 Windows | iOS | 网页 | 安卓 |
|---|---|---|---|---|---|---|---|
| 首次上传（空云端） | A `first_sync_three_ways` | A `two_devices_sync` | M | M | M | A web-sync | — |
| 首次下载（另一端） | A `a_first_download_comes_a_batch_at_a_time…` | A `two_devices_sync` | M | M | M | A | — |
| 增量编辑 | A 多个 | A `two_devices_sync` | M | M | M | M | — |
| 多端同时在线 | A `devices_converge_through_a_bad_network` | A `concurrent_devices_converge` | M（两实例） | — | — | M | — |
| 冲突（同一段） | A engine 冲突测试 | A `two_devices_sync` | M | — | — | — | — |
| 冲突一端选「都保留」后另一端的反向记录自动消失（选「知道了」则保留） | A `both_changing_one_paragraph_leaves_a_record_not_a_copy` | — | — | — | — | M（E3） | — |
| 删除、移动、改名 | A 引擎 + 模糊 | A | M | M | M | M | — |
| 嵌套根、借用外层 .assets | A `Borrowing` 测试（local_tests） | — 补 | M | — | — | — | — |
| 图片和附件 | A 首次下载测试、模糊 | A `a_slow_flaky…` | M | M | M | M | — |
| `.assets/` 以外的附件（Obsidian `attachments/`、PDF） | A `a_vaults_attachments_folder_comes_along_and_its_notes_show_the_pictures`（B 端打开笔记，两种引用都指向真实文件）、`only_quiet_mds_files_are_synced` | — | M | — | — | — | — |
| 大文件（>32 MB 分块） | A `a_first_download…`（40 MB） | A `big_files_go_in_chunks` | — | — | — | — | — |
| 上万个小文件 | A `store_bench` 外；— 补 15k 首次上传 | — 补（nightly） | M 大库测试 15k | — | — | — | — |
| NFD / Unicode 文件名 | A engine `safe_path` 等 | — 补 | — | — | — | — | — |
| Windows 不允许的文件名 | A `BadNames` | — | — | M | — | — | — |
| 配额用尽 | A | A `a_full_account_says_so` | — | — | — | — | — |
| 只有 `.quiet` 簿记的库（抢先提交） | A `quiet_files_alone_never_need_a_choice` | A `a_marker_put_there_first…` | — | — | — | — | — |
| 新登录后「云端的其他文件夹」立刻出现（首次取账号文件夹失败也会几秒内重试；旧会话的回包不算） | — | — | A `the_accounts_folders_show_after_signing_in_even_when_the_first_look_misses_them`（src/cloud/runtime_tests.rs） | — | — | — | — |
| 空文件夹同步（新建、清空后保留、删除；隐藏和依赖目录不同步；磁盘上不写标记文件） | A `empty_folders_sync_and_go`、`two_devices_sync_through_the_cloud` | A `attachments_and_empty_folders_come_along`、`two_devices_sync` | M | M | M | M（网页建空文件夹 → CLI/桌面出现） | — |
| 「X (2)」合并：云端那份含本机同名文件夹的全部内容（或只差开始指南）时，本机那份移走、云端那份改回原名，链接仍开着并继续同步；有差异则两份都留并提示一次 | A `a_folder_is_the_cloud_ones_only_when_nothing_would_be_lost`、`a_cloud_folder_beside_its_namesake_is_looked_at_once`（src/cloud/twins.rs） | A `tools/harness/cloud_twins.py`（桌面 + CLI，same/differs） | A `cloud_twins.py` | M | A `tools/harness/ios_cloud_twins.py`（iPhone 17 Pro 模拟器，same/differs） | — | — |
| 同步中的顶层文件夹改名后继续同步（不再报「不在了」），云端文件夹跟着改名 | — | A `tools/harness/cloud_rename_top.py` | A `cloud_rename_top.py` | M | M | — | — |
| 网页改名顶层文件夹后继续同步：页面和 worker 不经日志搬过去（不当成删除再新增），旧路径的改动映射到新路径，OPFS 文件跟着搬，云端文件夹改名（失败会重试）；别处改的名网页跟上 | A web-sync `a_folder_renamed_here_or_elsewhere_syncs_on_under_its_new_name` | — | — | — | — | M（staging 实测见 web-e2e-cases） | — |
| 同步线程在一轮中途被停下（改名、合并、退出应用）不会把文件夹记成「已暂停」 | A `a_folder_stopped_in_the_middle_of_a_run_is_not_paused`（src/cloud/runtime_tests.rs） | — | A 上面两个 harness 都核对 paused | — | A `ios_cloud_twins.py` | — | — |
| 删除正在看的文件夹后回到它的上级文件夹，不跳到别的顶层文件夹 | A 自检 `delete-open-folder`（src/selftest.rs） | — | A（自检） | A（自检） | — | M | — |
| 网页打开 PDF/图片：标签页和 PDF 查看器标题是文件名、下载也是文件名；同一文件复用同一个标签页 | — | — | — | — | — | M | — |
| 0.2.2 / 0.2.3 旧客户端连新服务端 | — | M：用旧发布包连 staging | M | M | M（TestFlight 1499） | — | — |

### 网络 × 操作

| 网络 \ 操作 | 首次上传 | 首次下载 | 暂停 / 继续 | 传输中编辑、删除、新建 |
|---|---|---|---|---|
| 正常 | A | A | A `pause_takes_hold_in_the_middle_of_an_upload…`、`…of_a_download…` | A `a_first_upload_follows_the_folder_as_it_changes` |
| 限速 30 KB/s | A 慢链路（staging） | A 慢链路（staging） | — 补：慢链路下暂停 ≤1 s（staging） | — |
| 高延迟 | — 代理加延迟 | — | — | — |
| 随机断连 | A 模糊、慢链路 | A `a_slow_link_gets_smaller_requests_and_finishes`、慢链路 | A 模糊 | A 模糊 |
| 回包丢失（服务端已落地） | A 模糊、`concurrent_devices_converge` | A | — | — |
| 500 / 426 | A 模糊（500）；426 → `Reason::Upgrade` 单元 | — | — | — |
| 中途退出再开 | A 暂停测试（新进程接着传） | A `an_interrupted_upload_resumes…` | A | — |

## 今天的 5 个线上问题和它们的复现测试

| # | 问题 | 根因 | 复现测试 | 状态 |
|---|---|---|---|---|
| 1 | 桌面已同步，网页和手机看不到文件（87 MB 只有对象） | 网页在桌面首次上传还没推完时，往空库提交了只有 `.quiet/format.json` 的第一版；桌面推送被拒，重试发现「两边都有文件」，停在要选择 | `quiet_files_alone_never_need_a_choice`（引擎）、`a_marker_put_there_first_doesnt_stop_the_first_upload`（staging，旧代码上复现） | 70662a42 已进 main，网页 prod 已部署 |
| 2 | 手机首次下载卡在 560/644 · 9% | 图片一批 64 MB、每个请求总超时 300 s，慢链路上每次都超时、整批重来 | `a_slow_link_gets_smaller_requests_and_finishes`、`a_slow_flaky_link_still_gets_there`（慢链路，旧代码下载一直失败） | 9704d8a9 |
| 3 | 点暂停没反应 | 暂停只发消息给正在跑首次上传的同步线程，它要等这一轮跑完才读；请求也没法中途取消 | `pause_takes_hold_in_the_middle_of_an_upload…`（≤1 s）、`…of_a_download…` | 本批 |
| 4 | 上传中删了笔记，总数不变 | 待传列表开始时扫一次定死 | `a_first_upload_follows_the_folder_as_it_changes` | 本批 |
| 5 | 0.2.2 发布包没带 Google desktop secret | 打包没传环境变量 | `scripts/release.sh` 的分段检查（03893ecb）；发版验收第 2 步 | 0.2.3 已修 |
| 6 | 删掉八成文件后云端仍占 934 MB | 删掉的页面进了 Quiet 回收站（会同步），它们的图片还在 `.assets` 里被引用；另外没被任何版本引用的对象被算进「当前文件」 | `managing space`（服务端：空间明细、清除历史、太新的对象稍后再收、永久删除立即释放） | 0.2.4（设置 › 同步 › 管理空间） |
| 7 | 笔记在 iCloud 云盘里又开 Quiet 同步 | 「优化存储」把文件换成 `.名字.icloud` 占位，旧代码当成删除传上去 | `an_icloud_placeholder_is_its_file_as_last_synced`（引擎）、`synced_folders_are_recognised`（识别 iCloud/Dropbox/OneDrive/坚果云…，设置页提示，不禁止） | 0.2.4 |

## 发版前同步验收（用发布包本身）

每个最终的包（macOS arm64 / x86_64、Windows、AppImage），各用临时 `QUIET_MD_HOME` 和 `QUIET_CLOUD_HOME`，连 **staging**（测试登录）或 prod（真实 Google 登录，用测试账号，不碰用户数据）：

1. **Google secret 编进去了**：`quiet sync login` 往回调口送假 code，回 `invalid_grant` 才对（`invalid_request` = 没编进去，不能发）。x86_64 要分段查。
2. **登录**：在应用里用 Google 登录，设置 › 同步显示账号。
3. **首次上传**：一个含图片、子文件夹、几百个文件的文件夹打开同步，进度的文件数和字节都往前走，显示「已同步」。
4. **另一端首次下载**：另一台（或另一个临时 home）把它同步下来，文件和图片逐字节一致；网页 app.quiet.md 和手机（TestFlight）也能看到文件和图片。
5. **暂停**：再开一个大文件夹上传，点暂停，界面立刻变「已暂停」，进度停住；继续后接着传，不从头来。
6. **慢网络**（发版前至少一次）：上面的慢链路测试跑通。
7. **staging e2e 全绿**：`cloud_staging`、`cloud_live_staging` 全部 `--ignored` 用例。

结果记进 `docs/releases/<版本>.md` 的「同步验收」一节。
