---------------------------- MODULE RunStateFile ----------------------------
(***************************************************************************)
(* The run's state file (a JSON object of items), written by several       *)
(* commands of one run side by side (two `take`s, an `add` beside a        *)
(* `take`). A writer loads the file (its base), works, and saves:           *)
(* under an exclusive lock it re-reads the file, merges its own changes    *)
(* since its base onto what is there (three-way merge), and replaces the   *)
(* file atomically. A `take` also claims a numbered scratch stem with an   *)
(* exclusive create, so two takes never share one.                          *)
(* Here an item is a key with one outcome; each writer records its own     *)
(* keys (a person may also record the same key by hand: the later writer   *)
(* wins that key).                                                          *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Writers, NoStem, Stems, MaxDisrupt,
    \* guards (TRUE in the design)
    MergeOnSave,   \* save = three-way merge onto the file as it is now (else: write my whole copy)
    LockOnSave,    \* the re-read, merge and replace hold one exclusive lock
    AtomicReplace, \* the file is replaced by rename (a crash leaves the old or the new file, never a part)
    ClaimStem      \* a take claims its scratch stem exclusively

\* each writer records its own item key (named after the writer here)
Mine == [w \in Writers |-> {w}]

VARIABLES
    file,      \* the keys in the file on disk
    torn,      \* the file was left half written
    base,      \* [Writers -> SUBSET Keys] what each writer loaded or last saved
    mine,      \* [Writers -> SUBSET Keys] its in-memory copy
    pc,        \* [Writers -> "load"|"work"|"read"|"write"|"done"|"crashed"]
    theirs,    \* [Writers -> SUBSET Keys] what the save re-read
    lockHolder,
    stem,      \* [Writers -> Stems \cup {NoStem}]
    stemOwner, \* [Stems -> SUBSET Writers] who wrote into a stem
    disrupt

vars == <<file, torn, base, mine, pc, theirs, lockHolder, stem, stemOwner, disrupt>>

Init ==
    /\ file = {} /\ torn = FALSE /\ base = [w \in Writers |-> {}] /\ mine = [w \in Writers |-> {}]
    /\ pc = [w \in Writers |-> "load"] /\ theirs = [w \in Writers |-> {}]
    /\ lockHolder = "none" /\ stem = [w \in Writers |-> NoStem]
    /\ stemOwner = [s \in Stems |-> {}] /\ disrupt = 0

Load(w) ==
    /\ pc[w] = "load" /\ ~torn
    /\ base' = [base EXCEPT ![w] = file] /\ mine' = [mine EXCEPT ![w] = file]
    /\ pc' = [pc EXCEPT ![w] = "work"]
    /\ UNCHANGED <<file, torn, theirs, lockHolder, stem, stemOwner, disrupt>>

\* the work: claim a stem (the next number after the items counted), fetch into it, record my keys
Work(w) ==
    /\ pc[w] = "work"
    /\ \E s \in Stems :
        /\ (ClaimStem => stemOwner[s] = {})
        /\ stem' = [stem EXCEPT ![w] = s]
        /\ stemOwner' = [stemOwner EXCEPT ![s] = @ \cup {w}]
    /\ mine' = [mine EXCEPT ![w] = @ \cup Mine[w]]
    /\ pc' = [pc EXCEPT ![w] = "read"]
    /\ UNCHANGED <<file, torn, base, theirs, lockHolder, disrupt>>

ReadForSave(w) ==
    /\ pc[w] = "read" /\ ~torn
    /\ (LockOnSave => lockHolder = "none")
    /\ lockHolder' = IF LockOnSave THEN w ELSE lockHolder
    /\ theirs' = [theirs EXCEPT ![w] = file]
    /\ pc' = [pc EXCEPT ![w] = "write"]
    /\ UNCHANGED <<file, torn, base, mine, stem, stemOwner, disrupt>>

\* three-way merge of sets: what is on disk, plus what I added, minus what I removed (here: nothing is removed)
Merged(w) == (theirs[w] \ (base[w] \ mine[w])) \cup (mine[w] \ base[w])

WriteSave(w) ==
    /\ pc[w] = "write"
    /\ LET new == IF MergeOnSave THEN Merged(w) ELSE mine[w] IN
       /\ file' = new /\ torn' = FALSE
       /\ base' = [base EXCEPT ![w] = new] /\ mine' = [mine EXCEPT ![w] = new]
    /\ lockHolder' = IF lockHolder = w THEN "none" ELSE lockHolder
    /\ pc' = [pc EXCEPT ![w] = "done"]
    /\ UNCHANGED <<theirs, stem, stemOwner, disrupt>>

\* the writer dies; the kernel drops its lock; a cut write leaves a torn file unless it replaces by rename
Crash(w) ==
    /\ pc[w] \in {"work", "read", "write"} /\ disrupt < MaxDisrupt
    /\ torn' = (torn \/ (pc[w] = "write" /\ ~AtomicReplace))
    /\ UNCHANGED file
    /\ lockHolder' = IF lockHolder = w THEN "none" ELSE lockHolder
    /\ pc' = [pc EXCEPT ![w] = "crashed"] /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<base, mine, theirs, stem, stemOwner>>

\* the command is run again from the start
Rerun(w) ==
    /\ pc[w] = "crashed"
    /\ pc' = [pc EXCEPT ![w] = "load"]
    /\ UNCHANGED <<file, torn, base, mine, theirs, lockHolder, stem, stemOwner, disrupt>>

Step(w) == Load(w) \/ Work(w) \/ ReadForSave(w) \/ WriteSave(w) \/ Rerun(w)

Next == \E w \in Writers : Step(w) \/ Crash(w)

Spec == Init /\ [][Next]_vars /\ \A w \in Writers : WF_vars(Step(w))

-----------------------------------------------------------------------------
\* a finished writer's keys are in the file: no writer loses another's items
NoLostItem == \A w \in Writers : pc[w] = "done" => ~torn /\ Mine[w] \subseteq file

\* the file is never left half written
NeverTorn == ~torn

\* two takes never fetch into the same scratch stem
DistinctStems == \A s \in Stems : Cardinality(stemOwner[s]) <= 1

\* every writer eventually finishes
AllSaved == <>(\A w \in Writers : pc[w] = "done")

=============================================================================
