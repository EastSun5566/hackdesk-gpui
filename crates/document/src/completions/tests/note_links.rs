// Ported from HackDesk's `hackmd-completions/note-links.test.ts`.

use super::*;

fn host() -> TestHost {
    let mut host = TestHost { tags: vec![], ..TestHost::default() };
    host.candidates.push(NoteCandidate {
        title: "Gamma".into(),
        detail: "gamma.md".into(),
        link: "./gamma.md".into(),
        embed_ref: None,
    });
    host
}

// note-links.test.ts: "note link completions > searches notes after `[text](` by what is typed, or by the link text, and closes the link"
#[test]
fn searches_notes_after_a_link_opener_and_closes_the_link() {
    let mut doc = setup("See [gam](", None);
    assert_eq!(labels(&doc, &host()), ["Gamma"]);
    choose(&mut doc, "Gamma", &host());
    assert_eq!(show(&doc), "See [gam](./gamma.md)|");

    let mut typed = setup("See [x](bet)", Some("See [x](bet".len()));
    assert_eq!(labels(&typed, &host()), ["Beta plan"]);
    choose(&mut typed, "Beta plan", &host());
    assert_eq!(typed.text, "See [x](https://hackmd.io/@me/beta)");
}

// note-links.test.ts: "note link completions > stays out of images, web addresses, and code"
#[test]
fn stays_out_of_images_web_addresses_and_code() {
    for text in ["![gam](", "[gam](https:", "```\n[gam]("] {
        assert!(labels(&setup(text, None), &host()).is_empty(), "{text}");
    }
}

// note-links.test.ts: "note link completions > lists embeddable notes after `{%hackmd ` and closes the tag"
#[test]
fn lists_embeddable_notes_and_closes_the_tag() {
    let mut doc = setup("{%hackmd ", None);
    assert_eq!(labels(&doc, &host()), ["Beta plan"]);
    choose(&mut doc, "Beta plan", &host());
    assert_eq!(doc.text, "{%hackmd @me/beta %}");
}

// note-links.test.ts: "note link completions > offers URL, Reference, and Preview right after a URL is pasted"
#[test]
fn offers_url_reference_and_preview_for_a_pasted_url() {
    let url = Paste::url_in(" https://hackmd.io/@me/beta\n").unwrap();
    let mut doc = setup(&format!("Read {url}"), None);
    let paste = Paste { url: url.into(), range: 5..doc.text.len() };
    let found = paste_formats(&doc.text, &paste, Some("Beta [plan]")).unwrap();
    let options = found.matching(&doc.text, doc.cursor());
    let labels: Vec<_> = options.iter().map(|s| s.completion.label.as_str()).collect();
    assert_eq!(labels, ["URL", "Reference", "Preview"]);
    assert_eq!(options[1].completion.detail, "[Beta [plan]](…)");
    apply(&mut doc, &options[1], &host());
    assert_eq!(show(&doc), r"Read [Beta \[plan\]](https://hackmd.io/@me/beta)|");
    // Not a single web address, or no longer where it was pasted.
    assert_eq!(Paste::url_in("see https://a.io"), None);
    assert!(paste_formats("Read", &paste, None).is_none());
}

// Added in the port: a scheme means a web address, even when a note's title has the same text.
#[test]
fn treats_a_scheme_as_a_web_address() {
    let mut host = host();
    host.candidates[0].title = "mailto: list".into();
    assert!(labels(&setup("[x](mailto:", None), &host).is_empty());
}
