//! Ported from HackDesk's `src/lib/note-links.test.ts`.

use super::*;

fn short(id: &str) -> Option<HackmdNoteRef> {
    Some(HackmdNoteRef::Short { id: id.into() })
}

fn named(owner: &str, slug: &str) -> Option<HackmdNoteRef> {
    Some(HackmdNoteRef::Named { owner: owner.into(), slug: slug.into() })
}

fn names<'a>(permalink: Option<&'a str>) -> HackmdNoteNames<'a> {
    HackmdNoteNames { id: "long-id", short_id: "abc", permalink, user_path: Some("me"), team_path: None }
}

// note-links.test.ts: "reads note URLs in their usual forms"
#[test]
fn note_urls_are_read_in_their_usual_forms() {
    assert_eq!(parse_hackmd_url("https://hackmd.io/v8J7IYxzTxeLW-IKkpN8HQ"), short("v8J7IYxzTxeLW-IKkpN8HQ"));
    assert_eq!(
        parse_hackmd_url("https://hackmd.io/v8J7IYxzTxeLW-IKkpN8HQ/edit?both#top"),
        short("v8J7IYxzTxeLW-IKkpN8HQ")
    );
    assert_eq!(parse_hackmd_url("https://hackmd.io/s/abc123"), short("abc123"));
    assert_eq!(parse_hackmd_url("https://hackmd.io/abc123.md"), short("abc123"));
    assert_eq!(
        parse_hackmd_url("https://hackmd.io/@EastSun5566/purely-human-authored"),
        named("EastSun5566", "purely-human-authored")
    );
    assert_eq!(parse_hackmd_url("https://hackmd.io/%40team/%E7%AD%86%E8%A8%98"), named("team", "筆記"));
    // HackMD pages and other sites are not notes.
    assert_eq!(parse_hackmd_url("https://hackmd.io/settings#api"), None);
    assert_eq!(parse_hackmd_url("https://hackmd.io/@team"), None);
    assert_eq!(parse_hackmd_url("https://example.com/abc123"), None);
    assert_eq!(parse_hackmd_url("javascript:alert(1)"), None);
}

// note-links.test.ts: "reads embeds and previews, tidying pasted paths and URLs"
#[test]
fn embeds_and_previews_are_read_and_tidied() {
    assert_eq!(
        parse_embed_line("{%hackmd @EastSun5566/purely-human-authored %}"),
        Some(EmbedLine::Embed {
            note: named("EastSun5566", "purely-human-authored"),
            raw: "@EastSun5566/purely-human-authored".into(),
        })
    );
    assert_eq!(
        parse_embed_line("{%hackmd ./plan?both %}"),
        Some(EmbedLine::Embed { note: short("plan"), raw: "plan".into() })
    );
    let note_of = |line: &str| match parse_embed_line(line) {
        Some(EmbedLine::Embed { note, .. }) => note,
        other => panic!("not an embed: {other:?}"),
    };
    assert_eq!(note_of("{%hackmd ../../@team/roadmap#goals %}"), named("team", "roadmap"));
    assert_eq!(note_of("{%hackmd https://hackmd.io/@team/roadmap %}"), named("team", "roadmap"));
    // A folder-like path names no note HackDesk can match.
    assert_eq!(
        parse_embed_line("{%hackmd ../notes/plan %}"),
        Some(EmbedLine::Embed { note: None, raw: "notes/plan".into() })
    );
    assert_eq!(
        parse_embed_line("  {%preview https://hackmd.io/v8J7IYxzTxeLW-IKkpN8HQ %}  "),
        Some(EmbedLine::Preview { url: "https://hackmd.io/v8J7IYxzTxeLW-IKkpN8HQ".into() })
    );
    assert_eq!(parse_embed_line("{%preview hackmd.io/no-protocol %}"), None);
    assert_eq!(parse_embed_line("text {%hackmd abc %}"), None);
}

// note-links.test.ts: "lists the keys a link to a note could use"
#[test]
fn a_note_lists_every_key_a_link_could_use() {
    assert_eq!(
        hackmd_note_keys(names(Some("plan"))),
        ["hackmd:short:abc", "hackmd:short:long-id", "hackmd:named:me/plan", "hackmd:named:me/abc"]
    );
    assert_eq!(hackmd_ref_key(&named("Me", "plan").unwrap()), "hackmd:named:me/plan");
}

// note-links.test.ts: "resolves relative Markdown links inside the vault only"
#[test]
fn relative_markdown_links_resolve_inside_the_vault_only() {
    assert_eq!(resolve_local_link("notes/today.md", "plan.md").as_deref(), Some("notes/plan.md"));
    assert_eq!(
        resolve_local_link("notes/today.md", "../archive/Old%20plan.md#goals").as_deref(),
        Some("archive/Old plan.md")
    );
    assert_eq!(resolve_local_link("notes/today.md", "/root.md").as_deref(), Some("root.md"));
    assert_eq!(resolve_local_link("today.md", "../outside.md"), None);
    assert_eq!(resolve_local_link("today.md", "image.png"), None);
    assert_eq!(resolve_local_link("today.md", "https://example.com/a.md"), None);
    assert_eq!(resolve_local_link("today.md", "#section"), None);
}

// note-links.test.ts: "collects links, embeds and previews, but not code or images"
#[test]
fn links_embeds_and_previews_are_collected_but_not_code_or_images() {
    let markdown = [
        r#"See [plan](./plan.md "Plan") and [web](https://hackmd.io/abc123)."#,
        "![diagram](./diagram.md)",
        "Bare https://hackmd.io/@team/roadmap and <https://hackmd.io/s/xyz>.",
        "{%hackmd @me/embedded %}",
        "{%preview https://hackmd.io/previewed %}",
        "`[not](./code.md)`",
        "```",
        "[also not](./fenced.md)",
        "```",
    ]
    .join("\n");
    let mut keys = extract_note_links(&markdown, Some("notes/today.md"));
    keys.sort();
    assert_eq!(
        keys,
        [
            "hackmd:named:me/embedded",
            "hackmd:named:team/roadmap",
            "hackmd:short:abc123",
            "hackmd:short:previewed",
            "hackmd:short:xyz",
            "local:notes/plan.md",
        ]
    );
    // HackMD notes have no vault path, so their relative links point nowhere.
    assert!(extract_note_links("[plan](./plan.md)", None).is_empty());
}

// note-links.test.ts: "writes relative vault links that resolve back to the target"
#[test]
fn relative_vault_links_resolve_back_to_their_target() {
    let cases = [
        ("notes/today.md", "notes/plan.md"),
        ("notes/today.md", "archive/Old plan.md"),
        ("today.md", "notes/deep/a.md"),
        ("notes/deep/a.md", "today.md"),
    ];
    for (from, to) in cases {
        assert_eq!(resolve_local_link(from, &relative_vault_link(from, to)).as_deref(), Some(to));
    }
    assert_eq!(relative_vault_link("notes/today.md", "notes/plan.md"), "./plan.md");
    assert_eq!(relative_vault_link("notes/today.md", "archive/Old plan.md"), "../archive/Old%20plan.md");
}

// note-links.test.ts: "names embeds by permalink when there is one"
#[test]
fn embeds_are_named_by_permalink_when_there_is_one() {
    assert_eq!(hackmd_embed_ref(names(Some("plan"))), "@me/plan");
    assert_eq!(hackmd_embed_ref(names(None)), "abc");
}

#[test]
fn an_image_inside_link_text_still_finds_the_link_after_it() {
    let keys = extract_note_links("![x [y](https://hackmd.io/abc)", None);
    assert_eq!(keys, ["hackmd:short:abc"]);
}
