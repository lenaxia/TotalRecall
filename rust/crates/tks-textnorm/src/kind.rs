//! The one source-kind test (moved from tks-sources to tks-textnorm, sources-prune SP-1: it needs casefold, and tks-textnorm depends on tks-core) (WP3-5; debt REVIEW item 15): what kind of document a `Source:` type names. tks-asks (mail and ticket
//! addressee rules, chat and meeting windows), tks-owner-rule (`stated_by` from a mail's `From:`) and tks-recall (the kind a question
//! asks for) read it here instead of keeping their own lists.

/// The kind of document a `Source:` type names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceKind {
    Mail,
    Ticket,
    Chat,
    Meeting,
    Design,
}

/// `Source:` types of a mail (`addressee.MAIL_SOURCES` of the reference).
pub const MAIL_SOURCES: [&str; 5] = ["email", "mail", "e-mail", "outlook", "message"];
/// `Source:` types of a ticket (`addressee.TICKET_SOURCES`); the site profile (`ticket_sources`) adds the organisation's own.
pub const TICKET_SOURCES: [&str; 4] = ["ticket", "issue", "case", "bug"];

fn is_ticket_source(s: &str) -> bool {
    TICKET_SOURCES.contains(&s) || tks_site::site().ticket_sources.iter().any(|t| t == s)
}
/// `Source:` types of a chat (one document per channel and day).
pub const CHAT_SOURCES: [&str; 6] = ["slack", "chat", "im", "teams", "mattermost", "discord"];

impl SourceKind {
    /// Every kind, in a fixed order.
    pub const ALL: [Self; 5] = [Self::Mail, Self::Ticket, Self::Chat, Self::Meeting, Self::Design];

    /// The kind's name (`mail`, `ticket`, `chat`, `meeting`, `design`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Ticket => "ticket",
            Self::Chat => "chat",
            Self::Meeting => "meeting",
            Self::Design => "design",
        }
    }
}

/// The kind a `Source:` type names: an exact (case-folded, trimmed) mail, ticket or chat type, else a type that contains `meeting`
/// (`meeting-summary`, `meeting notes`) or `design`; `None` for anything else.
#[must_use]
pub fn source_kind(source_type: Option<&str>) -> Option<SourceKind> {
    let s = crate::casefold(source_type?.trim_matches(crate::is_py_space));
    if MAIL_SOURCES.contains(&s.as_str()) {
        Some(SourceKind::Mail)
    } else if is_ticket_source(&s) {
        Some(SourceKind::Ticket)
    } else if CHAT_SOURCES.contains(&s.as_str()) {
        Some(SourceKind::Chat)
    } else if s.contains("meeting") {
        Some(SourceKind::Meeting)
    } else if s.contains("design") {
        Some(SourceKind::Design)
    } else {
        None
    }
}

/// T-11 (rows-a4): the kind a filter value names: a kind's name (`ticket`), its plural (`tickets`), or an exact mail, ticket or chat
/// `Source:` type (`slack`, `email`, `bug`); `None` for anything else, a document fidelity (`RAW_TRANSCRIPT`, `DESIGN_DOC`) included,
/// so a fidelity filter keeps meaning the manifest type.
#[must_use]
pub fn named_kind(value: &str) -> Option<SourceKind> {
    let v = crate::casefold(value.trim_matches(crate::is_py_space));
    let one = v.strip_suffix('s').filter(|x| !x.is_empty()).unwrap_or(&v);
    SourceKind::ALL
        .into_iter()
        .find(|k| k.name() == v || k.name() == one)
        .or_else(|| {
            if MAIL_SOURCES.contains(&v.as_str()) {
                Some(SourceKind::Mail)
            } else if is_ticket_source(&v) {
                Some(SourceKind::Ticket)
            } else if CHAT_SOURCES.contains(&v.as_str()) {
                Some(SourceKind::Chat)
            } else {
                None
            }
        })
}

/// The kind of a document: its `Source:` type when that names one, else its manifest type (`EMAIL`, `TICKET`, `SLACK`, `STT_SUMMARY`
/// / `MEETING_*`, `DESIGN_DOC`).
#[must_use]
pub fn doc_kind(source_type: Option<&str>, doc_type: Option<&str>) -> Option<SourceKind> {
    source_kind(source_type).or_else(|| {
        let t = crate::casefold(doc_type?);
        if t.contains("email") || t.contains("mail") {
            Some(SourceKind::Mail)
        } else if t.contains("ticket") {
            Some(SourceKind::Ticket)
        } else if t.contains("slack") || t.contains("chat") {
            Some(SourceKind::Chat)
        } else if t.contains("meeting") || t.starts_with("stt") {
            Some(SourceKind::Meeting)
        } else if t.contains("design") {
            Some(SourceKind::Design)
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests_named {
    use super::{SourceKind, named_kind};

    /// T-11 `class_a_kind_filter_names_a_kind_of_document`: `documents.list kind=` takes a kind's name, its plural and the exact
    /// `Source:` types (any case, padded); near misses: a document fidelity, an empty value and unknown words name no kind.
    #[test]
    fn class_a_kind_filter_names_a_kind_of_document() {
        for (v, k) in [
            ("ticket", SourceKind::Ticket),
            ("Tickets", SourceKind::Ticket),
            (" bug ", SourceKind::Ticket),
            ("bug", SourceKind::Ticket),
            ("mail", SourceKind::Mail),
            ("EMAIL", SourceKind::Mail),
            ("outlook", SourceKind::Mail),
            ("chat", SourceKind::Chat),
            ("slack", SourceKind::Chat),
            ("chats", SourceKind::Chat),
            ("meeting", SourceKind::Meeting),
            ("meetings", SourceKind::Meeting),
            ("design", SourceKind::Design),
        ] {
            assert_eq!(named_kind(v), Some(k), "{v}");
        }
        for v in [
            "RAW_TRANSCRIPT",
            "STT_SUMMARY",
            "DESIGN_DOC",
            "",
            "s",
            "notes",
            "tixety",
        ] {
            assert_eq!(named_kind(v), None, "{v}");
        }
    }
}
