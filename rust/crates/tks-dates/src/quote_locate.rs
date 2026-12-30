//! Where a quote sits in a text (debt-pass3 Q1-4, debt-pass4 A-2): one needle builder and one locator, [`locate`], with the
//! policy each caller had kept explicit (debt5 D5-1). It lives here, beside [`crate::correspondence`] (the blocks
//! [`Policy::InBlock`] reads), so that every crate that places a quote can reach it: tks-asks (re-exported as `tks_asks::locate`)
//! and tks-recall (debt-pass5 LC-1, debt7 D8F-9). The module is `quote_locate` because [`crate::locate`] is the date anchor locator.
//!
//! A quote is looked for by its NEEDLE: the first [`NEEDLE_CHARS`] characters of the quote stripped like [`strip`]
//! ([`Form::Stripped`]), or, for one caller, with every whitespace run joined by one space ([`Form::Spaced`]), or, for one caller, the
//! whole quote with its outer whitespace trimmed ([`Form::Trimmed`], not cut). An empty needle is never looked for. The [`Policy`]
//! says which occurrence counts:
//!
//! | caller | form | policy | why |
//! |---|---|---|---|
//! | `addressee::context_of` | stripped | [`Policy::BodyFirst`], then the block at it | the reference's `_context_lookup` |
//! | `direct::direct_to_reader` | stripped | [`Policy::InBlock`] | a chat document's `Subject:` repeats its first message |
//! | `direct::said_by_reader_in_block` | stripped | [`Policy::InBlock`] | as above (A6b-3) |
//! | `direct::handoff_to_reader` | stripped | [`Policy::InBlock`] | as above (the proposal's own text) |
//! | `evidence::message_holding` | stripped | [`Policy::BodyFirst`] in each message, raw or stripped text | AK-3 (AW-1 raw; A6b-4, XD-1 stripped) |
//! | `evidence` `join_pairs` (list steps) | stripped | [`Policy::BodyFirst`] in each message text | a row of one list of one message |
//! | `Addressees::unrowed_question` | spaced, at least 8 characters | [`Policy::BodyFirst`] in the flattened message | a record already holds the question |
//! | `Addressees::closure` (RAS-1) | stripped | [`Policy::BodyFirst`], then [`Policy::AfterHeader`] when the first place is in no message | RAS-1's body-first place (AK-5); a quote of a chat's first message, which the `Subject:` repeats, is read in that message (RX-4, with RAS-1's reaction guard) |
//! | `Addressees::said_by_reader` | stripped | [`Policy::AfterHeader`] | AK-5 (Q1-17) |
//! | `Addressees::message_ts` | stripped | [`Policy::AfterHeader`] | AK-5 (Q1-17) |
//! | tks-recall `xlink::by_automation` (XP-1) | trimmed (whole, as written, case-sensitive), at least 12 characters; else the caller's own `line_form` of quote and line, at least 3 words, through [`locate_needle`] | [`Policy::BodyFirst`] in each line of the document | which LINE holds the quote (an automation's or a person's), not which message: a 40-character prefix can sit in both kinds of line, and a quote across two lines is in none (kept as a person's) |
//!
//! The policies differ on purpose; changing one caller's form or policy is a behaviour change.

use crate::correspondence::{Block, block_at};
use crate::items::py::strip;

/// How many characters of a quote are looked for.
pub const NEEDLE_CHARS: usize = 40;

/// How a quote becomes its needle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// [`strip`]ped, then its first [`NEEDLE_CHARS`] characters
    Stripped,
    /// every whitespace run joined by one space (leading and trailing runs dropped), then its first [`NEEDLE_CHARS`] characters
    Spaced,
    /// the whole quote with its leading and trailing whitespace trimmed (`str::trim`), not cut (XP-1's quote as written)
    Trimmed,
}

/// Which occurrence of the needle counts.
#[derive(Debug, Clone, Copy)]
pub enum Policy<'b> {
    /// the first occurrence in the whole text
    BodyFirst,
    /// the first occurrence at or after the end of the header lines (up to the first blank line; a text without one has no header).
    /// AK-5 (Q1-17): a chat document's `Subject:` repeats the start of its first message, so a quote of that message was placed in the
    /// header, outside every message (no timestamp and no author); a ticket's description (after the header, no message) is placed
    /// there as before.
    AfterHeader,
    /// the first occurrence that lies inside one of these correspondence blocks (its start, in characters, inside the block)
    InBlock(&'b [Block]),
}

