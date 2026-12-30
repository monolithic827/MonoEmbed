//! The HTML page that chat apps read and people are redirected from.

use crate::extract::Post;

const MAX_DESCRIPTION: usize = 250;

/// Without a post, shows the reason why.
pub fn page(code: &str, origin: &str, post: std::result::Result<&Post, &str>) -> String {
    let link = format!("https://www.instagram.com/p/{code}/");
    let mut tags = String::new();
    let mut meta = |attr: &str, key: &str, value: &str| {
        tags += &format!("<meta {attr}=\"{key}\" content=\"{}\">", escape(value));
    };
    meta("property", "og:site_name", "MonoEmbed");
    meta("property", "og:url", &link);
    match post {
        Err(reason) => {
            meta("property", "og:title", "No preview available");
            meta("property", "og:description", reason);
        }
        Ok(post) => {
            let media = format!("{origin}/media/{code}");
            let title = format!("@{}", post.username);
            meta("name", "theme-color", "#CE0071");
            meta("property", "og:title", &title);
            meta("name", "twitter:title", &title);
            let mut description = shorten(&post.caption);
            if post.video_withheld {
                description = format!("▶ Open on Instagram to watch this video\n\n{description}");
            }
            meta("property", "og:description", description.trim_end());
            if post.is_video {
                let width = post.width.unwrap_or(0).to_string();
                let height = post.height.unwrap_or(0).to_string();
                meta("name", "twitter:card", "player");
                meta("name", "twitter:player:width", &width);
                meta("name", "twitter:player:height", &height);
                meta("name", "twitter:player:stream", &media);
                meta("name", "twitter:player:stream:content_type", "video/mp4");
                meta("property", "og:video", &media);
                meta("property", "og:video:secure_url", &media);
                meta("property", "og:video:type", "video/mp4");
                meta("property", "og:video:width", &width);
                meta("property", "og:video:height", &height);
            } else {
                meta("name", "twitter:card", "summary_large_image");
                meta("name", "twitter:image", &media);
                meta("property", "og:image", &media);
            }
        }
    }
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>MonoEmbed</title>{tags}\
        <meta http-equiv=\"refresh\" content=\"0; url={link}\"></head>\
        <body><a href=\"{link}\">Open on Instagram</a></body></html>"
    )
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

    #[test]
    fn instagram_text_cannot_break_out_of_a_tag() {
        let post = Post {
            username: "a".into(),
            caption: "\"><script>x</script>".into(),
            media_url: "m".into(),
            is_video: false,
            video_withheld: true,
            width: None,
            height: None,
        };
        let html = page("X", "https://e", Ok(&post));
        assert!(html.contains("&quot;&gt;&lt;script&gt;"));
        assert!(!html.contains("<script"));
        assert!(html.contains("og:image\" content=\"https://e/media/X\""));
        assert!(html.contains("▶ Open on Instagram"));

        let html = page("X", "https://e", Err("gone"));
        assert!(html.contains("og:description\" content=\"gone\""));
        assert!(!html.contains("og:image"));
    }

    #[test]
    fn long_captions_are_cut_on_a_character_boundary() {
        assert_eq!(shorten(&"é".repeat(300)), "é".repeat(250) + "...");
        assert_eq!(shorten("short"), "short");
    }
}
