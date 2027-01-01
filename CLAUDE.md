# CLAUDE.md

This file provides guidance to AI coding agents when working with code in this repository.

MonoEmbed is a Rust Cloudflare Worker that serves Instagram previews to chat apps. Someone changes `instagram.com` to `monoinstagram.com` in a link; chat apps read the Open Graph tags, and people are redirected to Instagram.

## Commands

```
cargo test                                   # all tests, run natively
cargo test reads_a_photo_from_the_markup     # one test, by name
cargo clippy --all-targets
cargo fmt
pnpm dlx wrangler dev                        # run locally
pnpm dlx wrangler deploy --dry-run           # check the wasm release build and config
pnpm dlx wrangler deploy                     # deploys to the live domain
pnpm dlx wrangler tail monoembed             # live logs
pnpm dlx wrangler kv key delete --binding POSTS --remote <code>   # forget one cached post
```

Wrangler runs `worker-build --release` itself. First-time setup is in the README.

## Request flow

`fetch` in `src/lib.rs` routes on the path only:

- **Post** (`/p/`, `/reel/`, `/reels/`, `/tv/`, optionally after a username): an HTML page of meta tags (`src/view.rs`).
- **Media** (`/media/<code>`): a redirect to the Instagram CDN file. The post page's tags point here, not at the CDN.
- **Image** (`/image/<code>`): the same, but for a video it is the still.
- **Share** (`/share/...`): resolves the link through Instagram's redirect, then redirects to `/p/<code>/` on this site.
- **Anything else**: redirects to the same path on Instagram.

Looking up a post tries these in order, stopping as early as it can:

1. KV (`POSTS`, keyed by post code).
2. The `/embed/captioned/` page.
3. The normal post page, only if the embed says "removed" (also said of public posts that can't be embedded) or withholds the video. It is bigger and rate limited more often.

Each page is fetched directly first, then through Scrape.do if the direct answer was `Page::Empty`. Scrape.do costs credits, so avoid adding calls to it. `SCRAPE_DO_TOKEN` is optional: without it, that fallback fails, is logged, and counts as `Empty`.

## Things to know

- `Page` in `src/extract.rs` drives the fallbacks. `Removed` means Instagram answered and the post is gone or private, and is cached in KV as an entry with no post. `Empty` means no usable data (login page, block, rate limit), and is never stored in KV.
- `video_withheld` means the post is a video but only its image was available. It triggers the normal page lookup, adds a note to the preview, and shortens the cache time to an hour.
- Each page has two parsers: embed JSON then markup, and post page JSON then meta tags. For carousels, the JSON parsers use only the first item.
- Cache lifetime comes from the media URL's `oe` parameter (hex Unix seconds), minus an hour. The same lifetime is used for KV and `Cache-Control`.
- All parsers build their result with `Post::new`, and the view shows every post with the same fields, so previews don't depend on the code path.
- Discord hides the description of videos when it only has meta tags, so the page also has a component embed (JSON in a `<script>`, at most 3000 bytes). Other apps use the tags.
- `Post` is stored in KV as JSON, so new non-`Option` fields need `#[serde(default)]` to read existing entries.
- Requests to Instagram use a plain `User-Agent` on purpose, since browser ones get an empty app shell. The `Accept` header is needed for the post page to include the video.
- Binary size affects startup time. This is why URLs are split by hand instead of with the `url` crate, and HTML is parsed with string searches.
- The code takes its domain from the request. `monoinstagram.com` in `wrangler.toml` is the owner's live domain and stays there; people deploying their own copy replace it, as the README explains.
