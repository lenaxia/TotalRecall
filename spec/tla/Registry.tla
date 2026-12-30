------------------------------ MODULE Registry ------------------------------
(***************************************************************************)
(* The append-only registry log and the database state it rebuilds.        *)
(*                                                                         *)
(* A decision is one unit of work: (1) database writes, (2) its line is    *)
(* appended to the log, (3) commit. An error rolls the database back and   *)
(* restores the log's bytes. Undo of an event appends a "revert" line;     *)
(* replay (run on every open) skips reverted events. An undo is refused    *)
(* (UNDO_BLOCKED) while a later live event reads or writes what the undone *)
(* event wrote. A revert is never undone live.                             *)
(*                                                                         *)
(* Events: "set" k v (an alias / answer: writes k), "copy" k k2 (a merge   *)
(* or split: reads k, writes k2), "revert" ids. Replay(log) folds the live *)
(* events in log order; the claim checked is Replay(log) = the database    *)
(* whenever no unit of work is open and the workspace has been opened.     *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    Keys, Vals, None, NoKey,
    MaxEvents,        \* bound on log lines
    MaxDisrupt,       \* bound on crashes, IO errors, torn writes
    \* guards (TRUE in the design)
    OrderGuard,       \* undo refused while a later live event depends on the undone one
    DepsReadSets,     \* the dependency check includes what later events READ, not only what they write
    NoUndoOfRevert,   \* a revert is not undone live
    RollbackLog,      \* an IO error restores the log to its bytes at the start of the unit
    SeedOnOpen,       \* every open replays the log when it changed
    RepairTornTail    \* an append first ends a torn last line, so a new line never joins the fragment

ASSUME None \notin Vals

VARIABLES
    log,      \* Seq of lines: [kind |-> "set"|"copy"|"revert"|"junk", ...]; "junk" = a line that is not JSON
    db,       \* committed database: [Keys -> Vals \cup {None}]
    tx,       \* the open unit of work: [stage |-> "none"|"db"|"logged", line, newdb, before (the log at its start)]
    opened,   \* the database was seeded after the last crash
    nextId,   \* next event id
    kept,     \* the lines of committed units (what must stay in the log)
    disrupt

vars == <<log, db, tx, opened, nextId, kept, disrupt>>

Ids == 1..MaxEvents
Line(kind, id, k, k2, v, reverts) == [kind |-> kind, id |-> id, k |-> k, k2 |-> k2, v |-> v, reverts |-> reverts]


RECURSIVE Rev(_, _)
\* Rev(L, i): the set of ids that the live reverts among lines i..Len(L) revert
Rev(L, i) ==
    IF i > Len(L) THEN {}
    ELSE LET r == Rev(L, i + 1)
             ln == L[i]
         IN IF ln.kind = "revert" /\ ln.id \notin r THEN r \cup ln.reverts ELSE r
Reverted(L) == Rev(L, 1)

IsLive(L, i) == L[i].kind \in {"set", "copy"} /\ L[i].id \notin Reverted(L)

Apply(d, ln) ==
    CASE ln.kind = "set"  -> [d EXCEPT ![ln.k] = ln.v]
      [] ln.kind = "copy" -> [d EXCEPT ![ln.k2] = d[ln.k]]
      [] OTHER            -> d

Empty == [k \in Keys |-> None]
NoTx == [stage |-> "none", line |-> Line("junk", 0, NoKey, NoKey, None, {}), newdb |-> Empty, before |-> <<>>]

RECURSIVE Fold(_, _, _, _)
Fold(L, i, d, rv) ==
    IF i > Len(L) THEN d
    ELSE Fold(L, i + 1, IF L[i].kind \in {"set", "copy"} /\ L[i].id \notin rv THEN Apply(d, L[i]) ELSE d, rv)
Replay(L) == Fold(L, 1, Empty, Reverted(L))

ReadsOf(ln)  == IF ln.kind = "copy" THEN {ln.k} ELSE {}
WritesOf(ln) == CASE ln.kind = "set" -> {ln.k} [] ln.kind = "copy" -> {ln.k2} [] OTHER -> {}

\* later live events that read or write what event at index i wrote
Dependents(L, i) ==
    {j \in (i + 1)..Len(L) :
        /\ IsLive(L, j)
        /\ ((IF DepsReadSets THEN ReadsOf(L[j]) ELSE {}) \cup WritesOf(L[j])) \cap WritesOf(L[i]) # {}}

IndexOf(L, id) == CHOOSE i \in 1..Len(L) : L[i].id = id

TypeOK ==
    /\ db \in [Keys -> Vals \cup {None}]
    /\ opened \in BOOLEAN
    /\ nextId \in 1..(MaxEvents + 1)
    /\ disrupt \in 0..MaxDisrupt

Init ==
    /\ log = <<>> /\ db = Empty /\ tx = NoTx /\ opened = TRUE /\ nextId = 1 /\ kept = {} /\ disrupt = 0

Room == Len(log) < MaxEvents /\ nextId <= MaxEvents

-----------------------------------------------------------------------------
(* units of work: stage "db" (written, not yet logged) -> "logged" -> commit *)
Start(line, newdb) ==
    /\ tx.stage = "none" /\ opened /\ Room
    /\ tx' = [stage |-> "db", line |-> line, newdb |-> newdb, before |-> log]
    /\ nextId' = nextId + 1
    /\ UNCHANGED <<log, db, opened, disrupt, kept>>

DecideSet(k, v) == Start(Line("set", nextId, k, NoKey, v, {}), [db EXCEPT ![k] = v])

DecideCopy(k, k2) == k # k2 /\ Start(Line("copy", nextId, k, k2, None, {}), [db EXCEPT ![k2] = db[k]])

\* undo event `id`: the database goes back to what the log says without it
Undo(id) ==
    /\ tx.stage = "none" /\ opened /\ Room
    /\ \E i \in 1..Len(log) :
        /\ log[i].id = id
        /\ IF log[i].kind = "revert" THEN ~NoUndoOfRevert /\ log[i].id \notin Reverted(log)
                                     ELSE IsLive(log, i)
        /\ (OrderGuard => Dependents(log, i) = {})
        /\ LET rl == Line("revert", nextId, NoKey, NoKey, None, {id})
               \* the live undo puts back, key by key, what the event wrote: the value before it
               before == Fold(SubSeq(log, 1, i - 1), 1, Empty, Reverted(log))
               newdb == IF log[i].kind = "revert"
                          THEN \* re-doing an event live applies it on top of the state now
                               Apply(db, log[IndexOf(log, CHOOSE x \in log[i].reverts : TRUE)])
                          ELSE [k \in Keys |-> IF k \in WritesOf(log[i]) THEN before[k] ELSE db[k]]
           IN /\ tx' = [stage |-> "db", line |-> rl, newdb |-> newdb, before |-> log]
              /\ nextId' = nextId + 1
    /\ UNCHANGED <<log, db, opened, disrupt, kept>>

\* append the line (a torn tail swallows it unless repaired first)
AppendLine ==
    /\ tx.stage = "db"
    /\ LET torn == Len(log) > 0 /\ log[Len(log)].kind = "junk"
       IN log' = IF torn /\ ~RepairTornTail
                   THEN [log EXCEPT ![Len(log)] = [@ EXCEPT !.kind = "junk"]]   \* fragment + new line = one bad line
                   ELSE IF torn THEN Append(SubSeq(log, 1, Len(log) - 1), tx.line)
                   ELSE Append(log, tx.line)
    /\ tx' = [tx EXCEPT !.stage = "logged"]
    /\ UNCHANGED <<db, opened, nextId, disrupt, kept>>

Commit ==
    /\ tx.stage = "logged"
    /\ db' = tx.newdb /\ tx' = NoTx
    /\ kept' = kept \cup {tx.line}
    /\ UNCHANGED <<log, opened, nextId, disrupt>>

\* disk full / an IO error while appending: the unit fails and is rolled back
IOError ==
    /\ tx.stage # "none" /\ disrupt < MaxDisrupt
    /\ log' = IF RollbackLog THEN tx.before
              ELSE IF tx.stage = "logged" THEN log                          \* the line stays, the database rolls back
              ELSE Append(log, Line("junk", tx.line.id, NoKey, NoKey, None, {}))   \* a partial line stays
    /\ tx' = NoTx /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<db, opened, nextId, kept>>

\* the process dies: an open unit is lost (its database writes never committed); the log keeps what was written
Crash ==
    /\ disrupt < MaxDisrupt
    /\ tx' = NoTx /\ opened' = FALSE /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<log, db, nextId, kept>>

\* the process dies in the middle of writing its line: a fragment with no newline is left
CrashTorn ==
    /\ tx.stage = "db" /\ disrupt < MaxDisrupt
    /\ log' = Append(log, Line("junk", tx.line.id, NoKey, NoKey, None, {}))
    /\ tx' = NoTx /\ opened' = FALSE /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<db, nextId, kept>>

\* the next process opens the workspace: seed replays the log (lines that are not JSON are skipped)
Open ==
    /\ ~opened /\ tx.stage = "none"
    /\ db' = IF SeedOnOpen THEN Replay(log) ELSE db
    /\ opened' = TRUE
    /\ UNCHANGED <<log, tx, nextId, disrupt, kept>>

Next ==
    \/ \E k \in Keys, v \in Vals : DecideSet(k, v)
    \/ \E k, k2 \in Keys : DecideCopy(k, k2)
    \/ \E id \in Ids : Undo(id)
    \/ AppendLine \/ Commit \/ IOError \/ Crash \/ CrashTorn \/ Open

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* properties *)

\* a rebuild from the log equals the live state (checked between units of work, after the open)
ReplayEqualsLive == (opened /\ tx.stage = "none") => db = Replay(log)

\* every committed unit's line stays in the log, well formed (append-only, no silent loss)
CommittedLinesKept == \A ln \in kept : \E i \in 1..Len(log) : log[i] = ln

=============================================================================
