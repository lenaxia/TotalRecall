---------------------------- MODULE PullWatermarks ----------------------------
(***************************************************************************)
(* One source of the daily run and its mark (watermark).                    *)
(*                                                                         *)
(* A run lists the source through its adapter (tks-source/1): the window   *)
(* starts Overlap before the mark and ends now; the adapter leaves out     *)
(* excluded items and documents known unchanged, may stop early (summary   *)
(* truncated), or fail (timeout, malformed output, a refusal, another      *)
(* protocol version). The run then takes out what an earlier run already   *)
(* decided with the same `last` (LV-3) and keeps the Limit oldest. The     *)
(* agent takes (a document is written) or drops each candidate. At finish  *)
(* the mark moves when every candidate was decided: to the newest listed   *)
(* `last` when the listing was truncated, else to the run's start; never   *)
(* backwards. An item gets new activity now and then (a new `last`).       *)
(*                                                                         *)
(* Times are integers 1..T; runs happen at every time and again at T.      *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Items,            \* source items
    ItemLast,         \* [Items -> 1..T] the item's last activity at the start
    ItemVisible,      \* [Items -> 1..T] when the source first lists it (>= its last; a search index lags)
    Excluded,         \* items the adapter's rules exclude
    T, Overlap, Limit, AdapterCap, MaxDisrupt,
    \* guards (TRUE in the design)
    LV3,                  \* candidates an earlier run decided, unchanged since, are taken out before the limit
    AllListedDecided,     \* the mark moves only when every LISTED candidate was decided
    KeepAdapterTruncated, \* a listing the adapter cut counts as truncated
    AdapterSkipsDecided,  \* the adapter is given the decided <<key, last>> pairs (as it is given the known documents)
                          \* and leaves them out before it applies its own cap
    MarkPastDecided,      \* a listing only the adapter cut moves the mark to its newest listed item (all of them decided)
    MarkNeverBack,        \* the mark never moves backwards
    ErrorKeepsMark        \* a failed listing (timeout, malformed, refused, version) leaves the mark

VARIABLES
    now, mark,
    lastv,      \* [Items -> Nat] current last activity
    handled,    \* [Items -> BOOLEAN] taken (a document), dropped by judgement, or excluded, at its current last
    known,      \* [Items -> Nat] the last of the document written for it (0 = none)
    decided,    \* set of <<item, last>> an earlier run decided
    phase,      \* "idle" | "listed" | "error"
    cands,      \* the run's candidates
    over,       \* the run's own limit cut the listing
    atrunc,     \* the adapter cut its listing (summary truncated)
    lmax,       \* the newest last the adapter listed
    dec,        \* [Items -> "none"|"take"|"drop"] this run's decisions
    disrupt

vars == <<now, mark, lastv, handled, known, decided, phase, cands, over, atrunc, lmax, dec, disrupt>>

Init ==
    /\ now = 1 /\ mark = 0
    /\ lastv = ItemLast
    /\ handled = [i \in Items |-> FALSE]
    /\ known = [i \in Items |-> 0]
    /\ decided = {}
    /\ phase = "idle" /\ cands = {} /\ over = FALSE /\ atrunc = FALSE /\ lmax = 0
    /\ dec = [i \in Items |-> "none"]
    /\ disrupt = 0

Max(S) == CHOOSE x \in S : \A y \in S : x >= y
Before(i, j) == lastv[i] < lastv[j] \/ (lastv[i] = lastv[j] /\ i <= j)   \* oldest first (Items are numbers)
\* the n oldest of X
Oldest(X, n) ==
    IF Cardinality(X) <= n THEN X
    ELSE CHOOSE S \in SUBSET X : Cardinality(S) = n /\ \A i \in S, j \in X \ S : Before(i, j)

Visible(i) == ItemVisible[i] <= now /\ lastv[i] <= now

-----------------------------------------------------------------------------
Tick ==
    /\ phase = "idle" /\ now < T
    /\ now' = now + 1
    /\ UNCHANGED <<mark, lastv, handled, known, decided, phase, cands, over, atrunc, lmax, dec, disrupt>>

\* `candidates`: the adapter's listing, then LV-3 and the per-run limit
List ==
    /\ phase = "idle"
    /\ LET inWindow == {i \in Items : Visible(i) /\ lastv[i] + Overlap >= mark}
           excl     == inWindow \cap Excluded
           byAdapt  == {i \in inWindow \ Excluded : known[i] # lastv[i]      \* known unchanged: left out
                                              /\ ~(AdapterSkipsDecided /\ <<i, lastv[i]>> \in decided)}
           listed   == Oldest(byAdapt, AdapterCap)
           aTrunc   == Cardinality(byAdapt) > AdapterCap
           fresh    == IF LV3 THEN {i \in listed : <<i, lastv[i]>> \notin decided} ELSE listed
           kept     == Oldest(fresh, Limit)
       IN /\ cands' = kept
          /\ over' = (Cardinality(fresh) > Limit)
          /\ atrunc' = (KeepAdapterTruncated /\ aTrunc)
          /\ lmax' = IF listed = {} THEN 0 ELSE Max({lastv[i] : i \in listed})
          /\ handled' = [i \in Items |-> handled[i] \/ i \in excl]
    /\ phase' = "listed"
    /\ UNCHANGED <<now, mark, lastv, known, decided, dec, disrupt>>

\* the adapter times out, prints a malformed line, refuses, or speaks another protocol version
ListFails ==
    /\ phase = "idle" /\ disrupt < MaxDisrupt
    /\ phase' = "error" /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<now, mark, lastv, handled, known, decided, cands, over, atrunc, lmax, dec>>

\* the agent takes (fetch + add: a document is written) or drops a candidate
Decide(i) ==
    /\ phase = "listed" /\ i \in cands /\ dec[i] = "none"
    /\ \E d \in {"take", "drop"} :
        /\ dec' = [dec EXCEPT ![i] = d]
        /\ known' = IF d = "take" THEN [known EXCEPT ![i] = lastv[i]] ELSE known
    /\ handled' = [handled EXCEPT ![i] = TRUE]
    /\ decided' = decided \cup {<<i, lastv[i]>>}
    /\ UNCHANGED <<now, mark, lastv, phase, cands, over, atrunc, lmax, disrupt>>

\* where the mark goes: over the limit, the newest kept candidate; cut by the adapter only, the newest it listed
\* (MarkPastDecided; without it, the newest kept candidate, and no move when none was kept); else the run's start
NoMove == T + 100   \* "do not move"
NewMark ==
    IF over THEN Max({lastv[i] : i \in cands})
    ELSE IF atrunc THEN (IF MarkPastDecided THEN lmax
                        ELSE IF cands # {} THEN Max({lastv[i] : i \in cands}) ELSE NoMove)
    ELSE now

MoveMark ==
    mark' = IF NewMark = NoMove THEN mark
            ELSE IF MarkNeverBack THEN (IF NewMark > mark THEN NewMark ELSE mark) ELSE NewMark

\* `finish` once every candidate was decided
Finish ==
    /\ phase = "listed" /\ \A i \in cands : dec[i] # "none"
    /\ MoveMark
    /\ phase' = "idle" /\ cands' = {} /\ over' = FALSE /\ atrunc' = FALSE /\ lmax' = 0 /\ dec' = [i \in Items |-> "none"]
    /\ UNCHANGED <<now, lastv, handled, known, decided, disrupt>>

\* the agent stops early (or a person ends the run) and `finish` runs with candidates undecided
FinishEarly ==
    /\ phase = "listed" /\ (\E i \in cands : dec[i] = "none") /\ disrupt < MaxDisrupt
    /\ IF AllListedDecided THEN UNCHANGED mark ELSE MoveMark
    /\ phase' = "idle" /\ cands' = {} /\ over' = FALSE /\ atrunc' = FALSE /\ lmax' = 0 /\ dec' = [i \in Items |-> "none"]
    /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<now, lastv, handled, known, decided>>

FinishError ==
    /\ phase = "error"
    /\ IF ErrorKeepsMark THEN UNCHANGED mark ELSE mark' = now
    /\ phase' = "idle"
    /\ UNCHANGED <<now, lastv, handled, known, decided, cands, over, atrunc, lmax, dec, disrupt>>

\* the run dies before finish: nothing moves (decisions already recorded stay recorded)
Crash ==
    /\ phase = "listed" /\ disrupt < MaxDisrupt
    /\ phase' = "idle" /\ cands' = {} /\ over' = FALSE /\ atrunc' = FALSE /\ lmax' = 0 /\ dec' = [i \in Items |-> "none"]
    /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<now, mark, lastv, handled, known, decided>>

\* new activity on an item (a reply, a comment): a new last, to be decided again
Activity(i) ==
    /\ phase = "idle" /\ disrupt < MaxDisrupt /\ lastv[i] < now
    /\ lastv' = [lastv EXCEPT ![i] = now]
    /\ handled' = [handled EXCEPT ![i] = FALSE]
    /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<now, mark, known, decided, phase, cands, over, atrunc, lmax, dec>>

RunStep == List \/ Finish \/ FinishError \/ \E i \in Items : Decide(i)

Next ==
    \/ Tick \/ RunStep \/ ListFails \/ FinishEarly \/ Crash
    \/ \E i \in Items : Activity(i)

\* time always moves on eventually (strong fairness: Tick is enabled only between runs)
Spec == Init /\ [][Next]_vars /\ WF_vars(RunStep) /\ SF_vars(Tick)

-----------------------------------------------------------------------------
\* an item the source shows and nobody has handled is still inside the next window
NoItemBehindMark == \A i \in Items : (Visible(i) /\ ~handled[i]) => lastv[i] + Overlap >= mark

\* the mark never moves backwards
MarkMonotone == [][mark' >= mark]_vars

\* every item is eventually handled for good (taken, dropped or excluded)
AllHandled == <>[](\A i \in Items : handled[i])

-----------------------------------------------------------------------------
\* the scenarios the cfgs use (Items are 1..3)
BaseLast    == [i \in 1..3 |-> IF i = 3 THEN 2 ELSE 1]
BaseVisible == BaseLast
BackLast    == [i \in 1..3 |-> IF i = 1 THEN 1 ELSE 2]
BackVisible == [i \in 1..3 |-> IF i = 1 THEN 1 ELSE 4]                 \* items 2 and 3 show up two times after their last
LagVisible  == [i \in 1..3 |-> IF i = 1 THEN 4 ELSE BaseLast[i]]   \* item 1 shows up three times after its last

=============================================================================
