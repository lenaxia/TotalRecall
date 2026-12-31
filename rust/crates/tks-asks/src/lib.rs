//! Asks addressed to the reader (port of `tks/addressee.py`) and the my-open-asks view (`tks/my_asks.py`). `addressee` and
//! `my_asks` are pure; `view` reads the store (document headers, blocks, `commitments.query`).

/// simp-g-fix G-4: the weekday alternation of A6-4 `TIME_WORDS`, A6b-6 `LATER_TIME` and SR-1 `PROMISE` (`mon`, `tues`, `wednesday`, ...),
/// written once.
macro_rules! weekday {
    () => {
        r"(?:mon|tues?|wed(?:nes)?|thu(?:rs)?|fri|sat(?:ur)?|sun)(?:day)?"
    };
}
/// ask-dates G-11: a month name, whole (`Jan`, `January`, `Sept`, `September`, `May`): a word that only starts like one (`maybe`,
/// `decided`, `marking`, `separate`, `novel`) is no month.
macro_rules! month {
    () => {
        r"(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)"
    };
}
/// simp-g-fix G-1 / ask-dates G-10: a month name and a day (`Jun 4`, `Sept. 3`, `May 5`, `Dec 15`, `Jun 4th`) for A6b-6 `LATER_TIME`
/// and SR-1 `PROMISE`, whose `\b` follows; `Dec 2030` (a year alone) is no day.
macro_rules! month_day {
    () => {
        concat!(month!(), r"\.?\s+\d{1,2}(?:st|nd|rd|th)?")
    };
}

pub mod addressee;
pub mod appointment;
pub mod basis;
pub mod chase;
pub mod chat;
pub mod closure;
pub mod crossdoc;
pub mod direct;
pub mod evidence;
pub mod followthrough;
pub mod handoff;
/// The quote locator lives in tks-dates since debt7 D8F-9 (LC-1: tks-recall places quotes with it too).
pub use tks_dates::quote_locate as locate;
pub mod my_asks;
pub mod objects;
pub mod precision;
pub mod promise;
pub mod py;
pub mod release;
pub mod requester;
pub mod resolved;
pub mod settle;
pub mod sid;
pub mod status;
pub mod view;
pub mod waiting;

pub use addressee::{BlockCtx, DocInfo, Owner, TicketFields, addressee_of};
pub use view::{
    Addressees, OwnerPolicy, commitments_asks, format_asks, owner_policy, register_owner_policy,
    workspace_root,
};

#[cfg(test)]
mod class_a6b;
#[cfg(test)]
mod class_addressee;
#[cfg(test)]
mod class_tests;
#[cfg(test)]
mod tests;
