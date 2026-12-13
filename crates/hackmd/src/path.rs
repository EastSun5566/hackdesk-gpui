//! The path of a note on hackmd.io, for opening it in the browser.

use crate::model::{Note, PublishType};

/// The path, query and fragment of a publish link, if it points at hackmd.io.
pub fn path_from_publish_link(publish_link: &str) -> Option<String> {
    let url = url::Url::parse(publish_link).ok()?;
    if url.scheme() != "https" || url.host_str() != Some("hackmd.io") || url.port().is_some() {
        return None;
    }
    let mut path = url.path().to_owned();
    if let Some(query) = url.query().filter(|q| !q.is_empty()) {
        path.push('?');
        path.push_str(query);
    }
    if let Some(fragment) = url.fragment().filter(|f| !f.is_empty()) {
        path.push('#');
        path.push_str(fragment);
    }
    Some(path)
}

/// The note's path on hackmd.io; with `edit`, the path of its editor.
pub fn note_path(note: &Note, edit: bool) -> String {
    if note.team_path.is_some()
        && let Some(path) = path_from_publish_link(&note.publish_link)
    {
        return if edit { format!("{}/edit", path.strip_suffix("/edit").unwrap_or(&path)) } else { path };
    }
    if let Some(owner) = note.user_path.as_deref().or(note.team_path.as_deref()).filter(|o| !o.is_empty()) {
        let name = note.permalink.as_deref().filter(|p| !p.is_empty()).unwrap_or(&note.short_id);
        let path = format!("/@{owner}/{name}");
        return if edit { format!("{path}/edit") } else { path };
    }
    let mode = match note.publish_type {
        _ if edit => "",
        PublishType::Edit => "",
        PublishType::View => "s",
        PublishType::Slide => "p",
        PublishType::Book => "c",
    };
    if mode.is_empty() { format!("/{}", note.short_id) } else { format!("/{mode}/{}", note.short_id) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team_note(publish_link: &str) -> Note {
        Note {
            publish_type: PublishType::View,
            short_id: "short-id".into(),
            team_path: Some("engineering".into()),
            permalink: Some("roadmap".into()),
            publish_link: publish_link.into(),
            ..Note::default()
        }
    }

    // hackmd-path.test.ts: "uses a verified HackMD publish link for team notes"
    #[test]
    fn team_notes_use_their_hackmd_publish_link() {
        let note = team_note("https://hackmd.io/@engineering/roadmap?both#intro");
        assert_eq!(note_path(&note, false), "/@engineering/roadmap?both#intro");
    }

    // hackmd-path.test.ts: "forces edit mode from publish links without duplicating edit suffixes"
    #[test]
    fn edit_paths_add_one_edit_suffix() {
        let note = team_note("https://hackmd.io/@engineering/roadmap/edit");
        assert_eq!(note_path(&note, true), "/@engineering/roadmap/edit");
    }

    // hackmd-path.test.ts: "rejects non-HackMD publish links"
    #[test]
    fn links_outside_hackmd_are_ignored() {
        assert_eq!(path_from_publish_link("https://example.com/@engineering/roadmap"), None);
        assert_eq!(path_from_publish_link("http://hackmd.io/x"), None);
        assert_eq!(path_from_publish_link("not a url"), None);
    }

    #[test]
    fn notes_without_an_owner_use_their_publish_mode() {
        let note = |publish_type| Note { publish_type, short_id: "abc".into(), ..Note::default() };
        assert_eq!(note_path(&note(PublishType::Slide), false), "/p/abc");
        assert_eq!(note_path(&note(PublishType::Slide), true), "/abc");
        let mine = Note { user_path: Some("me".into()), ..note(PublishType::View) };
        assert_eq!(note_path(&mine, true), "/@me/abc/edit");
    }
}
