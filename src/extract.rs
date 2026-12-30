//! Pulls the post data out of Instagram's `/embed/captioned/` page.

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

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Post {
    pub username: String,
    pub caption: String,
    pub media_url: String,
    pub is_video: bool,
    pub width: Option<u64>,
    pub height: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub enum Page {
    Found(Post),
    /// Instagram answered, but the post is gone or private.
    Removed,
    /// No post data: a login page, an app shell or a block.
    Empty,
}

pub fn read(html: &str) -> Page {
    // Videos and carousels carry JSON; single photos only have markup.
    if let Some(post) = from_json(html).or_else(|| from_markup(html)) {
        Page::Found(post)
    } else if html.contains("EmbedBrokenMedia") {
        Page::Removed
    } else {
        Page::Empty
    }
}

fn from_markup(html: &str) -> Option<Post> {
    let after = |marker: &str| html.find(marker).map(|i| &html[i + marker.len()..]);

    let image = after("class=\"EmbeddedMediaImage\"")?.split('>').next()?;
    let src = image.split_once(" src=\"")?.1.split('"').next()?;
    let username = after("class=\"UsernameText\"")?.split_once('>')?.1;
    let username = username.split('<').next()?;
    if src.is_empty() || username.is_empty() {
        return None;
    }
    let caption = after("class=\"CaptionUsername\"")
        .and_then(|s| s.split_once("</a>"))
        .map_or("", |(_, s)| s.split("<div").next().unwrap_or_default());
    Some(Post {
        username: unescape(username),
        caption: to_text(caption),
        media_url: unescape(src),
        is_video: false,
        width: None,
        height: None,
    })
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
    let video = item.video_url.filter(|s| !s.is_empty());

    Some(Post {
        username,
        caption: caption.trim().to_owned(),
        is_video: video.is_some(),
        media_url: video.or(item.display_url.filter(|s| !s.is_empty()))?,
        width: item.dimensions.as_ref().and_then(|d| d.width),
        height: item.dimensions.as_ref().and_then(|d| d.height),
    })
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
        match read(html) {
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
        assert_eq!((post.width, post.height), (Some(720), Some(1280)));
        assert_eq!(post.caption, "say \"hi\"");
    }

    #[test]
    fn a_video_instagram_withholds_becomes_an_image() {
        let post = found(&page(
            r#"{"gql_data":{"shortcode_media":{"display_url":"i","video_url":null,"owner":{"username":"a"}}}}"#,
        ));
        assert_eq!((post.media_url.as_str(), post.is_video), ("i", false));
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
    fn tells_removed_posts_from_missing_data() {
        assert_eq!(read(r#"<div class="EmbedBrokenMedia">"#), Page::Removed);
        assert_eq!(read("<html>login</html>"), Page::Empty);
        assert_eq!(
            read(&page(r#"{"gql_data":{"shortcode_media":null}}"#)),
            Page::Empty
        );
    }
}
