# MonoEmbed

Instagram previews for chat apps. Put `mono` before `instagram.com` in a link:

`https://www.instagram.com/reel/abc/` becomes `https://www.monoinstagram.com/reel/abc/`

A Rust Cloudflare Worker. Post data is cached in KV, so Instagram is contacted about once per post while its media link is valid.

## Deploy your own

You need [Rust](https://rustup.rs), [pnpm](https://pnpm.io/installation), and a Cloudflare account with [your domain added to it](https://developers.cloudflare.com/fundamentals/manage-domains/add-site/). A domain that ends in `instagram.com`, like `monoinstagram.com`, lets people just type a prefix into the link. With any other domain, they replace `instagram.com` with yours.

1. Clone the repo and install the tools:

   ```
   rustup target add wasm32-unknown-unknown
   cargo install "worker-build@^0.10"
   pnpm dlx wrangler login
   ```

2. In `wrangler.toml`, replace both `monoinstagram.com` domains with yours. Keep the `www` one, since Instagram links usually include it. No domain? Delete `routes` and set `workers_dev = true` to get a free `workers.dev` address.

3. Deploy. This also creates the KV namespace in your account:

   ```
   pnpm dlx wrangler deploy
   ```

4. Optional, but recommended: add a [Scrape.do](https://scrape.do) token. Posts are fetched through it when Instagram rate limits the Worker. Without it, those posts get no preview.

   ```
   pnpm dlx wrangler secret put SCRAPE_DO_TOKEN
   ```

   To use it locally too, put `SCRAPE_DO_TOKEN=<token>` in `.env`.

To try it, open an Instagram post link with your domain in place of `www.instagram.com`, or paste it in a chat.

## Commands

| | |
|---|---|
| Run locally | `pnpm dlx wrangler dev` |
| Test and deploy | `cargo test && pnpm dlx wrangler deploy` |
| Undo a deploy | `pnpm dlx wrangler rollback` |
| Watch logs | `pnpm dlx wrangler tail monoembed` |
| Forget one post | `pnpm dlx wrangler kv key delete --binding POSTS --remote <code>` |
