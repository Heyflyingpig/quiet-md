# Quiet sync server on your own Cloudflare account

Sync your Quiet folders through a server that runs on your own Cloudflare account. You don't need a Quiet account or a Google sign-in, and your files only pass through your account. The free Workers plan is enough. The design is in [docs/design/cloud-self-host.md](../../docs/design/cloud-self-host.md).

## The Deploy button (no command line)

[![Deploy to Cloudflare](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/s1dashu/quiet-md/tree/main/cloud/selfhost)

1. Click the button. Sign in to Cloudflare, or sign up for free and confirm your email.
2. Connect GitHub or GitLab when Cloudflare asks: it copies this folder into a repository of yours, which is how it updates later. On GitHub, keep **All repositories** so it can make the new one. If Cloudflare then shows **Select a repository**, don't pick one of yours: open the button's link again and choose your account under **Git account**.
3. On the setup page, leave everything else as it is (tick **Create private Git repository** if you like): the D1 database and the Durable Objects are made for you, and there is no secret to fill in. No payment method is needed. Choose **Deploy**.
4. It takes about a minute. When it's done, open the Worker's address (`https://quiet-sync.<your-subdomain>.workers.dev`) **within an hour** and choose **Set up this server**. It makes the server's key.
5. Choose **Open in Quiet**. Quiet asks whether to connect: choose **Connect**. To add a phone, choose **Add Device** in Quiet and scan the QR code with the Camera, then choose **Open in Quiet** on the page it opens.

In mainland China, `workers.dev` addresses can't be reached: in Cloudflare, add a custom domain to the Worker (Workers & Pages › quiet-sync › Settings › Domains & Routes) and open that address instead.

Cloudflare says **Invalid repository URL** for this button? Its page reads the repository from GitHub without signing in, and GitHub allows 60 such reads an hour per network address. On a shared network (an office, a VPN) they may be used up: try again within the hour, or from another network. Connecting GitHub in Cloudflare doesn't help here: the page still reads this repository without signing in.

To remove it later, delete the Worker and the D1 database `quiet-sync` in Cloudflare, and the API token `quiet-sync build token` under My Profile › API Tokens.

Missed the hour? In Cloudflare, add a secret `QUIET_KEY` (16+ characters) to the Worker, then enter it on the Worker's page for the link.

## From the app

Quiet (desktop) › Settings › Sync › **Your own server** › Deploy to Cloudflare opens Cloudflare's page that makes an API token with the right permissions. Copy the token there and come back to Quiet: it deploys and connects this computer. From the command line: `quiet sync deploy --wrangler` (after `npx wrangler login`), or `quiet sync deploy --token-stdin < token.txt`. For an AI agent, hand it [docs/selfhost/agent-skill.md](../../docs/selfhost/agent-skill.md).

## By hand with wrangler

```sh
cd cloud/selfhost
npx wrangler deploy                 # makes the D1 database on the first deploy
openssl rand -base64 32 | npx wrangler secret put QUIET_KEY
```

The server migrates its database itself on its first request. Nothing else needs to run.

## What it uses

| | Free plan |
|---|---|
| Worker requests | 100,000 a day; a device that syncs all day uses a few thousand |
| D1 (accounts, sessions, folder list) | 5 GB, 5 million reads a day |
| Durable Objects (each folder's history and the files) | SQLite storage: 5 GB in all; Quiet stops new uploads at 4 GB |
| R2 (optional, for more space) | 10 GB free; needs a payment method on the account. Add `{ "binding": "OBJECTS", "bucket_name": "quiet-sync-objects" }` under `r2_buckets`, or deploy from the app, which uses R2 when the account has it |

## Mainland China

`*.workers.dev` can't be reached from mainland China. Serve the server on a hostname of a domain you have on Cloudflare: Deploy in the app (or `quiet sync deploy --domain sync.example.com`) sets it up. By hand, add a Custom Domain to the Worker in the dashboard. The Cloudflare China Network needs an ICP filing and an Enterprise plan; without it, traffic from China goes to the nearest overseas location (usually Hong Kong, Tokyo or Singapore). See the design document, §4, for the measured latency.

## Security

- The key (`QUIET_KEY`, or the one made in the app) is the only way in. Devices exchange it once for their own session, which you can remove in Settings › Sync. **Change Key** replaces the key; connected devices stay connected.
- A device you add with **Add Device** never sees the key: it gets a one-time code that works for ten minutes.
- Only `https://app.quiet.md` may call the server from a browser (CORS); set `ALLOWED_ORIGINS` to change that.
- End-to-end encryption follows your devices: a self-hosted server allows it (`opt-in`), and for the folders your devices encrypt, the server (and your Cloudflare account) keeps only ciphertext. Set the variable `E2EE=off` on the Worker to turn it off, or `E2EE=default` to encrypt new folders by default.
- Lost every device and the link? In Quiet on a computer, open Settings › Sync › Your own server, paste the server's address and choose **Find with Cloudflare…**: with a token of the Cloudflare account it runs on, Quiet makes a new key, connects and shows the new link (`quiet sync recover ADDR --token-stdin` from the command line). By hand: set a new `QUIET_KEY` in Cloudflare, then run `DELETE FROM selfhost WHERE k = 'key_hash'` on the D1 database `quiet-sync` (Cloudflare dashboard › D1 › Console).
- The connection link looks like `https://quiet-sync.you.workers.dev/pair#qk_…`: the server's address, then its key after the `#`. Quiet shows it once deployed (copy it or save it to a file); **Add Device** on a connected device makes a one-time one at any time. Pasting the address alone says what's missing and where to get it.

`worker.js` is built from `cloud/api` by `npm run build:selfhost` in `cloud/`. Don't edit it by hand.
