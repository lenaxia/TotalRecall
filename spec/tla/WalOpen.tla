------------------------------ MODULE WalOpen ------------------------------
(***************************************************************************)
(* A long-lived read-only reader of a database in WAL mode while writers   *)
(* come and go.                                                             *)
(*                                                                         *)
(* The database has two pages. A writer creates the -wal / -shm side files,*)
(* commits versions into the WAL and checkpoints them into the main file   *)
(* page by page; when it closes it checkpoints everything and removes the  *)
(* side files. A person may restore a backup (a new file at the path,      *)
(* possibly with the same size and time).                                   *)
(* The reader opens `immutable` when no side file exists (no lock, no WAL, *)
(* pages cached forever), else plain read-only (a consistent snapshot      *)
(* through the WAL). Before a statement outside a unit of work it opens    *)
(* again when its view is stale: an immutable connection once a side file  *)
(* exists or the main file changed, any connection once the path names     *)
(* another file. PostValidate: after an immutable statement the same check *)
(* runs again and a stale result is thrown away and the statement retried. *)
(* UnitOnRo: a unit of work (several statements) never runs on an          *)
(* immutable connection.                                                    *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    Pages, MaxVer, MaxRestore,
    ReopenCheck,   \* the stale check before each statement outside a unit of work
    CheckInode,    \* the check compares the file identity (inode), not only size / time
    PostValidate,  \* an immutable statement is validated after it ran (stale: thrown away, retried)
    UnitOnRo       \* a unit of work starts on a plain read-only connection

VARIABLES
    dbVer,     \* the newest committed version
    page,      \* [Pages -> version] the main file's pages
    stamp,     \* size / time of the main file (changes on every page write)
    inode,     \* identity of the file at the path
    side,      \* -wal / -shm exist
    wpc,       \* writer: "off" | "live"
    restores,
    oldVer,    \* the version of the file a restore replaced (what a connection still holding it reads)
    mode,      \* the reader's connection: "imm" | "ro"
    oStamp, oInode,   \* what the connection was opened against
    cache,     \* [Pages -> version or 0] pages an immutable connection keeps (0 = not read)
    rpc,       \* "idle" | "stmt"
    got,       \* page versions this statement read
    start,     \* dbVer when the statement started
    inUnit, unitSnap, unitSeen,
    result     \* the last statement's result: [v1, v2, start, inUnit] or NoResult

vars == <<dbVer, page, stamp, inode, side, wpc, restores, oldVer, mode, oStamp, oInode, cache, rpc, got, start,
          inUnit, unitSnap, unitSeen, result>>

NoResult == [v1 |-> 0, v2 |-> 0, start |-> 0, inUnit |-> FALSE]

Init ==
    /\ dbVer = 1 /\ page = [p \in Pages |-> 1] /\ stamp = 0 /\ inode = 0 /\ side = FALSE
    /\ wpc = "off" /\ restores = 0 /\ oldVer = 0
    /\ mode = "imm" /\ oStamp = 0 /\ oInode = 0 /\ cache = [p \in Pages |-> 0]
    /\ rpc = "idle" /\ got = <<>> /\ start = 0
    /\ inUnit = FALSE /\ unitSnap = 0 /\ unitSeen = {}
    /\ result = NoResult

Reader == <<mode, oStamp, oInode, cache, rpc, got, start, inUnit, unitSnap, unitSeen, result>>
Files  == <<dbVer, page, stamp, inode, side, wpc, restores, oldVer>>

-----------------------------------------------------------------------------
(* the writer *)
WStart == wpc = "off" /\ wpc' = "live" /\ side' = TRUE
          /\ UNCHANGED <<dbVer, page, stamp, inode, restores, oldVer>> /\ UNCHANGED Reader
WCommit == wpc = "live" /\ dbVer < MaxVer /\ dbVer' = dbVer + 1
          /\ UNCHANGED <<page, stamp, inode, side, wpc, restores, oldVer>> /\ UNCHANGED Reader
WCheckpoint(p) == wpc = "live" /\ page[p] < dbVer
          /\ page' = [page EXCEPT ![p] = dbVer] /\ stamp' = stamp + 1
          /\ UNCHANGED <<dbVer, inode, side, wpc, restores, oldVer>> /\ UNCHANGED Reader
WClose == wpc = "live" /\ \A p \in Pages : page[p] = dbVer
          /\ wpc' = "off" /\ side' = FALSE
          /\ UNCHANGED <<dbVer, page, stamp, inode, restores, oldVer>> /\ UNCHANGED Reader
\* a person restores a backup: a new file, at an older version, maybe with the same size and time
Restore == wpc = "off" /\ restores < MaxRestore /\ dbVer > 1
          /\ \E b \in 1..(dbVer - 1) : dbVer' = b /\ page' = [p \in Pages |-> b]
          /\ \E st \in {stamp, stamp + 1} : stamp' = st
          /\ inode' = inode + 1 /\ restores' = restores + 1 /\ oldVer' = dbVer
          /\ UNCHANGED <<side, wpc>> /\ UNCHANGED Reader

-----------------------------------------------------------------------------
(* the reader *)
Stale == \/ (CheckInode /\ inode # oInode)
         \/ (mode = "imm" /\ (stamp # oStamp \/ side))
ModeNow == IF side THEN "ro" ELSE "imm"

\* the version a page read sees: a plain read-only connection reads its snapshot; an immutable one its cache, else the
\* page as the file holds it now (or, when the path names another file, the old file it still has open: its cache only)
ReadOf(p) == IF cache[p] # 0 THEN cache[p] ELSE IF inode # oInode THEN oldVer ELSE page[p]

StmtStart ==
    /\ rpc = "idle"
    /\ LET reopen == (ReopenCheck /\ ~inUnit /\ Stale) \/ (UnitOnRo /\ inUnit /\ mode = "imm")
           m      == IF reopen THEN ModeNow ELSE mode
           m2     == IF UnitOnRo /\ inUnit /\ reopen THEN "ro" ELSE m
       IN /\ mode' = m2
          /\ oStamp' = IF reopen THEN stamp ELSE oStamp
          /\ oInode' = IF reopen THEN inode ELSE oInode
          /\ cache' = IF reopen THEN [p \in Pages |-> 0] ELSE cache
          /\ IF m2 = "ro"
               THEN \* one consistent snapshot: the unit's, else the newest committed version
                    LET v == IF inUnit /\ unitSnap # 0 THEN unitSnap      \* the unit's read transaction
                             ELSE IF inode # oInode' THEN oldVer          \* still the replaced file
                             ELSE dbVer IN
                    /\ result' = [v1 |-> v, v2 |-> v, start |-> dbVer, inUnit |-> inUnit]
                    /\ unitSnap' = IF inUnit /\ unitSnap = 0 THEN v ELSE unitSnap
                    /\ unitSeen' = IF inUnit THEN unitSeen \cup {v} ELSE unitSeen
                    /\ UNCHANGED <<rpc, got, start>>
               ELSE /\ rpc' = "stmt" /\ got' = <<>> /\ start' = dbVer
                    /\ UNCHANGED <<result, unitSnap, unitSeen>>
    /\ UNCHANGED <<inUnit>> /\ UNCHANGED Files

ReadPage(p) ==
    /\ rpc = "stmt" /\ Len(got) < Cardinality(Pages) /\ p = Len(got) + 1
    /\ got' = Append(got, ReadOf(p))
    /\ cache' = IF cache[p] = 0 THEN [cache EXCEPT ![p] = ReadOf(p)] ELSE cache
    /\ UNCHANGED <<mode, oStamp, oInode, rpc, start, inUnit, unitSnap, unitSeen, result>> /\ UNCHANGED Files

StmtEnd ==
    /\ rpc = "stmt" /\ Len(got) = Cardinality(Pages)
    /\ IF PostValidate /\ ~inUnit /\ Stale
         THEN \* thrown away; the next statement reopens and runs again
              UNCHANGED <<result, unitSeen>>
         ELSE /\ result' = [v1 |-> got[1], v2 |-> got[2], start |-> start, inUnit |-> inUnit]
              /\ unitSeen' = IF inUnit THEN unitSeen \cup {got[1], got[2]} ELSE unitSeen
    /\ rpc' = "idle" /\ got' = <<>>
    /\ UNCHANGED <<mode, oStamp, oInode, cache, start, inUnit, unitSnap>> /\ UNCHANGED Files

UnitBegin == rpc = "idle" /\ ~inUnit /\ inUnit' = TRUE /\ unitSnap' = 0 /\ unitSeen' = {}
          /\ UNCHANGED <<mode, oStamp, oInode, cache, rpc, got, start, result>> /\ UNCHANGED Files
UnitEnd == rpc = "idle" /\ inUnit /\ inUnit' = FALSE /\ unitSnap' = 0 /\ unitSeen' = {}
          /\ UNCHANGED <<mode, oStamp, oInode, cache, rpc, got, start, result>> /\ UNCHANGED Files

Next ==
    \/ WStart \/ WCommit \/ WClose \/ Restore \/ \E p \in Pages : WCheckpoint(p)
    \/ StmtStart \/ StmtEnd \/ UnitBegin \/ UnitEnd \/ \E p \in Pages : ReadPage(p)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* a statement never mixes pages of two versions (the "malformed" symptom)
NoTornRead == result.v1 = result.v2

\* a statement outside a unit of work sees what was committed when it started (in the file now at the path)
FreshRead == ~result.inUnit => result.v1 = result.start

\* all statements of one unit of work see one version
UnitConsistent == \A a, b \in unitSeen : a = b

=============================================================================
