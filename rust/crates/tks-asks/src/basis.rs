//! The `basis` of every derived closure and lapse, and the `reason` of every `involves` object, the `my_asks` view writes (D3F-4,
//! debt-pass3 Q1-3). One named constant per string, so a rule and its test name the same value; the strings are the wire values and
//! never change. Grouped by where they are written: `evidence.rs` (`StoreDerive`), `my_asks.rs` (the band chain and the waiting path),
//! `chat.rs` (the lapse window). The provenance snapshot test (`class_asks_provenance_snapshot`) pins where each appears.

// done (`StoreDerive::done`, AC-1a / AC-1b)
/// AC-1a: a later finished record names the ask's identifier.
pub const SHARED_ID: &str = "shared_id";
/// AC-1a: a ticket's finished record says it is closed.
pub const TICKET_CLOSED: &str = "ticket_closed";
/// AC-1b: a later finished record about the same item.
pub const SAME_ITEM: &str = "same_item";
// done later (`StoreDerive::closed_later`, AP-3 / A6b-4)
/// AP-3: the asker withdrew the ask (state `withdrawn`).
pub const WITHDRAWN: &str = "withdrawn";
/// A6b-4: the reader handed it to someone who took it.
pub const HANDED_OFF: &str = "handed_off";
/// D51: the item the ask came from is resolved (its current status, or the reader's own resolving comment).
pub const ITEM_RESOLVED: &str = "item_resolved";
/// AP-3: the ticket's own messages say it is resolved.
pub const TICKET_MESSAGE: &str = "ticket_message";
/// AP-3: the reader contacted the person the ask names.
pub const CONTACTED: &str = "contacted";
/// AP-3: the reader reported the outcome.
pub const OUTCOME_REPORTED: &str = "outcome_reported";
/// AR-3: the reader says it is done in the ask's thread.
pub const READER_SAYS_DONE: &str = "reader_says_done";
/// AC-8: the reader's later message (state `done` or `answered`).
pub const READER_MESSAGE: &str = "reader_message";
// XD-1 / XD-2 (`StoreDerive::cross_doc`, `xd_not_shown`)
/// XD-1: the reader did it, said in another document.
pub const XD_DONE: &str = "xd_done";
/// XD-1: the reader informed the asker in another document.
pub const XD_INFORMED: &str = "xd_informed";
/// XD-1: the reader answered in another document.
pub const XD_ANSWERED: &str = "xd_answered";
/// SX-1: an @-mentioned co-askee did it, said in another document.
pub const XD_DONE_BY_COASKEE: &str = "xd_done_by_coaskee";
/// XD-2: a stored `done` the reader never showed (state `open`).
pub const DONE_NOT_SHOWN: &str = "done_not_shown";
// CP-1 (`StoreDerive::alternative_settled`)
/// CP-1: the alternative ask settles with its message's main ask.
pub const ALTERNATIVE_SETTLED: &str = "alternative_settled";
/// CP-1: the main ask's stored status is `done` (its `main_basis`).
pub const STORED_DONE: &str = "stored_done";
// A9F (a9-fix): follow-through closers
/// A9F-1: the arrival sub-ask's appointment is done.
pub const APPOINTMENT_DONE: &str = "appointment_done";
/// A9F-1: the arrival sub-ask's appointment day has passed.
pub const APPOINTMENT_PAST: &str = "appointment_past";
/// A9F-2: the reader told the time the ask was for.
pub const TOLD_TIME: &str = "told_time";
/// A9F-3: the promised document was sent.
pub const DOC_SENT: &str = "doc_sent";
/// XC-2 (asks-fix-a3): the reader told the person (or everyone) the promise was to inform, in a later message of a conversation with them.
pub const INFORMED: &str = "informed";
/// XC-3 (asks-fix-a3): the promise's counterpart released it in its thread.
pub const RELEASED: &str = "released";
// meetings (AC-8b, AC-1d)
/// AC-8b: the meeting the ask was for was held (state `answered`).
pub const MEETING_HELD: &str = "meeting_held";
/// AC-1d: a meeting the reader attended after the ask (state `partial`).
pub const MEETING: &str = "meeting";
// lapses (AC-6, A6b-2, A6b-6, the waiting path)
/// AC-6: a short-horizon chat promise whose window passed.
pub const SHORT_HORIZON: &str = "short_horizon";
/// A6b-2: the reader's fallback offer whose day passed.
pub const FALLBACK_PAST: &str = "fallback_past";
/// A6b-6: the reader's "working on it" without a later word.
pub const IN_PROGRESS: &str = "in_progress";
/// AW-1: a waiting row whose due passed (band `lapsed`).
pub const WAITING_PAST: &str = "waiting_past";
// the band chain (`apply_derived`, from the RAS-1 thread)
/// AC-1c / A6-7: the reader's answer says the work is finished.
pub const ANSWER_SAYS_DONE: &str = "answer_says_done";
/// A6-4: the reader answered a question asked of them.
pub const ANSWERED_QUESTION: &str = "answered_question";
/// A6b-1: another participant answered the question.
pub const ANSWERED_BY_OTHER: &str = "answered_by_other";
// the waiting path (`StoreDerive::owner_answer`, AW-1 / AR-2)
/// AW-1: the owner says it is done.
pub const OWNER_DONE: &str = "owner_done";
/// AW-1: the owner answered.
pub const OWNER_ANSWERED: &str = "owner_answered";
/// AR-2: the owner is blocked.
pub const OWNER_BLOCKED: &str = "owner_blocked";
/// AR-2: the owner agreed.
pub const OWNER_AGREED: &str = "owner_agreed";
// involves reasons (`StoreDerive::involves`, AP-2, AC-9)
/// AP-2: the message reports what the reader did.
pub const REPORTED: &str = "reported";
/// AC-2: the ask has no owner.
pub const NO_OWNER: &str = "no_owner";
/// AC-7: someone else's suggestion.
pub const SUGGESTION: &str = "suggestion";
/// AC-2: an ask of a whole group.
pub const GROUP: &str = "group";
/// AC-2: the ask is the counterpart's.
pub const COUNTERPART: &str = "counterpart";
/// AC-9: social talk (also the AC-5 `not_an_action` reason it comes from).
pub const SOCIAL: &str = "social";
/// AK-10: a list mail's announcement that only asks to read it or to reach out with questions.
pub const BROADCAST: &str = "broadcast";
/// status-asks SR-1: the reader's own status report, not a promise (`StoreDerive`-free: the band chain's SR-1 step).
pub const STATUS_REPORT: &str = "status_report";
