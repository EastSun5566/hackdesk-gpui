//! Fenced code blocks: the languages fences name and the blocks of a note.

mod fences;
mod languages;
mod languages_table;

pub use fences::{CodeFence, LineNumbers, LineRole, code_fence_lines, code_fences};
pub use languages::{
    FenceInfo, Language, Numbering, fence_label, fence_language, find_language, parse_fence_info,
};

#[cfg(test)]
mod tests;
