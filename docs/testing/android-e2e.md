# Android 端到端测试（2026-12-05）

在模拟器上跑通登录、同步、编辑中文、离线后恢复。

- 环境、设计、验证结论：见 [android-spike.md](../design/android-spike.md) 和 [android.md](../design/android.md)。
- 截图：在 [../design/android-spike/](../design/android-spike/)。

## 环境

- **模拟器**：Android 16（API 36），google_apis，arm64-v8a，无窗口运行（`-no-window -gpu swiftshader_indirect`）。
- **安装包**：调试版 APK。原生库用 release 构建，编进 `QUIET_GOOGLE_DESKTOP_SECRET`。
- **云端**：staging。调试版启动时用 intent 的 `env` 字段传变量，只认 `QUIET_*`，只在可调试的包里生效：

  ```sh
  SEC=$(security find-generic-password -s quiet-cloud-test-secret -a staging -w)
  adb shell am start -n com.s1dashu.quietmd/.QuietActivity --es env "'QUIET_CLOUD_API=https://staging.api.quiet.md
  QUIET_CLOUD_TEST_SECRET=$SEC
  QUIET_CLOUD_TEST_EMAIL=android-e2e@example.com'"
  ```
- **对端「电脑」**：本仓库编的 `quiet` CLI，用临时的 `QUIET_MD_HOME`、`QUIET_MD_FOLDERS`、`QUIET_CLOUD_HOME`，同一个 staging 测试账号。用 `sync clone` 和 `sync now` 收发。
- **中文输入**：模拟器上的 Gboard 拼音装不上语言包（没有 Google 账号），系统自己的搜索框里也只打出字母。所以用调试版的测试输入法，按真输入法的顺序调用 InputConnection：

  ```sh
  adb shell am broadcast -a com.s1dashu.quietmd.TEST_IME --es op compose --es text nihao   # 组字
  adb shell am broadcast -a com.s1dashu.quietmd.TEST_IME --es op compose --es text 你好    # 候选替换组字
  adb shell am broadcast -a com.s1dashu.quietmd.TEST_IME --es op commit --es text 你好     # 上屏
  ```
- **断网**：`adb shell svc wifi disable; adb shell svc data disable`（恢复用 `enable`）。
- **不碰的东西**：真实文档库 `~/Documents/Quiet.md` 和正式环境。

## 用例

| # | 用例 | 结果 |
|---|---|---|
| 1 | 首次启动（清空数据）：登录页，Google 在前、Apple 在后，条款链接 | 通过（`01`） |
| 2 | 点「用 Google 登录」（有 Play 服务、没有账号） | 通过：打开系统的添加账号流程；按返回取消，回到登录页，不报错 |
| 3 | staging `test:` 登录 | 通过：直接进入，云端文件夹自己拉下来（`14`） |
| 4 | 新建文件夹、新建文档、输入英文 | 通过 |
| 5 | 点标题 | 第一次失败（打开了封面选择器），已修；修后光标进标题，「添加图标 / 添加封面」显示在标题上方（`03`） |
| 6 | 在标题里按软键盘回车 | 第一次失败（回车被吞掉），已修；修后在光标处分块（`04`） |
| 7 | 中文组字：nihao → 你好 → 上屏，再上屏「世界，测试」 | 通过：组字带下划线，候选原地替换（`05`–`07`） |
| 8 | 自动保存：强制结束后重开 | 通过：文件里是刚才的中文 |
| 9 | 手机 → 电脑：CLI `sync clone` 拉下手机建的文件夹 | 通过：内容逐字一致 |
| 10 | 电脑 → 手机：CLI 新建文档并 `sync now` | 通过：约 9 秒后出现在手机上（`08`） |
| 11 | 手机断网后改文档 A，同时电脑改文档 B；恢复网络 | 通过：手机 5 秒内收到 B，电脑收到 A，没有冲突副本 |
| 12 | 断网时的重试频率 | 第一次失败（每 1.5 秒一次，停不下来），已修；修后按 10 秒、20 秒……退避 |
| 13 | 断网较久后恢复网络 | 加网络回调后通过：恢复网络 4 秒后上传 |
| 14 | 不带测试登录变量重启 | 通过：仍是登录状态，令牌在 Keystore 加密的存储里（`10`） |
| 15 | 返回：编辑器菜单、触摸编辑菜单、抽屉、文档 → 文件夹、顶层 | 第一次失败（直接结束了应用，菜单也不关），已修；修后逐层返回，顶层退到后台，重开还是原来的页面 |
| 16 | 深色模式 | 通过：实时切换，状态栏图标跟着变（`09`） |
| 17 | 长文档甩动 | 通过：有惯性（`11`） |
| 18 | 键盘避让 | 通过（`12`） |
| 19 | 长按 | 通过：弹出编辑菜单（`13`） |
| 20 | 导入 Markdown（系统文件选择器） | 通过（`15`） |
| 21 | 导出 Markdown 到「下载」（另存为） | 通过；对话框原来比屏幕宽，已修（`17`） |
| 22 | 分享文档 | 通过：系统分享面板里是文档文件（`16`） |
| 23 | 正式包：从 `https://download.quiet.md/latest/quiet-md-android-arm64.apk` 下载，核对 SHA-256、minisign（`packaging/update-key.pub`）和证书 SHA-1，卸载调试版后安装、打开 | 通过：登录页正常 |
| 24 | `quietmd://` 链接（0.2.8 起默认就理会 `connect=`；带 `--es env QUIET_SELFHOST=0` 启动则不理会）：`adb shell am start -a android.intent.action.VIEW -d 'quietmd://open?view=sync&connect=<quiet sync pair 的配对链接>'`，冷启动和应用已在运行时各一次；点「连接」；再 `quietmd://open?view=trash` | 通过：登录页问「连接到你的服务器 quiet-selfhost-test…？」，点连接后连上自部署测试服务器，云端文件夹下来；回收站链接打开回收站。设置 › 同步里断开后回到官方服务器的登录页 |
| 25 | 系统「文件」应用（2026-12-12）：侧栏出现「Quiet」，点进去能看到顶层文件夹和里面的文档（不显示 `.quiet`）；从「下载」用「复制到…」复制一个 .md 进 Quiet › lib | 通过：文件落在 Quiet 的文件夹里，Quiet 的列表里马上出现，能打开 |
| 26 | 别的应用改 Quiet 里的文件：自己编的测试应用（`ACTION_OPEN_DOCUMENT` 选 Quiet › lib › 那个 .md，读出来追加一行再写回） | 通过：切回 Quiet，打开的文档显示了追加的那行 |
| 27 | 文档信息 › 存储位置 | 通过：显示「「文件」› Quiet › lib › 安卓文件测试.md」，不再是 `/data/…` |

## 留给真机

- 真实输入法：Gboard、搜狗、百度、系统自带的拼音、五笔、手写。
- 用真实 Google 账号走一遍系统账号面板。
- 没有 Google Play 服务的手机：确认浏览器登录能回到 App。
- 帧率、内存、发热，后台被系统冻结后再回来。
