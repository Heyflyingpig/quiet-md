// The privacy policy and terms of service (docs/design/cloud-sync.md §11).
// The privacy policy is final (end-to-end encryption, 0.2.8); the terms are still a draft:
// their wording needs the maintainer's review, contact addresses included.

export const UPDATED = "11 December 2026";

export const PRIVACY = `
<p class="muted"><a href="#en">English</a> · <a href="#zh">中文</a></p>
<section id="en" lang="en">
<p>Quiet is a note app that keeps your notes as files on your computer. Quiet sync is an optional service that keeps the folders you choose the same on all your devices. This policy covers Quiet sync and this website (app.quiet.md). Using Quiet without signing in sends nothing to us.</p>

<h2>End-to-end encryption</h2>
<p>Quiet sync encrypts your folders on your own devices before anything leaves them, with keys that only your devices hold. We store and pass on data we cannot read.</p>
<ul>
  <li><strong>What is encrypted:</strong> the contents of your files, their names and paths, your folders' names, every earlier version, and the names of your devices as your other devices see them.</li>
  <li><strong>What we can still see:</strong> your account's email address and name, how much space you use, how many objects you store and when they change, each device's platform and Quiet version, and when it last synced. We need these to run the service and to protect it from abuse.</li>
  <li><strong>How:</strong> each folder has its own keys, kept by your account's devices and sealed to each of them with a hybrid of X25519 and ML-KEM-768 (resistant to future quantum computers). Files are encrypted with XChaCha20-Poly1305 and every change is signed with Ed25519. Your devices check one another through a signed list of the account's devices, so the service cannot add a device of its own. The design is public in Quiet's source code (docs/design/cloud-e2ee.md).</li>
  <li><strong>Folders synced before encryption</strong> are encrypted on your device the next time it syncs. Then their unencrypted copies and versions are deleted from the service right away, and from our backups within 35 days.</li>
</ul>

<h2>Getting your files back on a new device</h2>
<p>Because we don't have your keys, we can't open your files for you, and we can't reset access. A new device gets the keys in one of these ways:</p>
<ul>
  <li><strong>From another of your devices:</strong> tap Allow there, or scan the code it shows, and check that both show the same four digits.</li>
  <li><strong>From your phone's or computer's own sync:</strong> on Apple devices, iCloud Keychain; on Android, Google's Block Store, used only when your device has a screen lock, which makes it end-to-end encrypted by Google. Apple and Google cannot read it. What they keep can let in one device, and your other devices show that a device came in this way.</li>
  <li><strong>A recovery code</strong> (optional) that you can export from Settings › Sync and keep somewhere safe. Exporting a new one turns the previous one off.</li>
  <li><strong>A recovery password</strong> (optional, off by default). It is only as strong as the password you choose.</li>
</ul>
<p>If you lose every device, have no system sync and no recovery code or password, your synced files cannot be recovered by anyone, including us. The copies on your computers are unaffected.</p>

<h2>What we collect</h2>
<ul>
  <li><strong>Your sign-in:</strong> your email address and, when you sign in with Google or Apple, the name and profile picture they share. We never receive your Google or Apple password.</li>
  <li><strong>The folders you choose to sync,</strong> encrypted as above.</li>
  <li><strong>Your devices:</strong> each device's platform, Quiet version and when it last synced.</li>
  <li><strong>Usage:</strong> how much space your account uses, and counts of requests used to protect the service from abuse.</li>
  <li><strong>Account events:</strong> sign-ins, exports, restores and deletions, with the time. These never contain your files' contents or names.</li>
</ul>

<h2>What we use it for</h2>
<p>Only to sync your folders between your devices, to show you your account, to keep the service running and safe, and to answer you when you write to us. We don't sell your data, we don't show ads, and we don't use your files to train AI models or for any other purpose. We couldn't read your encrypted files even if asked to.</p>

<h2>Where it is stored</h2>
<p>On Cloudflare's network (Workers, Durable Objects, D1 and R2), which may store and serve data in several countries. Everything travels over TLS and is also encrypted at rest by Cloudflare, on top of the end-to-end encryption above. On the web, a browser you let in keeps its keys in that browser's storage, wrapped by a key the browser won't export; signing out removes them.</p>

<h2>How long we keep it</h2>
<ul>
  <li>Every version of your files from the last 30 days; from 30 days to a year, one version per hour; beyond a year, one per day.</li>
  <li>A folder you delete can be brought back for 30 days, then it is removed for good.</li>
  <li>When you delete your account, your sessions end at once and all your data is deleted within 24 hours. Copies in our backups expire within 35 days. We keep only a record that an account with that internal id was deleted, and when.</li>
  <li>An export is kept for 24 hours, then removed. The service can export only what it can read: encrypted folders are exported from your devices, which hold their files.</li>
</ul>

<h2>Who else is involved</h2>
<ul>
  <li><strong>Cloudflare</strong> hosts the service and this website.</li>
  <li><strong>Google</strong> and <strong>Apple</strong> handle signing in when you choose them, and keep the system-sync copy described above when your device uses it. Their own privacy policies cover what they do.</li>
</ul>
<p>We share nothing else with anyone, unless the law requires it, and then we can hand over only what we hold: encrypted data we cannot read.</p>

<h2>Your choices</h2>
<ul>
  <li><strong>Export:</strong> download your folders as a zip from Settings › Sync in <a href="/?settings=sync">Quiet</a>.</li>
  <li><strong>Remove a device</strong> from end-to-end encryption in Settings › Sync. The folders then get new keys that device never sees.</li>
  <li><strong>Delete</strong> a folder, or your whole account and all its data, from the same page.</li>
  <li><strong>Stop syncing</strong> at any time in Quiet's settings; the files on your computer stay.</li>
</ul>

<h2>Contact</h2>
<p>Questions or requests about your data: <a href="mailto:privacy@quiet.md">privacy@quiet.md</a>. If we change this policy in a way that matters, we will tell you in the app before the change takes effect.</p>
<p class="muted">Last updated ${UPDATED}.</p>
</section>

<section id="zh" lang="zh-CN">
<h1>隐私政策</h1>
<p>Quiet 是一款把笔记作为文件存在你电脑上的笔记应用。Quiet 同步是一项可选服务，让你选中的文件夹在你所有设备上保持一致。本政策适用于 Quiet 同步和本网站（app.quiet.md）。不登录使用 Quiet 时，不会向我们发送任何内容。</p>

<h2>端到端加密</h2>
<p>Quiet 同步在你自己的设备上先加密，再上传；密钥只在你的设备上。我们保存和转发的是我们读不了的数据。</p>
<ul>
  <li><strong>加密的内容：</strong>文件内容、文件名和路径、文件夹名、所有历史版本，以及你的其他设备看到的设备名称。</li>
  <li><strong>我们仍能看到的：</strong>账号的邮箱和名字、占用的空间、存了多少对象以及它们何时变化、每台设备的平台和 Quiet 版本、上次同步时间。这些是运行服务和防止滥用所必需的。</li>
  <li><strong>怎么做的：</strong>每个文件夹有自己的密钥，由账号里的设备保管，用 X25519 与 ML-KEM-768 混合加密（可抵御未来的量子计算机）分别封给每台设备；文件用 XChaCha20-Poly1305 加密，每次改动都用 Ed25519 签名。设备之间通过一份签名的设备名单相互核对，服务器无法加进自己的设备。设计在 Quiet 源代码中公开（docs/design/cloud-e2ee.md）。</li>
  <li><strong>加密之前已同步的文件夹</strong>会在设备下次同步时在本机加密，之后服务器上未加密的副本和历史版本立即删除，备份中的在 35 天内过期。</li>
</ul>

<h2>在新设备上找回文件</h2>
<p>我们没有你的密钥，所以没法替你打开文件，也没法重置访问。新设备通过以下任一方式拿到密钥：</p>
<ul>
  <li><strong>从你的另一台设备：</strong>在那台设备上点「允许」，或扫它显示的二维码，并核对两边显示的 4 位数字一致。</li>
  <li><strong>通过系统自带的同步：</strong>苹果设备用 iCloud 钥匙串；安卓用 Google Block Store，且仅在设备设了锁屏、由 Google 端到端加密时使用。苹果和 Google 都读不了。它保存的内容只能加入一台设备，并且你的其他设备会显示有设备是这样加入的。</li>
  <li><strong>恢复码</strong>（可选）：在「设置 › 同步」中导出并妥善保存；导出新的恢复码后，旧的立即失效。</li>
  <li><strong>恢复密码</strong>（可选，默认关闭）：安全性等于你所设密码的强度。</li>
</ul>
<p>如果所有设备都丢了、没有系统同步、也没有恢复码或恢复密码，任何人（包括我们）都无法恢复已同步的文件。你电脑上的副本不受影响。</p>

<h2>我们收集什么</h2>
<ul>
  <li><strong>登录信息：</strong>你的邮箱；用 Google 或 Apple 登录时，还有它们提供的名字和头像。我们不会收到你的 Google 或 Apple 密码。</li>
  <li><strong>你选择同步的文件夹</strong>，按上文加密。</li>
  <li><strong>你的设备：</strong>每台设备的平台、Quiet 版本和上次同步时间。</li>
  <li><strong>用量：</strong>账号占用的空间，以及用于防止滥用的请求计数。</li>
  <li><strong>账号事件：</strong>登录、导出、恢复和删除及其时间，不包含文件内容或文件名。</li>
</ul>

<h2>用途</h2>
<p>只用于在你的设备之间同步文件夹、展示你的账号、维持服务运行和安全，以及回复你的来信。我们不出售数据、不投放广告，不用你的文件训练 AI 模型，也不作任何其他用途。即使有人要求，我们也读不了你加密的文件。</p>

<h2>存储位置</h2>
<p>存放在 Cloudflare 的网络上（Workers、Durable Objects、D1 和 R2），可能在多个国家存储和提供数据。所有传输都经 TLS，Cloudflare 还会在存储时加密，这是在上述端到端加密之外的又一层。在网页上，你允许加入的浏览器把密钥存在该浏览器的存储里，并用浏览器不允许导出的密钥再包一层；退出登录即删除。</p>

<h2>保存多久</h2>
<ul>
  <li>最近 30 天的每个版本；30 天到一年，每小时保留一个版本；一年以上，每天一个。</li>
  <li>删除的文件夹 30 天内可以恢复，之后永久删除。</li>
  <li>删除账号时，所有会话立即结束，数据在 24 小时内删除，备份中的副本在 35 天内过期。我们只保留「某个内部 id 的账号已于何时删除」的记录。</li>
  <li>导出文件保留 24 小时后删除。服务器只能导出它读得了的内容：加密的文件夹从你的设备导出，文件就在设备上。</li>
</ul>

<h2>涉及的第三方</h2>
<ul>
  <li><strong>Cloudflare</strong> 托管服务和本网站。</li>
  <li><strong>Google</strong> 和 <strong>Apple</strong> 在你选择时负责登录，并在你的设备使用时保存上文所述的系统同步副本。它们的行为由它们自己的隐私政策约束。</li>
</ul>
<p>除非法律要求，我们不与任何人分享任何其他内容；即使依法提供，我们能交出的也只有我们持有的、读不了的加密数据。</p>

<h2>你的选择</h2>
<ul>
  <li><strong>导出：</strong>在 <a href="/?settings=sync">Quiet</a> 的「设置 › 同步」中把文件夹下载为 zip。</li>
  <li><strong>移除设备：</strong>在「设置 › 同步」中把设备移出端到端加密，文件夹随即换上那台设备拿不到的新密钥。</li>
  <li><strong>删除</strong>某个文件夹，或整个账号及其所有数据，也在同一页面。</li>
  <li><strong>随时停止同步</strong>：在 Quiet 的设置中关闭，电脑上的文件保留。</li>
</ul>

<h2>联系</h2>
<p>关于你的数据的问题或请求：<a href="mailto:privacy@quiet.md">privacy@quiet.md</a>。如果本政策有重要变化，我们会在变化生效前在应用内告知。</p>
<p class="muted">最后更新：2026 年 12 月 11 日。</p>
</section>
`;

