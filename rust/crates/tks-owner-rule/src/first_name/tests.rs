//! R5-4 `class_first_name_owner_binds_to_the_documents_person`: invented names, years 2029-2031, meeting / mail / ticket / chat /
//! design texts, the full name before or after the first name, near misses that keep the registry's binding.

use super::{Binding, bind, full_names};
use tks_ontology::MemRegistry;

/// The registry: `Odile` is an alias of ovarga (Odile Varga); Odile Brennan is obrenn; Ravel Ostrom; the team Corvid (alias Odile is
/// not given to it); `Pim` is a first name of the person pvoss.
fn registry() -> MemRegistry {
    let mut r = MemRegistry::new();
    let v = |x: &[&str]| x.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    r.add_entity("ovarga", "Person", "Odile Varga", &v(&["Odile", "Odile Varga"]));
    r.add_entity("obrenn", "Person", "Odile Brennan", &v(&["Odile Brennan"]));
    r.add_entity(
        "rostrom",
        "Person",
        "Ravel Ostrom",
        &v(&["Ravel", "Ravel Ostrom"]),
    );
    r.add_entity("pvoss", "Person", "Pim Voss", &v(&["Pim"]));
    r.add_entity("corvid", "Team", "Corvid", &v(&["Corvid"]));
    r
}

#[test]
fn class_first_name_owner_binds_to_the_documents_person() {
    let reg = registry();
    let cases: [(&str, &str, Binding); 19] = [
        // a 1:1 with another Odile the registry does not know: unbound
        (
            "meeting",
            "Meeting summary: 1:1 okessel/ravel\n\nA check-in between Ravel Ostrom and Odile Kessel (Applied Scientist).\nOdile | early 2030\nOdile will draft the plan.",
            Binding::Unbind("Odile Kessel".into()),
        ),
        // a mailbox `Last, First`
        (
            "mail",
            "--- Kessel, Odile <okessel@example.org> @ 2031-02-03T10:00:00Z\nI will send the numbers. Odile",
            Binding::Unbind("Odile Kessel".into()),
        ),
        // the other Odile is in the registry: rebound to her
        (
            "ticket",
            "Source: ticket\nDate: 2029-05-06\n\nOdile Brennan picked this up. Odile will rerun the job on 2029-05-08.",
            Binding::Rebind("obrenn".into(), "Odile Brennan".into()),
        ),
        // two people named Odile: ambiguous
        (
            "chat",
            "Joined: Odile Varga, Odile Kessel. Odile to follow up.",
            Binding::Unbind("Odile Varga / Odile Kessel".into()),
        ),
        (
            "design",
            "| Step | Owner |\n|---|---|\n| Migrate | Odile Kessel |\n\nReviewed by: Varga, Odile (2030).",
            Binding::Unbind("Odile Kessel / Odile Varga".into()),
        ),
        // the full name appears after the first name is used
        (
            "meeting",
            "Odile will book the room.\nAttendees: Ravel Ostrom, Odile Kessel",
            Binding::Unbind("Odile Kessel".into()),
        ),
        // near misses: the registry's person, or nobody of that first name, or a word that is no last name
        (
            "meeting",
            "Attendees: Odile Varga, Ravel Ostrom\nOdile will draft the plan by 2030-04-02.",
            Binding::Keep,
        ),
        ("ticket", "Odile will rerun the job.", Binding::Keep),
        // a comma list of first names is no `Last, First`
        (
            "meeting",
            "A meeting between the team, Kessel, Odile, Ravel and others.",
            Binding::Keep,
        ),
        // an unknown full name as a sentence's subject is not read as a name (`Odile Today we ...` has the same shape): kept
        ("chat", "Odile Kessel both joined today.", Binding::Keep),
        (
            "chat",
            "Odile Will check. Odile The reviewer. On Monday Odile said so.",
            Binding::Keep,
        ),
        ("mail", "Odile's plan: Odile, can you confirm?", Binding::Keep),
        ("design", "Odile\n\nRavel Ostrom wrote it in 2031.", Binding::Keep),
        ("meeting", "Odile ODILE KESSEL in capitals only.", Binding::Keep),
        ("chat", "Odilette Kessel is another name.", Binding::Keep),
        // a word the text also writes in lower case is no last name; transcript labels glued to a word
        (
            "meeting",
            "Odile Today we start. today is short. Odile New plan; a new plan. Odile TodayFill.",
            Binding::Keep,
        ),
        // a list of first names: Pim is a first name the registry knows
        ("meeting", "Attendees: Odile Pim Ravel", Binding::Keep),
        (
            "meeting",
            "Odile Christmas break, then Odile Thanksgiving.",
            Binding::Keep,
        ),
        // the full name in a parenthesis after a role
        (
            "meeting",
            "A check-in between a manager (Ravel Ostrom) and an Applied Scientist (Odile Kessel).",
            Binding::Unbind("Odile Kessel".into()),
        ),
    ];
    for (kind, text, want) in cases {
        assert_eq!(bind("Odile", Some("ovarga"), text, &reg), want, "{kind}: {text}");
    }
    // only a bare first name is examined; an unbound owner stays unbound
    let other = "Odile Kessel wrote it.";
    assert_eq!(bind("Odile Varga", Some("ovarga"), other, &reg), Binding::Keep);
    assert_eq!(bind("odile", Some("ovarga"), other, &reg), Binding::Keep);
    assert_eq!(bind("Odile", None, other, &reg), Binding::Keep);
    // a team is never rebound by a person's full name
    assert_eq!(
        bind("Corvid", Some("corvid"), "Corvid Trusted is the vendor.", &reg),
        Binding::Keep
    );
    assert_eq!(
        full_names("Odile", "Kessel, Odile and Odile Kessel.", &reg),
        vec!["Odile Kessel".to_string()]
    );
}
