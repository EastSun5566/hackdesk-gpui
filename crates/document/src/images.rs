//! Markdown for images the editor inserts. Ported from HackDesk's `markdown-image.ts`.

/// `![alt](url)` with the alt text escaped; an empty alt reads "image".
///
/// ```
/// assert_eq!(hackdesk_document::images::format_markdown_image("a]b", "a.png"), "![a\\]b](a.png)");
/// ```
pub fn format_markdown_image(alt: &str, url: &str) -> String {
    let alt = if alt.is_empty() { "image" } else { alt };
    format!("![{}]({url})", alt.replace('\\', "\\\\").replace(']', "\\]"))
}

/// Shown while an image is being inserted.
pub const IMAGE_UPLOAD_PROGRESS_TEXT: &str = "![Inserting image...]()";

/// A unique placeholder, so an upload can finish in its own note after the editor is gone.
pub fn image_upload_placeholder() -> String {
    use std::hash::{BuildHasher, RandomState};
    let id = RandomState::new().hash_one(0u8);
    format!("![Uploading image {:08x}...]()", id as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    // MarkdownEditor.test.tsx: "formats markdown image insertion with escaped alt text"
    #[test]
    fn formats_image_insertion_with_escaped_alt_text() {
        assert_eq!(
            format_markdown_image("selected].png", "attachments/selected.png"),
            r"![selected\].png](attachments/selected.png)"
        );
        assert_eq!(format_markdown_image("", "attachments/image.png"), "![image](attachments/image.png)");
        assert_eq!(format_markdown_image(r"a\b", "x.png"), r"![a\\b](x.png)");
    }

    // Added in the port.
    #[test]
    fn makes_a_different_placeholder_each_time() {
        let (a, b) = (image_upload_placeholder(), image_upload_placeholder());
        assert_ne!(a, b);
        assert!(
            a.starts_with("![Uploading image ")
                && a.ends_with("...]()")
                && a.len() == "![Uploading image 12345678...]()".len()
        );
    }
}
