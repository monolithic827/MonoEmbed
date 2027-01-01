//! Pulls the post data out of Instagram's pages.

use serde::{Deserialize, Serialize};

/// Only the fields we use; serde skips the rest of the page's JSON without storing it.
#[derive(Deserialize)]
struct Data {
    gql_data: Option<Gql>,
}

#[derive(Deserialize)]
struct Gql {
    shortcode_media: Option<Node>,
    xdt_shortcode_media: Option<Node>,
}

/// A post, a carousel item or a caption, depending on where it appears.
#[derive(Deserialize)]
struct Node {
    owner: Option<Owner>,
    text: Option<String>,
    is_video: Option<bool>,
    video_url: Option<String>,
    display_url: Option<String>,
    dimensions: Option<Dimensions>,
    edge_media_to_caption: Option<Edges>,
    edge_sidecar_to_children: Option<Edges>,
}

#[derive(Deserialize)]
struct Owner {
    username: Option<String>,
}

#[derive(Deserialize)]
struct Dimensions {
    width: Option<u64>,
    height: Option<u64>,
}

#[derive(Deserialize)]
struct Edges {
    edges: Vec<Edge>,
}

#[derive(Deserialize)]
struct Edge {
    node: Node,
}

impl Edges {
    fn first(self) -> Option<Node> {
        self.edges.into_iter().next().map(|e| e.node)
    }
}

/// The post, or a carousel item, in the normal page's JSON.
#[derive(Deserialize)]
struct Media {
    user: Option<Owner>,
    caption: Option<Caption>,
    media_type: Option<u8>,
    video_versions: Option<Vec<Video>>,
    display_uri: Option<String>,
    original_width: Option<u64>,
    original_height: Option<u64>,
    carousel_media: Option<Vec<Media>>,
}

#[derive(Deserialize)]
struct Caption {
    text: Option<String>,
}

