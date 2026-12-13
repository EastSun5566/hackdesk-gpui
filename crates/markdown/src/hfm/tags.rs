//! HackMD's `[name=…]`, `[time=…]` and `[color=…]` tags.
//!
//! Ported from HackDesk's `hfm-metadata-tags.ts`. On hackmd.io they mean something only inside a
//! list item or a blockquote, anywhere in its text: a name shows with a person icon, a time with
//! a clock, and a colour shows nothing but paints the bar of the blockquote around it. Elsewhere
//! they are text; deciding that needs the Markdown structure, which the editor has.

use super::{captures, code_spans, overlaps, regex};
use fancy_regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagName {
    Name,
    Time,
    Color,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetadataTag {
    pub name: TagName,
    pub value: String,
    pub range: Range<usize>,
}

/// The CSS named colours, which hackmd.io accepts in `[color=]` next to `#rgb` and `#rrggbb`.
const NAMED_COLORS: &str = "aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue
  blueviolet brown burlywood cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue
  darkcyan darkgoldenrod darkgray darkgreen darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred
  darksalmon darkseagreen darkslateblue darkslategray darkturquoise darkviolet deeppink deepskyblue dimgray
  dodgerblue firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow
  honeydew hotpink indianred indigo ivory khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral
  lightcyan lightgoldenrodyellow lightgray lightgreen lightpink lightsalmon lightseagreen lightskyblue
  lightslategray lightsteelblue lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue
  mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise mediumvioletred
  midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid
  palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple
  rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue
  slateblue slategray snow springgreen steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke
  yellow yellowgreen";

fn is_tag_color(value: &str) -> bool {
    let hex = value
        .strip_prefix('#')
        .is_some_and(|h| matches!(h.len(), 3 | 6) && h.chars().all(|c| c.is_ascii_hexdigit()));
    hex || NAMED_COLORS.split_whitespace().any(|name| name.eq_ignore_ascii_case(value))
}

/// The tags on one line of source, outside inline code and not escaped with a backslash.
pub fn find_metadata_tags(text: &str) -> Vec<MetadataTag> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"(?<!\\)\[(name|time|color)=([^\]\n]+)\]"));
    if !text.contains('=') {
        return Vec::new();
    }
    let code = code_spans(text);
    let mut tags = Vec::new();
    for found in captures(&TAG, text) {
        let range = found.get(0).expect("the whole match").range();
        if overlaps(&range, &code) {
            continue;
        }
        let value = &found[2];
        let name = match &found[1] {
            "name" => TagName::Name,
            "time" => TagName::Time,
            _ => TagName::Color,
        };
        let valid = if name == TagName::Color { is_tag_color(value) } else { !value.trim().is_empty() };
        if valid {
            tags.push(MetadataTag { name, value: value.to_owned(), range });
        }
    }
    tags
}
