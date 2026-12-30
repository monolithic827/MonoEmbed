# MonoEmbed

Instagram previews for chat apps. Put `mono` before `instagram.com` in a link:

`https://www.instagram.com/reel/abc/` becomes `https://www.monoinstagram.com/reel/abc/`

A Rust Cloudflare Worker. Post data is cached in KV, so Instagram is contacted about once per post while its media link is valid.

## Setup

```
rustup target add wasm32-unknown-unknown
cargo install "worker-build@^0.10"
pnpm dlx wrangler login
pnpm dlx wrangler secret put SCRAPE_DO_TOKEN
```

When Instagram rate limits the Worker, the post is fetched through [Scrape.do](https://scrape.do). To run locally, put `SCRAPE_DO_TOKEN=<token>` in `.env`.

## Commands

| | |
|---|---|
| Run locally | `pnpm dlx wrangler dev` |
| Test and deploy | `cargo test && pnpm dlx wrangler deploy` |
| Undo a deploy | `pnpm dlx wrangler rollback` |
| Watch logs | `pnpm dlx wrangler tail monoembed` |
| Forget one post | `pnpm dlx wrangler kv key delete --binding POSTS --remote <code>` |
