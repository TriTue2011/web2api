//! Python 3.13: UCD15.1 = UCD15.0 + 627 printable mới; xem research/loi-openai-unicode.md.
use unicode_general_category::{GeneralCategory as G, get_general_category};
pub const UNICODE_VERSION: &str = "15.1.0";
pub fn printable(n: u32) -> bool {
    n == 32
        || matches!(n, 0x2FFC..=0x2FFF | 0x31EF | 0x2EBF0..=0x2EE5D)
        || char::from_u32(n).is_some_and(|c| {
            !matches!(
                get_general_category(c),
                G::Control
                    | G::Format
                    | G::Surrogate
                    | G::PrivateUse
                    | G::Unassigned
                    | G::LineSeparator
                    | G::ParagraphSeparator
                    | G::SpaceSeparator
            )
        })
}