export const TERMS = `
<p class="note warn">Draft for review. These terms will be final before Quiet sync leaves its closed beta.</p>
<p>These terms apply to Quiet sync, the optional service that syncs your Quiet folders between your devices, and to this website. By signing in you agree to them. The Quiet app itself is open-source software under its own license.</p>

<h2>A beta</h2>
<p>Quiet sync is in beta and free. It may change, be unavailable at times, or lose data; keep the copies Quiet leaves on your computers, and export what matters. We provide it "as is", without warranties of any kind, as far as the law allows. Each account gets 2 GB of space, including older versions, and the limits shown in the app.</p>

<h2>Your content</h2>
<p>Your files remain yours. They are end-to-end encrypted, so we can't read them; you give us only the permission needed to store, copy and send them to your devices so the service works. You are responsible for what you store and for having the right to store it.</p>

<h2>What you may not do</h2>
<ul>
  <li>Break the law or infringe others' rights with the service, including storing material that is illegal to possess.</li>
  <li>Use it to distribute files to others, as a file host or a content delivery network.</li>
  <li>Attack, overload, probe or work around the limits of the service, or access accounts that aren't yours.</li>
  <li>Create accounts automatically or in bulk.</li>
</ul>
<p>We may suspend or close an account that breaks these rules or puts the service or others at risk. When we can, we tell you first and give you the chance to export your data.</p>

<h2>Ending</h2>
<p>You can stop using the service and delete your account at any time from Settings › Sync in <a href="/?settings=sync">Quiet</a> (on your computer or on the web). If we ever shut the service down, we will give at least 60 days' notice so you can export everything.</p>

<h2>Liability</h2>
<p>As far as the law allows, we are not liable for indirect or consequential damages or for lost data, and our total liability is limited to the amount you paid us for the service in the past twelve months (nothing, during the free beta). Nothing in these terms limits rights you have under laws that can't be waived.</p>

<h2>Changes and contact</h2>
<p>We may update these terms; if a change matters, we will tell you in the app before it takes effect. Questions: <a href="mailto:hello@quiet.md">hello@quiet.md</a>. Abuse reports: <a href="mailto:abuse@quiet.md">abuse@quiet.md</a>.</p>
<p class="muted">Last updated ${UPDATED}.</p>
`;
