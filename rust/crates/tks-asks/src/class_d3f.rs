//! D3F-10 (debt-pass3 Q1-10): the `involves` object of AC-9 social talk names the ask's document.

use serde_json::{Map, Value, json};

use super::{R, asks_at, doc, growth, r, thread, world};

/// D3F-10 (class `a social ask names its document`): an ask the view keeps out of the default view as social talk (AC-9, band
/// `involves`, reason `social`) carries `involves.doc_id` = the document of the ask, like every other involves and lapse object.
/// It was always null: the head was read for a `source_doc` key it never has. Variants: a DM, a channel and a meeting record; the
/// social line first, in the middle and last; no due or a due still inside its window; document keys unlike the record ids.
/// Near-misses: a chat with a topic is an ordinary ask with no `involves`; a social line past its window is `lapsed` (its lapse
/// object already named the document) and has no `involves`. Corpus growth: 0 and 30 unrelated documents.
#[test]
pub(super) fn class_social_involves_names_its_document() {
    let me = "Tull, Brannoc <btull@example.com>";
    let other = "Marr, Ysolde <ymarr@example.com>";
    // (doc key, rec id, source, title/channel, quote, due, due_raw, position of the line 0..2, expected band)
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
        usize,
        &'static str,
    );
    let cases: [Case; 8] = [
        (
            "dm-yarrow-0611",
            "soc1",
            "slack",
            "DM with Ysolde Marr",
            "can we talk tomorrow",
            None,
            None,
            1,
            "involves",
        ),
        (
            "mtg-weekly-0612",
            "soc2",
            "meeting",
            "Weekly sync",
            "I'll ping you after lunch",
            None,
            None,
            0,
            "involves",
        ),
        (
            "dm-hale-0613",
            "soc3",
            "slack",
            "DM with Caspian Hale",
            "sure, lets chat then",
            None,
            None,
            2,
            "involves",
        ),
        (
            "ch-corvid-0629",
            "soc4",
            "slack",
            "#corvid-ops",
            "catch up later today?",
            Some("2030-06-29"),
            Some("later today"),
            1,
            "involves",
        ),
        (
            "dm-pike-0629",
            "soc5",
            "slack",
            "DM with Elowen Pike",
            "grab coffee tomorrow?",
            Some("2030-06-29"),
            Some("tomorrow"),
            0,
            "involves",
        ),
        (
            "dm-marr-0629",
            "soc6",
            "slack",
            "DM with Ysolde Marr",
            "lets chat after standup",
            Some("2030-06-29"),
            Some("after standup"),
            2,
            "involves",
        ),
        // near-miss: past its window, lapsed (not involves)
        (
            "dm-marr-0506",
            "soc7",
            "slack",
            "DM with Ysolde Marr",
            "lets chat after this meeting.",
            Some("2030-05-06"),
            Some("after this meeting"),
            1,
            "lapsed",
        ),
        // near-miss: a chat with a topic is an ordinary ask
        (
            "dm-marr-0620",
            "soc8",
            "slack",
            "DM with Ysolde Marr",
            "lets chat about the Larch budget",
            None,
            None,
            1,
            "undated",
        ),
    ];
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (key, id, src, title, quote, due, due_raw, pos, _) in cases {
        let day = due.unwrap_or("2030-06-12");
        let mut msgs = vec![
            (
                other,
                format!("{day}T09:00:00Z"),
                "are you around later?".to_string(),
            ),
            (other, format!("{day}T09:02:00Z"), "sounds good".to_string()),
        ];
        msgs.insert(pos.min(2), (me, format!("{day}T09:01:00Z"), quote.to_string()));
        for (k, m) in msgs.iter_mut().enumerate() {
            m.1 = format!("{day}T09:0{k}:00Z");
        }
        let parts: Vec<(&str, &str, &str)> = msgs
            .iter()
            .map(|(a, t, q)| (*a, t.as_str(), q.as_str()))
            .collect();
        let t = thread(&parts);
        let body = if src == "slack" {
            format!("Channel: {title}\n\n{t}")
        } else {
            t
        };
        docs.push(doc(key, src, day, title, &body));
        recs.push(R {
            due,
            due_raw,
            stated_by: Some("Tull, Brannoc"),
            stated_at: Some(day),
            ..r(id, key, &format!("Brannoc will talk with Ysolde ({id})."), quote)
        });
    }
    let mut checked = 0;
    for grow in [0usize, 30] {
        let (gd, gr) = growth(grow);
        let mut d = docs.clone();
        d.extend(gd);
        let mut rs = recs.clone();
        rs.extend(gr);
        let w = world(&d, &rs);
        let wide = asks_at(
            &w.root,
            "2030-06-30",
            &json!({"include_done": true, "include_stale": true, "include_involved": true, "include_lapsed": true, "limit": 200,
                    "max_bytes": 60000}),
        );
        let by: Map<String, Value> = wide["asks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| (x["rec_id"].as_str().unwrap().to_string(), x.clone()))
            .collect();
        for (key, id, _, _, _, _, _, _, band) in cases {
            let x = &by[id];
            assert_eq!(x["band"], json!(band), "+{grow} {id}: {x}");
            if band == "involves" {
                assert_eq!(x["involves"]["reason"], json!("social"), "+{grow} {id}");
                assert_eq!(x["involves"]["doc_id"], json!(key), "+{grow} {id}: {x}");
                assert_eq!(x["involves"]["rec_id"], json!(id), "+{grow} {id}");
            } else {
                assert!(x.get("involves").is_none(), "+{grow} {id}: {x}");
            }
            if band == "lapsed" {
                assert_eq!(x["lapsed"]["doc_id"], json!(key), "+{grow} {id}: {x}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 16);
}
