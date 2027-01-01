mod extract;
mod view;

use extract::{Page, Post, read_embed, read_post_page};
use serde::{Deserialize, Serialize};
use worker::*;

const INSTAGRAM: &str = "https://www.instagram.com";
const HOUR: u64 = 3600;
/// Failed lookups are remembered briefly, so retries stay few but recovery is quick.
const FAILED_TTL: u64 = 60;

/// What KV holds for a post ID. No post means Instagram says it was removed.
#[derive(Serialize, Deserialize)]
struct Entry {
    post: Option<Post>,
    /// Unix seconds.
    expires: u64,
}

/// Splits an absolute URL into host, path and query (with its `?`).
/// The `url` crate would nearly double the binary, and with it the Worker's startup time.
fn split_url(url: &str) -> Option<(&str, &str, &str)> {
    let rest = url.split_once("://")?.1;
    let rest = rest.split('#').next()?;
    let (rest, query) = rest.split_at(rest.find('?').unwrap_or(rest.len()));
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    Some((host, path, query))
}

#[derive(Debug, PartialEq)]
enum Route<'a> {
    Post(&'a str),
    Media(&'a str),
    Image(&'a str),
    Share,
    Other,
}

fn route(path: &str) -> Route<'_> {
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let valid = |code: &str| {
        code.len() <= 64
            && code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    match parts[..] {
        ["share", _] | ["share", _, _] => Route::Share,
        ["media", code] if valid(code) => Route::Media(code),
        ["image", code] if valid(code) => Route::Image(code),
        ["p" | "reel" | "reels" | "tv", code] | [_, "p" | "reel" | "reels" | "tv", code]
            if valid(code) =>
        {
            Route::Post(code)
        }
        _ => Route::Other,
    }
}

/// Instagram's media links carry their expiry in `oe`, as hex Unix seconds.
fn media_expiry(media_url: &str) -> Option<u64> {
    let query = media_url.split_once('?')?.1;
    let oe = query.split('&').find_map(|p| p.strip_prefix("oe="))?;
    u64::from_str_radix(oe, 16).ok()
}

fn entry_expiry(post: Option<&Post>, now: u64) -> u64 {
    // A withheld video is worth another try soon.
    post.filter(|p| !p.video_withheld)
        .and_then(|p| media_expiry(&p.media_url))
        .map_or(now + HOUR, |oe| oe - HOUR.min(oe))
}

fn now() -> u64 {
    Date::now().as_millis() / 1000
}

async fn request(url: &str, method: Method) -> Result<Response> {
    let headers = Headers::new();
    // Browser user agents get an empty app shell; plain clients get the data.
    headers.set("User-Agent", "MonoEmbed/1.0")?;
    // Without this, the normal post page leaves out the video.
    headers.set("Accept", "text/html,application/xhtml+xml")?;
    let mut init = RequestInit::new();
    init.with_method(method)
        .with_headers(headers)
        .with_redirect(RequestRedirect::Manual);
    Fetch::Request(Request::new_with_init(url, &init)?)
        .send()
        .await
}

async fn instagram(path: &str, method: Method) -> Result<Response> {
    request(&format!("{INSTAGRAM}{path}"), method).await
}

/// Fetches an Instagram page from another address, for when ours is rate limited. Costs credits.
async fn scrape_do(path: &str, env: &Env) -> Result<Response> {
    let token = env.secret("SCRAPE_DO_TOKEN")?.to_string();
    let target = js_sys::encode_uri_component(&format!("{INSTAGRAM}{path}"));
    // Chat apps don't wait long for a preview, so neither do we.
    let url = format!(
        "https://api.scrape.do/?token={token}&url={target}\
         &customHeaders=true&disableRedirection=true&timeout=10000&retryTimeout=5000"
    );
    request(&url, Method::Get).await
}

async fn read_page(
    source: &str,
    path: &str,
    read: fn(&str) -> Page,
    response: Result<Response>,
) -> Result<Page> {
    let mut response = response?;
    let status = response.status_code();
    let headers = response.headers();
    let location = headers.get("Location")?.unwrap_or_default();
    let cost = headers.get("Scrape.do-Request-Cost")?.unwrap_or_default();
    let left = headers
        .get("Scrape.do-Remaining-Credits")?
        .unwrap_or_default();
    let page = read(&String::from_utf8_lossy(&response.bytes().await?));
    let outcome = match &page {
        Page::Found(_) => "found",
        Page::Removed => "removed",
        Page::Empty => "empty",
    };
    console_log!("{source} fetch {path}: {status} {outcome} {location} cost={cost} left={left}");
    Ok(page)
}

/// Instagram directly, then through Scrape.do if that gave nothing usable.
async fn fetch_page(path: &str, read: fn(&str) -> Page, env: &Env) -> Page {
    let failed = |e| {
        console_error!("fetch {path} failed: {e}");
        Page::Empty
    };
    let direct = instagram(path, Method::Get).await;
    let page = read_page("instagram", path, read, direct).await;
    let page = page.unwrap_or_else(failed);
    if page != Page::Empty {
        return page;
    }
    let scraped = scrape_do(path, env).await;
    let page = read_page("scrape.do", path, read, scraped).await;
    page.unwrap_or_else(failed)
}

/// The embed page, then the normal page if the embed lacks the post or its video.
async fn fetch_post(code: &str, env: &Env) -> Page {
    let embed = fetch_page(&format!("/p/{code}/embed/captioned/"), read_embed, env).await;
    let done = match &embed {
        Page::Found(post) => !post.video_withheld,
        // The embed also says "removed" for public posts that just can't be embedded.
        Page::Removed => false,
        Page::Empty => true,
    };
    if done {
        return embed;
    }
    // Not tried first, because it is bigger and rate limited more often.
    let page = fetch_page(&format!("/p/{code}/"), read_post_page, env).await;
    match (&page, &embed) {
        (Page::Removed | Page::Empty, Page::Found(_)) => embed,
        _ => page,
    }
}

/// KV first, then Instagram. `None` means Instagram gave no usable answer.
async fn load_post(code: &str, env: &Env, ctx: &Context) -> Result<Option<Entry>> {
    let kv = env.kv("POSTS")?;
    match kv.get(code).json::<Entry>().await {
        Ok(Some(entry)) if entry.expires > now() => return Ok(Some(entry)),
        Ok(_) => {}
        Err(e) => console_error!("KV read failed: {e}"),
    }

    let post = match fetch_post(code, env).await {
        Page::Found(mut post) => {
            // The host Instagram returns is a cache near this server, not near the viewer.
            let global = |url: &str| {
                let (_, path, query) = split_url(url)?;
                Some(format!("https://scontent.cdninstagram.com{path}{query}"))
            };
            let Some(media_url) = global(&post.media_url) else {
                return Ok(None);
            };
            post.media_url = media_url;
            post.image_url = post.image_url.as_deref().and_then(global);
            Some(post)
        }
        Page::Removed => None,
        Page::Empty => return Ok(None),
    };
    let expires = entry_expiry(post.as_ref(), now());
    let entry = Entry { post, expires };
    let ttl = expires.saturating_sub(now());
    // KV refuses lifetimes under a minute.
    if ttl >= 60 {
        let (key, value) = (code.to_owned(), serde_json::to_string(&entry)?);
        ctx.wait_until(async move {
            let saved = match kv.put(&key, value) {
                Ok(put) => put.expiration_ttl(ttl).execute().await,
                Err(e) => Err(e),
            };
            if let Err(e) = saved {
                console_error!("KV write failed: {e}");
            }
        });
    }
    Ok(Some(entry))
}

fn cached(mut response: Response, ttl: u64) -> Result<Response> {
    let headers = response.headers_mut();
    headers.set("Cache-Control", &format!("public, max-age={ttl}"))?;
    Ok(response)
}

fn redirect(to: &str, ttl: u64) -> Result<Response> {
    let mut response = Response::empty()?.with_status(302);
    response.headers_mut().set("Location", to)?;
    cached(response, ttl)
}

/// Finds the post behind a share link, as a path on this site.
async fn resolve_share(path: &str, env: &Env) -> Result<Option<String>> {
    let response = instagram(path, Method::Head).await?;
    console_log!("instagram share {path}: {}", response.status_code());
    let mut location = response.headers().get("Location")?;
    // Instagram's rate limit. Other failures are bad links, which aren't worth a credit.
    if location.as_ref().is_some_and(|l| l.contains("is_from_rle")) {
        let response = scrape_do(path, env).await?;
        console_log!("scrape.do share {path}: {}", response.status_code());
        location = response
            .headers()
            .get("Scrape.do-Target-Redirected-Location")?;
    }
    let Some(location) = location else {
        return Ok(None);
    };
    let path = split_url(&location).map_or(location.as_str(), |(_, path, _)| path);
    Ok(match route(path) {
        Route::Post(code) => Some(format!("/p/{code}/")),
        _ => None,
    })
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, ctx: Context) -> Result<Response> {
    let url = req.inner().url();
    let (host, path, query) = split_url(&url).ok_or("bad request URL")?;
    let original = format!("{INSTAGRAM}{path}{query}");

    let target = route(path);
    let code = match target {
        Route::Post(code) | Route::Media(code) | Route::Image(code) => code,
        Route::Share => {
            let found = resolve_share(path, &env).await.unwrap_or_else(|e| {
                console_error!("share lookup failed: {e}");
                None
            });
            return match found {
                Some(post) => redirect(&post, 24 * HOUR),
                None => redirect(&original, FAILED_TTL),
            };
        }
        Route::Other => return redirect(&original, HOUR),
    };

    let entry = load_post(code, &env, &ctx).await?;
    let ttl = entry.as_ref().map_or(FAILED_TTL, |e| {
        e.expires.saturating_sub(now()).max(FAILED_TTL)
    });
    let post = match &entry {
        Some(entry) => entry
            .post
            .as_ref()
            .ok_or("This post is private or was removed, or the link is wrong."),
        None => Err("Instagram isn't responding right now. Try again in a minute."),
    };
    if target == Route::Post(code) {
        let origin = format!("https://{host}");
        let html = view::page(code, &origin, post);
        return cached(Response::from_html(html)?, ttl);
    }
    match post {
        Ok(post) => {
            // A photo is its own still.
            let image = post.image_url.as_ref();
            let image = image.filter(|_| target == Route::Image(code));
            redirect(image.unwrap_or(&post.media_url), ttl)
        }
        Err(_) => cached(Response::error("Media not found", 404)?, ttl),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes() {
        for path in [
            "/p/A-_1",
            "/reel/A-_1/",
            "/reels/A-_1",
            "/tv/A-_1/",
            "/nasa/reel/A-_1/",
        ] {
            assert_eq!(route(path), Route::Post("A-_1"), "{path}");
        }
        assert_eq!(route("/media/X"), Route::Media("X"));
        assert_eq!(route("/image/X"), Route::Image("X"));
        assert_eq!(route("/share/reel/X/"), Route::Share);
        assert_eq!(route("/share/X"), Route::Share);
        for path in [
            "/",
            "/nasa/",
            "/p/",
            "/p/a%22b/",
            "/p/a.b",
            "/stories/nasa/123/",
        ] {
            assert_eq!(route(path), Route::Other, "{path}");
        }
    }

    #[test]
    fn splits_urls() {
        assert_eq!(
            split_url("https://h/p/X/?a=1#f"),
            Some(("h", "/p/X/", "?a=1"))
        );
        assert_eq!(split_url("https://h?u=/x"), Some(("h", "", "?u=/x")));
        assert_eq!(split_url("/p/X/"), None);
    }

    #[test]
    fn entries_expire_an_hour_before_the_media_link() {
        let mut post = Post {
            username: "a".into(),
            caption: String::new(),
            media_url: "https://i/1.mp4?x=1&oe=6000&y=2".into(),
            image_url: None,
            is_video: true,
            video_withheld: false,
            width: None,
            height: None,
        };
        assert_eq!(entry_expiry(Some(&post), 0), 0x6000 - HOUR);
        post.video_withheld = true;
        assert_eq!(entry_expiry(Some(&post), 0), HOUR);
        post.video_withheld = false;
        post.media_url = "https://i/1.mp4".into();
        assert_eq!(entry_expiry(Some(&post), 100), 100 + HOUR);
        assert_eq!(entry_expiry(None, 100), 100 + HOUR);
    }
}