#[derive(Deserialize)]
struct Video {
    url: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Post {
    pub username: String,
    pub caption: String,
    pub media_url: String,
    pub image_url: Option<String>,
    pub is_video: bool,
    /// It is a video, but Instagram only gave us its image.
    #[serde(default)]
    pub video_withheld: bool,
    pub width: Option<u64>,
    pub height: Option<u64>,
}

impl Post {
    /// Every parser ends here, so a post looks the same wherever its data came from.
    fn new(
        username: String,
        caption: &str,
        video: Option<String>,
        image: Option<String>,
        should_be_video: bool,
        (width, height): (Option<u64>, Option<u64>),
    ) -> Option<Post> {
        let video = video.filter(|s| !s.is_empty());
        let image = image.filter(|s| !s.is_empty());
        let is_video = video.is_some();
        let (media_url, image_url) = match video {
            Some(video) => (video, image),
            None => (image?, None),
        };
        Some(Post {
            username,
            caption: caption.trim().to_owned(),
            media_url,
            image_url,
            is_video,
            video_withheld: should_be_video && !is_video,
            width,
            height,
        })
    }
}

#[derive(Debug, PartialEq)]
pub enum Page {
    Found(Post),
    /// Instagram answered, but the post is gone or private.
    Removed,
    /// No post data: a login page, an app shell or a block.
    Empty,
}

/// Reads the `/embed/captioned/` page.
pub fn read_embed(html: &str) -> Page {
    // Videos and carousels carry JSON; single photos only have markup.
    if let Some(post) = from_json(html).or_else(|| from_markup(html)) {
        Page::Found(post)
    } else if html.contains("EmbedBrokenMedia") {
        Page::Removed
    } else {
        Page::Empty
    }
}

/// Reads the normal post page, which also works for posts that can't be embedded.
pub fn read_post_page(html: &str) -> Page {
    // The tags have no video, but they are there when Instagram leaves out the JSON.
    if let Some(post) = from_media(html).or_else(|| from_tags(html)) {
        Page::Found(post)
    } else if html.contains(">Instagram</title>") {
        Page::Removed
    } else {
        Page::Empty
    }
}

fn from_media(html: &str) -> Option<Post> {
    const VIDEO: u8 = 2;
    let json = html.split_once("\"if_not_gated_logged_out\":")?.1;
    // Reads one value and ignores the rest of the page after it.
    let mut post = Media::deserialize(&mut serde_json::Deserializer::from_str(json)).ok()?;

    let username = post.user.take()?.username?;
    let caption = post.caption.take().and_then(|c| c.text).unwrap_or_default();
    let first = post
        .carousel_media
        .take()
        .and_then(|m| m.into_iter().next());
    let item = first.unwrap_or(post);
    let video = item.video_versions.and_then(|v| v.into_iter().next());

    Post::new(
        username,
        &caption,
        video.map(|v| v.url),
        item.display_uri,
        item.media_type == Some(VIDEO),
        (item.original_width, item.original_height),
    )
}

fn from_tags(html: &str) -> Option<Post> {
    let tag = |name: &str| {
        let value = html.split_once(&format!("\"{name}\" content=\""))?.1;
        Some(unescape(value.split('"').next()?))
    };
    // "Name (@username) • Instagram reel"
    let title = tag("twitter:title")?;
    let username = title.rsplit_once("(@")?.1.split(')').next()?;
    // "Name on Instagram: "caption""
    let title = tag("og:title").unwrap_or_default();
    let caption = title.split_once(" on Instagram: \"").map_or("", |t| t.1);
    Post::new(
        username.to_owned(),
        caption.strip_suffix('"').unwrap_or(caption),
        None,
        tag("og:image"),
        tag("og:url").is_some_and(|url| url.contains("/reel/")),
        (None, None),
    )
}

fn from_markup(html: &str) -> Option<Post> {
    let after = |marker: &str| html.find(marker).map(|i| &html[i + marker.len()..]);

    let image = after("class=\"EmbeddedMediaImage\"")?.split('>').next()?;
    let src = image.split_once(" src=\"")?.1.split('"').next()?;
    let username = after("class=\"UsernameText\"")?.split_once('>')?.1;
    let username = username.split('<').next()?;
    if username.is_empty() {
        return None;
    }
    let caption = after("class=\"CaptionUsername\"")
        .and_then(|s| s.split_once("</a>"))
        .map_or("", |(_, s)| s.split("<div").next().unwrap_or_default());
    Post::new(
        unescape(username),
        &to_text(caption),
        None,
        Some(unescape(src)),
        false,
        (None, None),
    )
}

fn to_text(html: &str) -> String {
    let mut text = String::new();
    for (i, part) in html.split('<').enumerate() {
        if i == 0 {
            text.push_str(part);
        } else if let Some((tag, rest)) = part.split_once('>') {
            if tag.starts_with("br") {
                text.push('\n');
            }
            text.push_str(rest);
        }
    }
    unescape(text.trim())
}

/// Decodes numeric entities and the few named ones Instagram uses.
fn unescape(html: &str) -> String {
    let mut parts = html.split('&');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let decoded = part.split_once(';').and_then(|(name, rest)| {
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "nbsp" => ' ',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16),
                        None => number.parse(),
                    };
                    char::from_u32(code.ok()?)?
                }
            };
            Some((c, rest))
        });
        match decoded {
            Some((c, rest)) => {
                out.push(c);
                out.push_str(rest);
            }
            None => {
                out.push('&');
                out.push_str(part);
            }
        }
    }
    out
}

