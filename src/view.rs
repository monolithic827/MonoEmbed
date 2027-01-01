//! The HTML page that chat apps read and people are redirected from.

use crate::extract::Post;
use serde_json::json;

const COLOR: u32 = 0xCE0071;
const MAX_DESCRIPTION: usize = 250;

/// Without a post, shows the reason why.
pub fn page(code: &str, origin: &str, post: std::result::Result<&Post, &str>) -> String {
    let link = format!("https://www.instagram.com/p/{code}/");
    let mut tags = String::new();
    let mut meta = |attr: &str, key: &str, value: &str| {
        tags += &format!("<meta {attr}=\"{key}\" content=\"{}\">", escape(value));
    };
    let (title, description) = match post {
        Err(reason) => ("No preview available".to_owned(), reason.to_owned()),
        Ok(post) => {
            let mut description = shorten(&post.caption);
            if post.video_withheld {
                description = format!("▶ Open on Instagram to watch this video\n\n{description}");
            }
            (format!("@{}", post.username), description)
        }
    };
    let description = description.trim_end();
    meta("property", "og:site_name", "MonoEmbed");
    meta("property", "og:url", &link);
    meta("name", "theme-color", &format!("#{COLOR:06X}"));
    meta("property", "og:title", &title);
    meta("property", "og:description", description);
    if let Ok(post) = post {
        let media = format!("{origin}/media/{code}");
        // Videos cached before stills were kept have none.
        if !post.is_video || post.image_url.is_some() {
            meta("property", "og:image", &format!("{origin}/image/{code}"));
        }
        if post.is_video {
            meta("name", "twitter:card", "player");
            meta("name", "twitter:player:stream", &media);
            meta("name", "twitter:player:stream:content_type", "video/mp4");
            meta("property", "og:video", &media);
            meta("property", "og:video:secure_url", &media);
            meta("property", "og:video:type", "video/mp4");
            if let (Some(width), Some(height)) = (post.width, post.height) {
                for (side, size) in [("width", width), ("height", height)] {
                    let size = size.to_string();
                    meta("name", &format!("twitter:player:{side}"), &size);
                    meta("property", &format!("og:video:{side}"), &size);
                }
            }
        } else {
            meta("name", "twitter:card", "summary_large_image");
        }
        tags += &discord_embed(&title, &link, description, &media);
    }
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>MonoEmbed</title>{tags}\
        <meta http-equiv=\"refresh\" content=\"0; url={link}\"></head>\
        <body><a href=\"{link}\">Open on Instagram</a></body></html>"
    )
}

/// Discord's own layout format. With only the tags, it hides the description of videos.
/// <https://docs.discord.com/developers/link-previews/component-embeds>
fn discord_embed(title: &str, link: &str, description: &str, media: &str) -> String {
    const CONTAINER: u8 = 17;
    const TEXT: u8 = 10;
    const GALLERY: u8 = 12;
    let (title, description) = (escape_markdown(title), escape_markdown(description));
    let text = format!("**[{title}]({link})**\n{description}");
    let embed = json!({ "component": {
        "type": CONTAINER,
        "accent_color": COLOR,
        "components": [
            { "type": TEXT, "content": text.trim_end() },
            { "type": GALLERY, "items": [{ "media": { "url": media } }] },
        ],
    }});
    // Instagram's text must not be able to close the script.
    let embed = embed.to_string().replace('<', "\\u003c");
    format!("<script id=\"discord:component-embed\" type=\"application/json\">{embed}</script>")
}

fn escape_markdown(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if "\\*_~`|[]<>#".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn shorten(text: &str) -> String {
    match text.char_indices().nth(MAX_DESCRIPTION) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(caption: &str, is_video: bool) -> Post {
        Post {
            username: "a_b".into(),
            caption: caption.into(),
            media_url: "m".into(),
            image_url: is_video.then(|| "i".into()),
            is_video,
            video_withheld: false,
            width: None,
            height: None,
        }
    }

    fn embed(html: &str) -> serde_json::Value {
        let json = html.split_once("type=\"application/json\">").unwrap().1;
        serde_json::from_str(json.split_once("</script>").unwrap().0).unwrap()
    }

    #[test]
    fn instagram_text_cannot_break_out_of_a_tag() {
        let mut post = post("\"></script><script>x</script>", false);
        post.video_withheld = true;
        let html = page("X", "https://e", Ok(&post));
        assert!(html.contains("&quot;&gt;&lt;/script&gt;"));
        assert_eq!(html.matches("<script").count(), 1);
        assert_eq!(html.matches("</script").count(), 1);
        assert!(html.contains("▶ Open on Instagram"));

        let html = page("X", "https://e", Err("gone"));
        assert!(html.contains("og:description\" content=\"gone\""));
        assert!(!html.contains("og:image"));
    }

    #[test]
    fn photos_and_videos_look_the_same() {
        let photo = page("X", "https://e", Ok(&post("# *hi*", false)));
        let video = page("X", "https://e", Ok(&post("# *hi*", true)));
        for html in [&photo, &video] {
            assert!(html.contains("og:description\" content=\"# *hi*\""));
            assert!(html.contains("og:image\" content=\"https://e/image/X\""));
        }
        assert!(video.contains("og:video\" content=\"https://e/media/X\""));
        assert!(!video.contains("og:video:width"));
        assert_eq!(embed(&photo), embed(&video));
        assert_eq!(
            embed(&video)["component"]["components"][0]["content"],
            "**[@a\\_b](https://www.instagram.com/p/X/)**\n\\# \\*hi\\*"
        );
    }

    /// Discord ignores embeds over 3000 bytes.
    #[test]
    fn the_longest_embed_fits_discords_limit() {
        for c in ["<", "😀", "\\", "\n"] {
            let description = shorten(&c.repeat(300));
            let embed = discord_embed(&"_".repeat(31), &"l".repeat(100), &description, "m");
            assert!(embed.len() < 3000, "{c:?}: {}", embed.len());
        }
    }

    #[test]
    fn long_captions_are_cut_on_a_character_boundary() {
        assert_eq!(shorten(&"é".repeat(300)), "é".repeat(250) + "...");
        assert_eq!(shorten("short"), "short");
    }
}
