//! `parse_trailing_sections` after D68: a free-text due after an explicit ` | `, `TBD` glued to a word that ends in a capital, the
//! whole parse (text, owner, due, tail per item). Expected values were produced by the reference (Python 3.9).

use crate::layouts::{parse_trailing_sections, strip_tail};

const LIST: &str = "Action Items\n\nRowan | Tomorrow\nPaint the backdrop for act twoRowan\nRehearse the finale scene with the full castTBD | Day after tomorrow\nCollect the costume rentals from the depotTBD | Current sprint\nCheck the PATBD | Next week\nBook the hall for the dress rehearsalTBD | Tomorrow (when Ines returns)\nPrint the programmes and the ticket stubsTBD | Ongoing\n";

#[test]
fn the_tail_at_the_end_of_line_n_belongs_to_item_n_plus_1() {
    let secs = parse_trailing_sections(LIST);
    assert_eq!(secs.len(), 1);
    let s = &secs[0];
    assert_eq!(s.header.as_deref(), Some("Action Items"));
    assert_eq!((s.n_tails, s.items.len()), (6, 6));
    assert!((s.confidence - 0.99).abs() < f64::EPSILON);
    assert!((s.ratio - 1.0).abs() < f64::EPSILON);
    let got: Vec<(&str, Option<&str>, Option<&str>)> = s
        .items
        .iter()
        .map(|i| (i.text.as_str(), i.owner.as_deref(), i.due.as_deref()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("Paint the backdrop for act two", Some("Rowan"), Some("Tomorrow")),
            (
                "Rehearse the finale scene with the full cast",
                Some("Rowan"),
                None
            ),
            (
                "Collect the costume rentals from the depot",
                Some("TBD"),
                Some("Day after tomorrow")
            ),
            ("Check the PA", Some("TBD"), Some("Current sprint")),
            (
                "Book the hall for the dress rehearsal",
                Some("TBD"),
                Some("Next week")
            ),
            (
                "Print the programmes and the ticket stubs",
                Some("TBD"),
                Some("Tomorrow (when Ines returns)")
            ),
        ]
    );
    assert_eq!(s.items[1].tail_raw.as_deref(), Some("Rowan"));
    assert!(!s.trailing_meta_line);
}

#[test]
fn a_due_longer_than_forty_characters_is_not_a_tail() {
    let text = "Action Items\n\nDana | Ongoing\nOrder the paint samplesDana | Ongoing until further notice from the board of directors\nBook the vanTBD | x\n";
    assert_eq!(parse_trailing_sections(text).len(), 0);
}

#[test]
fn a_pipe_inside_a_sentence_is_not_a_tail() {
    let text = "Notes\n\nUse the a | b | c syntax for the filter\nCheck the budget forecast | and then decide what to do about the quarterly spending review meeting\nPlain line three here\n";
    assert_eq!(parse_trailing_sections(text).len(), 0);
}

#[test]
fn strip_tail_drops_the_glued_metadata_only() {
    assert_eq!(strip_tail("Check the PATBD | Next week"), "Check the PA");
    assert_eq!(strip_tail("Paint the backdropRowan"), "Paint the backdrop");
    assert_eq!(strip_tail("no tail here"), "no tail here");
}

type Row<'a> = (usize, usize, &'a str, Option<&'a str>, Option<&'a str>);

#[test]
fn cf1_a_list_glued_onto_one_line_is_read_as_lines() {
    let t = "Recap of the shop meeting with the whole team today.Action ItemsAnnaOrder the paint samplesBram | FridayCall the \
supplierTBDFix the till printerAnna | MondayUpdate the price listDecisionsWe open on Saturday.";
    let secs = parse_trailing_sections(t);
    assert_eq!(secs.len(), 1);
    let s = &secs[0];
    assert_eq!(
        (s.header.as_deref(), s.start, s.end),
        (Some("Action Items"), 68, 178)
    );
    let got: Vec<Row> = s
        .items
        .iter()
        .map(|i| {
            (
                i.start,
                i.end,
                i.text.as_str(),
                i.owner.as_deref(),
                i.due.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (68, 104, "Order the paint samples", Some("Anna"), None),
            (104, 124, "Call the supplier", Some("Bram"), Some("Friday")),
            (124, 157, "Fix the till printer", Some("TBD"), None),
            (157, 178, "Update the price list", Some("Anna"), Some("Monday")),
        ]
    );
}
