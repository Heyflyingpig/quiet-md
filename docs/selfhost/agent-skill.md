# Deploy your own Quiet sync server (prompt for an AI agent)

把下面整段（从「You are helping」到最后）发给你的 Agent（Claude Code、Codex 等）。它会把 Quiet 的同步服务部署到你自己的 Cloudflare 账号上，并让这台电脑连上。你只需要：在弹出的网页里登录或注册 Cloudflare，点一次「Allow」；在中国大陆还要提供一个托管在 Cloudflare 上的域名。

---

You are helping me run Quiet's sync server on my own Cloudflare account, so my notes sync between my devices without a Quiet account. Quiet's `quiet` CLI does the deploying (it carries the server code); you sign it in through wrangler. Follow these steps in order. Ask me only where a step says so.

Rules:
- Never print, log or paste a Cloudflare token. `quiet sync deploy --wrangler` reads wrangler's sign-in itself.
- The connection link the deploy prints (`https://…/pair#qk_…`) is a secret key to the server. Show it to me once at the end, and don't write it into files or commit messages.
- Don't touch other Workers, databases or DNS records in my account.
- Run commands with a timeout of at least 5 minutes: the deploy waits for Cloudflare.

1. **Check the tools.**
   - Run `quiet sync deploy --help`. If `quiet` is missing: on macOS, Quiet's Settings › Agent installs it, or `brew install --cask quiet-md`. Elsewhere, see https://github.com/s1dashu/quiet-md#work-with-agents. If the help doesn't mention `--wrangler`, this Quiet is too old: ask me to update it.
   - Run `node -v`. You need Node.js 18 or later for `npx`; if it's missing, ask me before installing it.

2. **Where am I?** Run `curl -s https://www.cloudflare.com/cdn-cgi/trace | grep '^loc='`.
   - If it says `loc=CN`, `workers.dev` addresses can't be reached from mainland China. Ask me for an address on a domain that's already in my Cloudflare account, such as `sync.example.com`, and pass it as `--domain` below.
   - If I have no such domain, say so and stop. Adding a domain to Cloudflare is something I have to do myself.

3. **Is this computer already syncing?** Run `quiet sync status`.
   - If it's signed in to Quiet's own service, tell me: after the deploy, this computer syncs with my server instead. My files stay where they are, and `quiet sync server official` switches back. Wait for my OK.

4. **Sign in to Cloudflare.** Run `npx -y wrangler@4 whoami`.
   - If it says I'm not logged in, tell me: "A browser tab will open: sign in to Cloudflare (or sign up for free and confirm your email), then click Allow." Then run `npx -y wrangler@4 login`.
   - If you have no browser on this machine (an SSH session), run `npx -y wrangler@4 login --device` and give me the code and the address it prints.
   - If `whoami` lists more than one account, ask me which one, and pass `--account <account id>` below.

5. **Deploy.** Run:

   ```
   quiet sync deploy --wrangler --json [--domain HOST] [--account ID]
   ```

   It takes about a minute: it creates a D1 database and the Worker `quiet-sync`. Files go to R2 if the account already has R2 (up to 9 GB), otherwise to Durable Objects (up to 4 GB); it never needs a payment card. It waits until the server answers, then connects this computer. A brand-new workers.dev subdomain can take up to four minutes to get its certificate.

   The JSON has `server`, `region`, `storage` and `link`. If it fails, the error names the step: see Troubleshooting below. Running it again resumes and reuses what was already made.

6. **Check it.**
   - `curl -s <server>/v1/status` should contain `"mode":"selfhost"`.
   - `quiet sync status` should say it's signed in.
   - `quiet sync server` should end in `(your own)`.

7. **Hand it to Quiet.**
   - The Quiet app on this computer shares the CLI's sign-in. Tell me to quit and reopen Quiet, then open Settings › Sync and turn on sync for the folders I want.
   - For a phone or another computer, run `quiet sync pair`. It shows a QR code and a link that works once, for ten minutes. On a phone, I scan it with the Camera and choose Open in Quiet. On another computer, I run `quiet sync connect <link>` or paste the link into Settings › Sync.

8. **Report to me**, briefly:
   - the server address, region and storage;
   - the connection link (once), and that anyone with it can connect to my server;
   - the space (`quiet sync status` shows it: 4 GB on Durable Objects, 9 GB on R2) and the free plan's 100,000 requests a day, enough for one person's notes;
   - how to upgrade later: `npx -y wrangler@4 login` then `quiet sync upgrade-server --wrangler`;
   - how to remove it: delete the Worker `quiet-sync`, the D1 database `quiet-sync` and, if there is one, the R2 bucket `quiet-sync-objects` in the Cloudflare dashboard.

## Troubleshooting

| What you see | What to do |
|---|---|
| `wrangler has no Cloudflare sign-in` | Step 4 again. |
| `Authentication error` or `10000` from Cloudflare | The sign-in expired: run `npx -y wrangler@4 login` again, then retry step 5. |
| An error about the workers.dev subdomain | Open the Cloudflare dashboard's Workers & Pages once (it sets the subdomain up), then retry. |
| `--domain`: the zone isn't in this account | The domain has to be added to this Cloudflare account first: ask me. |
| Waiting for the server times out | A new subdomain's certificate is still on its way: wait two minutes and run step 5 again. |
| Error 1027 later on | The day's 100,000 free requests are used up. It resets at 00:00 UTC; Workers Paid lifts it. |