/// Where the needle was found: its byte offset, and for [`Policy::InBlock`] its block.
#[derive(Debug, Clone, Copy)]
pub struct Place<'b> {
    /// byte offset of the needle in the text
    pub byte: usize,
    chars: Option<usize>,
    /// the block that holds it ([`Policy::InBlock`] only)
    pub block: Option<&'b Block>,
}

impl Place<'_> {
    /// The needle's offset in characters (code points) of `body`, the text it was found in.
    #[must_use]
    pub fn at(&self, body: &str) -> usize {
        self.chars.unwrap_or_else(|| body[..self.byte].chars().count())
    }
}

/// The needle of `quote` in `form`: its first [`NEEDLE_CHARS`] characters (empty for a quote with no text).
#[must_use]
pub fn needle(quote: &str, form: Form) -> String {
    match form {
        Form::Stripped => strip(quote).chars().take(NEEDLE_CHARS).collect(),
        Form::Spaced => quote
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(NEEDLE_CHARS)
            .collect(),
        Form::Trimmed => quote.trim().to_string(),
    }
}

/// Where the stripped needle of `quote` sits in `body` under `policy`; `None` for an empty needle or none found.
#[must_use]
pub fn locate<'b>(body: &str, quote: &str, policy: Policy<'b>) -> Option<Place<'b>> {
    locate_needle(body, &needle(quote, Form::Stripped), policy)
}

/// [`locate`] for a needle already built (a caller that looks for one quote in many texts builds it once).
#[must_use]
pub fn locate_needle<'b>(body: &str, needle: &str, policy: Policy<'b>) -> Option<Place<'b>> {
    if needle.is_empty() {
        return None;
    }
    match policy {
        Policy::BodyFirst => body.find(needle).map(|byte| Place {
            byte,
            chars: None,
            block: None,
        }),
        Policy::AfterHeader => {
            let head_end = body.find("\n\n").unwrap_or(0);
            body.match_indices(needle)
                .map(|(i, _)| i)
                .find(|&i| i >= head_end)
                .map(|byte| Place {
                    byte,
                    chars: None,
                    block: None,
                })
        }
        Policy::InBlock(blocks) => body.match_indices(needle).find_map(|(byte, _)| {
            let at = body[..byte].chars().count();
            block_at(blocks, at, None).map(|b| Place {
                byte,
                chars: Some(at),
                block: Some(b),
            })
        }),
    }
}

/// Does `text` hold `needle`, a needle already built (anywhere, [`Policy::BodyFirst`])? `false` for an empty needle.
#[must_use]
pub fn holds_needle(text: &str, needle: &str) -> bool {
    locate_needle(text, needle, Policy::BodyFirst).is_some()
}

/// Does `text` hold the stripped needle of `quote` (anywhere)? `false` for an empty needle.
#[must_use]
pub fn holds(text: &str, quote: &str) -> bool {
    locate(text, quote, Policy::BodyFirst).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needle_forms_and_policies() {
        let q = "  Please   send\tthe   deck by Friday, and also the notes from the review meeting  ";
        assert_eq!(needle(q, Form::Stripped).chars().count(), NEEDLE_CHARS);
        assert!(needle(q, Form::Stripped).starts_with("Please   send"));
        assert_eq!(
            needle(q, Form::Spaced),
            "Please send the deck by Friday, and also"
        );
        assert_eq!(needle("   ", Form::Stripped), "");
        assert!(locate("anything", "  ", Policy::BodyFirst).is_none());
        let body = "Subject: ship it\n\nship it today";
        assert_eq!(
            locate(body, "ship it", Policy::BodyFirst).map(|p| p.byte),
            Some(9)
        );
        assert_eq!(
            locate(body, "ship it", Policy::AfterHeader).map(|p| p.byte),
            Some(18)
        );
        let p = locate("é ship", "ship", Policy::BodyFirst).unwrap();
        assert_eq!((p.byte, p.at("é ship")), (3, 2));
        assert!(holds("xx ship yy", "ship") && !holds("xx", "ship"));
        let long = "  The Halden nightly export to the Quarn ledger finished at 02:10 and wrote 4,120 rows\t";
        assert_eq!(needle(long, Form::Trimmed), long.trim());
        assert!(needle(long, Form::Trimmed).chars().count() > NEEDLE_CHARS);
        assert_eq!(needle(" \n ", Form::Trimmed), "");
        assert!(holds_needle(
            &format!("bot: {}", long.trim()),
            &needle(long, Form::Trimmed)
        ));
        assert!(!holds_needle(
            "bot: the halden nightly export",
            "The Halden nightly export"
        ));
        assert!(!holds_needle("anything", ""));
    }
}
