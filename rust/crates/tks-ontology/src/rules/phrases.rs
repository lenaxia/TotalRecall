//! Task phrases: surfaces that state an ACTION (or the state of one), not a thing (port of `tks/phrases.py`, decision GQ-1), and the
//! head-noun type of a name. See the reference module docstring for the shapes, tested in its order.

use crate::rules::pystr::{char_isdigit, char_islower, char_isupper, first_word, isalpha, islower, strip};
use std::collections::BTreeSet;
use std::sync::OnceLock;
use tks_dates::pyre::Regex;
use tks_textnorm::match_key;

macro_rules! words {
    ($name:ident, $doc:literal, $text:literal) => {
        #[doc = $doc]
        pub const $name: &str = $text;
    };
}

words!(ACTION_VERBS, "`ACTION_VERBS` (whitespace separated).", "add adopt align analyze ask assess assign audit automate book build bump call capture check clarify clean close
collect communicate complete configure confirm connect consolidate contact coordinate create cut debug decide define delete deliver deploy
deprecate design determine discuss document draft drive email enable ensure escalate estimate evaluate explore file finalize find finish fix
follow gather get give help identify implement improve include inform integrate investigate invite kick land launch look loop make meet merge
migrate monitor move notify onboard open organize own ping plan post prepare present prioritize provide publish pull push raise reach read
reconcile reduce refactor refresh reply remove replace request resolve respond restart review revisit roll run schedule send set setup share
order ship sign start submit summarize support sync talk test tell track triage try update upgrade upload validate verify wait work write");
words!(FUNCTION_WORDS, "`FUNCTION_WORDS`.", "the a an with for to and on in if into from by about about after before via per this that these those their our
his her its my your whether once until");
words!(
    MODALS,
    "`MODALS`.",
    "can could will would should must may might need needs shall"
);
words!(COPULAS, "`COPULAS`.", "is are was were");
words!(
    SUBORDINATORS,
    "`SUBORDINATORS`.",
    "whether if once until because unless"
);
words!(ACTIVITY_NOUNS, "`ACTIVITY_NOUNS`.", "fix fixes request requests proposal verification documentation follow-up followup discussion sync confirmation
clarification approval reminder ask review investigation update cleanup check");
words!(PREPOSITIONS, "`PREPOSITIONS`.", "for to of on with about from in");
words!(COMPOUND_HEADS, "`COMPOUND_HEADS`: a verb-like first word followed by one of these is a compound noun.", "plan plans case cases result results status run runs suite suites data report reports coverage history
environment environments framework pipeline pipelines script scripts process flow flows tool tools service services job jobs");
words!(
    STATE_WORDS,
    "`STATE_WORDS`.",
    "complete completed done finished resolved closed launched shipped started blocked live"
);
words!(SERVICE_HEADS, "`SERVICE_HEADS` (singular heads only).", "service api pipeline table queue topic stream database db cluster stack lambda dashboard tool bot platform
engine endpoint portal library client sdk runtime server cache index fleet console watcher processor worker scheduler handler poller consumer
producer publisher listener router tracker generator aggregator ingester ingestor crawler exporter sweeper reconciler dispatcher collector
interceptor adapter agent");
words!(PROJECT_HEADS, "`PROJECT_HEADS`.", "migration deprecation rollout launch buildout program programme project initiative effort workstream integration
onboarding implementation upgrade decommission decommissioning cutover cut-over link-up expansion deployment milestone");
words!(
    HEAD_STOP,
    "`_HEAD_STOP`.",
    "of to for in on with from at by via into across between"
);

fn set(text: &str) -> BTreeSet<String> {
    text.split_whitespace().map(str::to_string).collect()
}

/// The word lists a policy can replace (`Lexicon`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lexicon {
    pub verbs: BTreeSet<String>,
    pub function_words: BTreeSet<String>,
    pub activity_nouns: BTreeSet<String>,
    pub state_words: BTreeSet<String>,
}

impl Default for Lexicon {
    fn default() -> Self {
        Self {
            verbs: set(ACTION_VERBS),
            function_words: set(FUNCTION_WORDS),
            activity_nouns: set(ACTIVITY_NOUNS),
            state_words: set(STATE_WORDS),
        }
    }
}

impl Lexicon {
    /// `lexicon(pol)`: each list given and non-empty (lower-cased) replaces its built-in list. A `BacklogPolicy` sets only
    /// `verbs` (`poc.backlog.task_verbs`); no policy key sets `activity_nouns` or `state_words` (D31: the policy has no
    /// `task_activity_nouns` / `task_state_words`), so callers pass `None` for them.
    #[must_use]
    pub fn with(
        verbs: Option<&[String]>,
        activity_nouns: Option<&[String]>,
        state_words: Option<&[String]>,
    ) -> Self {
        let pick = |v: Option<&[String]>, d: &str| match v {
            Some(v) if !v.is_empty() => v.iter().map(|w| w.to_lowercase()).collect(),
            _ => set(d),
        };
        Self {
            verbs: pick(verbs, ACTION_VERBS),
            function_words: set(FUNCTION_WORDS),
            activity_nouns: pick(activity_nouns, ACTIVITY_NOUNS),
            state_words: pick(state_words, STATE_WORDS),
        }
    }
}

struct Lists {
    default: Lexicon,
    modals: BTreeSet<String>,
    copulas: BTreeSet<String>,
    subordinators: BTreeSet<String>,
    prepositions: BTreeSet<String>,
    compound_heads: BTreeSet<String>,
    service_heads: BTreeSet<String>,
    project_heads: BTreeSet<String>,
    head_stop: BTreeSet<String>,
    tok: Regex,
    owner_head: Regex,
}

fn lists() -> &'static Lists {
    static CELL: OnceLock<Lists> = OnceLock::new();
    CELL.get_or_init(|| Lists {
        default: Lexicon::default(),
        modals: set(MODALS),
        copulas: set(COPULAS),
        subordinators: set(SUBORDINATORS),
        prepositions: set(PREPOSITIONS),
        compound_heads: set(COMPOUND_HEADS),
        service_heads: set(SERVICE_HEADS),
        project_heads: set(PROJECT_HEADS),
        head_stop: set(HEAD_STOP),
        tok: Regex::new_py(r"[A-Za-z][A-Za-z'’-]*|\d[\w./-]*", false).unwrap_or_else(|_| Regex::never()),
        owner_head: Regex::new_py(
            r"^\s*([A-Z][\w.'’-]*(?:\s+(?:and|&)\s+[A-Z][\w.'’-]*)*)\s*(?::\s*|\s+to\s+|\s+will\s+)",
            false,
        )
        .unwrap_or_else(|_| Regex::never()),
    })
}

/// The default lexicon.
#[must_use]
pub fn default_lexicon() -> &'static Lexicon {
    &lists().default
}

fn toks(s: &str) -> Vec<String> {
    let t: Vec<char> = s.chars().collect();
    lists()
        .tok
        .find_all(&t)
        .iter()
        .map(|m| t[m.start()..m.end()].iter().collect())
        .collect()
}

/// `_OWNER_HEAD.match(s)` -> its end (in characters).
fn owner_head_end(s: &str) -> Option<usize> {
    let t: Vec<char> = s.chars().collect();
    lists().owner_head.match_start(&t).map(|m| m.end())
}

fn lower_strip(t: &str) -> String {
    t.to_lowercase()
        .trim_matches(|c| c == '\'' || c == '’')
        .to_string()
}

/// `_title`: a capitalised ordinary word.
fn title(t: &str) -> bool {
    let mut cs = t.chars();
    let Some(c0) = cs.next() else { return false };
    let rest: String = cs.collect();
    t.chars().count() > 1 && char_isupper(c0) && islower(&rest) && isalpha(t)
}

fn verb(t: &str, lex: &Lexicon) -> bool {
    let t = t.to_lowercase();
    lex.verbs.contains(&t) || t.strip_suffix("-up").is_some_and(|b| lex.verbs.contains(b))
}

/// `commitment_keys(texts)`: match keys of commitment texts and of the same texts without a leading `Owner:` / `Owner to`.
#[must_use]
pub fn commitment_keys<'a, I>(texts: I) -> BTreeSet<String>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut out = BTreeSet::new();
    for t in texts {
        if t.is_empty() {
            continue;
        }
        let s = strip(t).trim_end_matches('.');
        out.insert(match_key(s));
        if let Some(e) = owner_head_end(s) {
            let rest: String = s.chars().skip(e).collect();
            out.insert(match_key(&rest));
        }
    }
    out.remove("");
    out
}

/// `task_phrase(surface, texts, lex)`: the shape that makes `surface` a task phrase, or `None`.
#[must_use]
pub fn task_phrase(surface: &str, texts: Option<&BTreeSet<String>>, lex: &Lexicon) -> Option<&'static str> {
    let l = lists();
    let s = strip(surface);
    let tk = toks(s);
    if tk.is_empty() || s.starts_with('[') {
        return None; // "[TAG][Area] Create X": a tagged ticket / work-item title names an artifact
    }
    if let Some(texts) = texts
        && !texts.is_empty()
        && texts.contains(&match_key(s.trim_end_matches('.')))
    {
        return Some("commitment_text");
    }
    let thing = head_type(s).is_some();
    let low: Vec<String> = tk.iter().map(|t| lower_strip(t)).collect();
    let n = tk.len();
    if let Some(e) = owner_head_end(s) {
        let rest: String = s.chars().skip(e).collect();
        if toks(&rest).first().is_some_and(|r| verb(r, lex)) {
            return Some("owner_to_verb");
        }
    }
    let first = first_word(s);
    if n >= 2 && verb(&low[0], lex) && isalpha(&first.replace('-', "")) {
        let func = low[1..].iter().any(|t| lex.function_words.contains(t));
        let title_name = tk[0].chars().next().is_some_and(char_isupper) && title(&tk[1]);
        let compound = l.compound_heads.contains(&low[1]);
        let lower_word = tk[1..]
            .iter()
            .any(|t| t.chars().next().is_some_and(char_islower) && isalpha(t) && t.chars().count() > 1);
        if !compound && !thing && (func || (n >= 3 && lower_word && !title_name)) {
            return Some("imperative");
        }
    }
    if n >= 3
        && !thing
        && low[0].ends_with("ing")
        && low[0].chars().count() > 5
        && low[1..].iter().any(|t| lex.function_words.contains(t))
    {
        return Some("gerund_clause");
    }
    for i in 0..n - 1 {
        if low[i] == "to" && verb(&low[i + 1], lex) && tk[i + 1].chars().next().is_some_and(char_islower) {
            return Some("to_verb");
        }
    }
    for i in 1..n {
        if !islower(&tk[i]) {
            continue;
        }
        if (l.modals.contains(&low[i]) && i < n - 1)
            || l.copulas.contains(&low[i])
            || l.subordinators.contains(&low[i])
        {
            return Some("clause");
        }
    }
    if n >= 3 && lex.activity_nouns.contains(&low[0]) && l.prepositions.contains(&low[1]) {
        return Some("activity_head");
    }
    if n >= 3 && lex.state_words.contains(&low[n - 1]) {
        return Some("status_suffix");
    }
    None
}

/// `head_word(surface)`: the head noun of a noun phrase (its last word before the first preposition), lower-case, plural kept.
#[must_use]
pub fn head_word(surface: &str) -> Option<String> {
    let l = lists();
    let mut head: Option<String> = None;
    for t in toks(surface).iter().map(|t| lower_strip(t)) {
        if l.head_stop.contains(&t) && head.is_some() {
            break;
        }
        // "Milestone 2", "Phase 3": the number labels the head, it is not one
        if head.is_none() || !t.chars().next().is_some_and(char_isdigit) {
            head = Some(t);
        }
    }
    head
}

/// `head_type(surface)`: `Service` when the head noun names a running thing, `Project` when it names an undertaking, else `None`.
/// A one-word surface has no head to read.
#[must_use]
pub fn head_type(surface: &str) -> Option<&'static str> {
    if toks(surface).len() < 2 {
        return None;
    }
    let h = head_word(surface)?;
    let l = lists();
    if l.service_heads.contains(&h) {
        Some("Service")
    } else if l.project_heads.contains(&h) {
        Some("Project")
    } else {
        None
    }
}