/// The JSON sits inside a JS string literal, so it is decoded twice.
fn from_json(html: &str) -> Option<Post> {
    let at = html.find("shortcode_media")?;
    let bytes = html.as_bytes();
    let is_quote = |i: usize| bytes[i] == b'"' && (i == 0 || bytes[i - 1] != b'\\');
    let start = (0..at).rev().find(|&i| is_quote(i))?;
    let end = (at..bytes.len()).find(|&i| is_quote(i))?;

    let inner: String = serde_json::from_str(&html[start..=end]).ok()?;
    let gql = serde_json::from_str::<Data>(&inner).ok()?.gql_data?;
    let mut post = gql.shortcode_media.or(gql.xdt_shortcode_media)?;

    let username = post.owner.take()?.username?;
    let caption = post.edge_media_to_caption.take().and_then(Edges::first);
    let caption = caption.and_then(|c| c.text).unwrap_or_default();
    // shortcut: only the first carousel item is shown, add a collage when people miss the rest
    let first = post.edge_sidecar_to_children.take().and_then(Edges::first);
    let item = first.unwrap_or(post);
    let size = item
        .dimensions
        .map_or((None, None), |d| (d.width, d.height));

    Post::new(
        username,
        &caption,
        item.video_url,
        item.display_url,
        item.is_video == Some(true),
        size,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(json: &str) -> String {
        format!(
            "<script>x({});</script>",
            serde_json::to_string(json).unwrap()
        )
    }

    fn found(html: &str) -> Post {
        match read_embed(html) {
            Page::Found(post) => post,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reads_the_first_item_of_a_carousel() {
        let post = found(&page(
            r#"{"gql_data":{"shortcode_media":{"display_url":"cover","owner":{"username":"a"},
            "edge_media_to_caption":{"edges":[{"node":{"text":"say \"hi\""}}]},
            "edge_sidecar_to_children":{"edges":[
                {"node":{"display_url":"i","video_url":"v","dimensions":{"width":720,"height":1280}}},
                {"node":{"display_url":"j"}}]}}}}"#,
        ));
        assert_eq!((post.media_url.as_str(), post.is_video), ("v", true));
        assert_eq!(post.image_url.as_deref(), Some("i"));
        assert_eq!((post.width, post.height), (Some(720), Some(1280)));
        assert_eq!(post.caption, "say \"hi\"");
    }

    #[test]
    fn a_video_instagram_withholds_becomes_an_image() {
        let post = found(&page(
            r#"{"gql_data":{"shortcode_media":{"display_url":"i","is_video":true,"video_url":null,"owner":{"username":"a"}}}}"#,
        ));
        assert_eq!((post.media_url.as_str(), post.is_video), ("i", false));
        assert!(post.video_withheld);
    }

    #[test]
    fn reads_a_photo_from_the_markup() {
        let post = found(
            r#"<img class="EmbeddedMediaImage" alt="x" src="https://i/1.jpg?a&amp;b"/>
            <span class="UsernameText">nasa</span><div class="Caption"><a class="CaptionUsername" href="/">nasa</a><br/><br/>A &amp; B<br/><a href="/">&#064;moon</a> &bogus; &#x1F600;<div class="CaptionComments">9</div></div>"#,
        );
        assert_eq!(post.media_url, "https://i/1.jpg?a&b");
        assert_eq!(post.username, "nasa");
        assert_eq!(post.caption, "A & B\n@moon &bogus; 😀");
    }

    #[test]
    fn reads_the_video_from_the_normal_page() {
        let post = |media: &str| {
            let html = format!(r#"<script>{{"if_not_gated_logged_out":{media},"x":1}}}}</script>"#);
            from_media(&html).unwrap()
        };
        let video = post(
            r#"{"user":{"username":"a"},"caption":{"text":"hi"},"media_type":2,"display_uri":"i",
            "original_width":720,"original_height":1280,"video_versions":[{"url":"https:\/\/v\u0026b"},{"url":"w"}]}"#,
        );
        assert_eq!(
            (video.media_url.as_str(), video.is_video),
            ("https://v&b", true)
        );
        assert_eq!(video.image_url.as_deref(), Some("i"));
        assert_eq!((video.width, video.height), (Some(720), Some(1280)));
        assert_eq!(
            (video.username.as_str(), video.caption.as_str()),
            ("a", "hi")
        );

        let carousel = post(
            r#"{"user":{"username":"a"},"caption":null,"media_type":8,"display_uri":"cover",
            "carousel_media":[{"media_type":1,"display_uri":"i"},{"media_type":2,"video_versions":[{"url":"v"}]}]}"#,
        );
        assert_eq!(
            (carousel.media_url.as_str(), carousel.is_video),
            ("i", false)
        );
        assert!(!carousel.video_withheld);

        assert_eq!(from_media(r#""if_not_gated_logged_out":null"#), None);
    }

    #[test]
    fn reads_a_post_that_cannot_be_embedded() {
        let html = r#"<title>Instagram</title>
            <meta name="twitter:title" content="N (x) (&#064;a_b) &#x2022; Instagram reel" />
            <meta property="og:title" content="N on Instagram: &quot;say &quot;hi&quot;
bye&quot;" />
            <meta property="og:image" content="https://i/1.jpg?a&amp;b" />
            <meta property="og:url" content="https://www.instagram.com/a_b/reel/X/" />"#;
        let Page::Found(post) = read_post_page(html) else {
            panic!("not found");
        };
        assert_eq!(post.username, "a_b");
        assert_eq!(post.caption, "say \"hi\"\nbye");
        assert_eq!(post.media_url, "https://i/1.jpg?a&b");
        assert!(post.video_withheld && !post.is_video);

        assert_eq!(read_post_page("<title>Instagram</title>"), Page::Removed);
        // A redirect to the login page has no body.
        assert_eq!(read_post_page(""), Page::Empty);
    }

    #[test]
    fn tells_removed_posts_from_missing_data() {
        assert_eq!(
            read_embed(r#"<div class="EmbedBrokenMedia">"#),
            Page::Removed
        );
        assert_eq!(read_embed("<html>login</html>"), Page::Empty);
        assert_eq!(
            read_embed(&page(r#"{"gql_data":{"shortcode_media":null}}"#)),
            Page::Empty
        );
    }
}
