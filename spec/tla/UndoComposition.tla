--------------------------- MODULE UndoComposition ---------------------------
(***************************************************************************)
(* The daily post-pass fixes and their undo.                                *)
(*                                                                         *)
(* A run plans corrections of rows from their evidence (a fixed point of   *)
(* the rules), writes an undo file (the rows' values before) and applies   *)
(* them; it repeats plan + apply until the plan is empty, at most          *)
(* FixPasses times; the next run continues. A plan never lists a           *)
(* correction that changes nothing (FR-2). A person undoes the run: its    *)
(* undo files newest first; an undone automatic change is remembered with *)
(* the evidence it was made on, and later passes leave that row alone      *)
(* until its evidence changes (SG3-1). Other writers (a reconcile, a       *)
(* person's answer) may change a row at any time; the evidence of a row    *)
(* may change (a new revision).                                             *)
(*                                                                         *)
(* D43: a fix may also hide a row (a duplicate, template or stale copy);   *)
(* the sidecar keeps the hide with the evidence it was applied on. A       *)
(* reconcile derives the row's flags again (which drops the hide) and may  *)
(* move another column of the same correction; it then re-applies the      *)
(* stored corrections.                                                     *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    Rows, Evid, FixPasses, MaxDisrupt, None,
    CancelRows,       \* rows where two rules set a value and set it back (a correction that changes nothing)
    Toggle,           \* TRUE: a rule that is NOT a fixed point (its target depends on the row's own value)
    \* guards (TRUE in the design)
    DropNoOp,         \* a plan drops corrections whose final value equals the old one (FR-2)
    NewestFirst,      \* a run's undo files are undone newest first
    UndoFileFirst,    \* the undo file is written before the rows
    StickyUndo,       \* a person's undo is kept until the row's evidence changes
    UndoChecksCurrent, \* undo restores a row only if it still holds what the apply set (a later write is kept)
    HideOnEvidence    \* D43: a reconcile keeps a hide while its evidence is unchanged (whatever else moved) and drops it once it changed

Vals == {0, 1, 2, 3}   \* 0 initial, 1 and 2 what the rules set, 3 what other writers set

VARIABLES
    val, ev,
    files,      \* the current run's undo files: Seq of [rows, pre, set]
    passes,     \* passes done in the current run
    pc,         \* "run" | "idle" | "undoing" | "undone"
    pend,       \* a pass between its two writes: [rows, pre, set] or a "none" record
    base0,      \* the rows before the current run's first pass
    appliedEv,  \* [Rows -> evidence] the evidence an automatic change was made on
    mark,       \* [Rows -> evidence or None] a person's undo, with the evidence of the change it undid
    other,      \* [Rows -> value or None] what another writer wrote since the run began
    uidx,       \* the next undo file to undo
    redone,     \* an automatic pass re-applied a change a person undid on unchanged evidence
    disrupt,
    hide,       \* D43: [Rows -> BOOLEAN] the row carries a fix's hide flag
    hideEv,     \* D43: [Rows -> evidence or None] the sidecar's hide of the row, with the evidence it was applied on
    fresh       \* D43: [Rows -> BOOLEAN] a reconcile ran since the row's evidence last changed

vars == <<val, ev, files, passes, pc, pend, base0, appliedEv, mark, other, uidx, redone, disrupt, hide, hideEv, fresh>>
hvars == <<hide, hideEv, fresh>>

NoPend == [rows |-> {}, pre |-> [r \in Rows |-> 0], set |-> [r \in Rows |-> 0], stage |-> "none"]

\* a row of CancelRows: one rule sets it and a later rule sets it back, so its target is its own value
Target(r) == IF r \in CancelRows THEN val[r]
             ELSE IF Toggle THEN (IF val[r] = 1 THEN 2 ELSE 1)
             ELSE IF ev[r] = CHOOSE e \in Evid : TRUE THEN 1 ELSE 2

PlanRows ==
    {r \in Rows : Target(r) # val[r] /\ ~(StickyUndo /\ mark[r] = ev[r])}
    \cup (IF DropNoOp THEN {} ELSE CancelRows)

Init ==
    /\ val = [r \in Rows |-> 0] /\ ev = [r \in Rows |-> CHOOSE e \in Evid : TRUE]
    /\ files = <<>> /\ passes = 0 /\ pc = "run" /\ pend = NoPend
    /\ base0 = [r \in Rows |-> 0] /\ appliedEv = ev /\ mark = [r \in Rows |-> None]
    /\ other = [r \in Rows |-> None] /\ uidx = 0 /\ redone = FALSE /\ disrupt = 0
    /\ hide = [r \in Rows |-> FALSE] /\ hideEv = [r \in Rows |-> None] /\ fresh = [r \in Rows |-> TRUE]

SetOf(P) == [r \in Rows |-> IF r \in P THEN Target(r) ELSE val[r]]

-----------------------------------------------------------------------------
\* plan, then the first write of the pass (the undo file, or the rows when UndoFileFirst is off)
PassStart ==
    /\ pc = "run" /\ pend.stage = "none" /\ passes < FixPasses /\ PlanRows # {}
    /\ LET P == PlanRows  f == [rows |-> P, pre |-> val, set |-> SetOf(P), stage |-> "half"] IN
       /\ pend' = f
       /\ IF UndoFileFirst
            THEN /\ files' = Append(files, [rows |-> P, pre |-> val, set |-> SetOf(P)]) /\ UNCHANGED <<val, appliedEv, redone>>
            ELSE /\ val' = SetOf(P) /\ appliedEv' = [r \in Rows |-> IF r \in P THEN ev[r] ELSE appliedEv[r]]
                 /\ redone' = (redone \/ \E r \in P : r \notin CancelRows /\ mark[r] = ev[r])
                 /\ UNCHANGED files
    /\ UNCHANGED <<ev, passes, pc, base0, mark, other, uidx, disrupt>> /\ UNCHANGED hvars

PassEnd ==
    /\ pc = "run" /\ pend.stage = "half"
    /\ IF UndoFileFirst
         THEN /\ val' = [r \in Rows |-> IF r \in pend.rows THEN pend.set[r] ELSE val[r]]
              /\ appliedEv' = [r \in Rows |-> IF r \in pend.rows THEN ev[r] ELSE appliedEv[r]]
              /\ redone' = (redone \/ \E r \in pend.rows : r \notin CancelRows /\ mark[r] = ev[r])
              /\ UNCHANGED files
         ELSE /\ files' = Append(files, [rows |-> pend.rows, pre |-> pend.pre, set |-> pend.set])
              /\ UNCHANGED <<val, appliedEv, redone>>
    /\ pend' = NoPend /\ passes' = passes + 1
    /\ UNCHANGED <<ev, pc, base0, mark, other, uidx, disrupt>> /\ UNCHANGED hvars

\* the process dies between the two writes of a pass (or the undo file cannot be written: disk full)
PassCrash ==
    /\ pc = "run" /\ pend.stage = "half" /\ disrupt < MaxDisrupt
    /\ pend' = NoPend /\ pc' = "idle" /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<val, ev, files, passes, base0, appliedEv, mark, other, uidx, redone>> /\ UNCHANGED hvars

EndRun ==
    /\ pc = "run" /\ pend.stage = "none" /\ (PlanRows = {} \/ passes = FixPasses)
    /\ pc' = "idle"
    /\ UNCHANGED <<val, ev, files, passes, pend, base0, appliedEv, mark, other, uidx, redone, disrupt>> /\ UNCHANGED hvars

\* the next daily run
NewRun ==
    /\ pc \in {"idle", "undone"}
    /\ pc' = "run" /\ files' = <<>> /\ passes' = 0 /\ base0' = val /\ other' = [r \in Rows |-> None]
    /\ UNCHANGED <<val, ev, pend, appliedEv, mark, uidx, redone, disrupt>> /\ UNCHANGED hvars

-----------------------------------------------------------------------------
\* a person undoes the run's fixes
PersonUndo ==
    /\ pc = "idle" /\ files # <<>> /\ disrupt < MaxDisrupt
    /\ pc' = "undoing" /\ uidx' = (IF NewestFirst THEN Len(files) ELSE 1) /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<val, ev, files, passes, pend, base0, appliedEv, mark, other, redone>> /\ UNCHANGED hvars

UndoStep ==
    /\ pc = "undoing"
    /\ LET f == files[uidx]
           back(r) == r \in f.rows /\ (UndoChecksCurrent => val[r] = f.set[r])
       IN /\ val' = [r \in Rows |-> IF back(r) THEN f.pre[r] ELSE val[r]]
          /\ mark' = [r \in Rows |-> IF r \in f.rows /\ r \notin CancelRows THEN appliedEv[r] ELSE mark[r]]
    /\ IF (NewestFirst /\ uidx = 1) \/ (~NewestFirst /\ uidx = Len(files))
         THEN pc' = "undone" /\ UNCHANGED uidx
         ELSE uidx' = (IF NewestFirst THEN uidx - 1 ELSE uidx + 1) /\ UNCHANGED pc
    /\ UNCHANGED <<ev, files, passes, pend, base0, appliedEv, other, redone, disrupt>> /\ UNCHANGED hvars

\* another writer changes a row (a reconcile, a person's answer): to a value no rule sets
OtherWrite(r, v) ==
    /\ v = 3
    /\ disrupt < MaxDisrupt /\ v # val[r] /\ pend.stage = "none" /\ pc # "undoing"
    /\ val' = [val EXCEPT ![r] = v] /\ other' = [other EXCEPT ![r] = v] /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<ev, files, passes, pc, pend, base0, appliedEv, mark, uidx, redone>> /\ UNCHANGED hvars

\* new evidence for a row (a new revision of a document its rules read)
NewEvidence(r, e) ==
    /\ disrupt < MaxDisrupt /\ e # ev[r] /\ pend.stage = "none"
    /\ ev' = [ev EXCEPT ![r] = e] /\ disrupt' = disrupt + 1
    /\ fresh' = [fresh EXCEPT ![r] = FALSE]
    /\ UNCHANGED <<val, files, passes, pc, pend, base0, appliedEv, mark, other, uidx, redone>> /\ UNCHANGED <<hide, hideEv>>

\* D43: a fix pass hides a row (rule duplicate / template / stale) on its current evidence; the sidecar keeps the hide
HideApply(r) ==
    /\ pc = "run" /\ pend.stage = "none" /\ ~hide[r]
    /\ hide' = [hide EXCEPT ![r] = TRUE] /\ hideEv' = [hideEv EXCEPT ![r] = ev[r]]
    /\ UNCHANGED <<val, ev, files, passes, pc, pend, base0, appliedEv, mark, other, uidx, redone, disrupt, fresh>>

\* D43: a reconcile rewrites the row (`commitments apply` derives its flags again, dropping the hide; `moved`: it also writes
\* another value in a column the same correction set), then re-applies the stored corrections
Reconcile(r, moved) ==
    /\ disrupt < MaxDisrupt /\ pend.stage = "none" /\ pc # "undoing"
    /\ hide' = [hide EXCEPT ![r] = IF HideOnEvidence THEN hideEv[r] # None /\ hideEv[r] = ev[r]
                                    ELSE hideEv[r] # None /\ ~moved]
    /\ fresh' = [fresh EXCEPT ![r] = TRUE] /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<val, ev, files, passes, pc, pend, base0, appliedEv, mark, other, uidx, redone, hideEv>>

Auto == PassStart \/ PassEnd \/ EndRun \/ NewRun \/ UndoStep

Next ==
    \/ Auto \/ PassCrash \/ PersonUndo
    \/ \E r \in Rows, v \in Vals : OtherWrite(r, v)
    \/ \E r \in Rows, e \in Evid : NewEvidence(r, e)
    \/ \E r \in Rows : HideApply(r)
    \/ \E r \in Rows, m \in BOOLEAN : Reconcile(r, m)

Spec == Init /\ [][Next]_vars /\ WF_vars(Auto)

-----------------------------------------------------------------------------
\* apply then undo gives back exactly the rows before the run (when nobody else wrote them meanwhile)
UndoRestores == (pc = "undone" /\ \A r \in Rows : other[r] = None) => val = base0

\* an undo never throws away a later write by someone else
LaterWriteKept == pc = "undone" => \A r \in Rows : other[r] # None => val[r] = other[r]

\* an automatic pass never re-does what a person undid while its evidence is unchanged
PersonUndoSticks == ~redone

\* D43: after a reconcile, a hide the sidecar holds on the row's current evidence is on the row (a reconcile does not show a
\* hidden copy, whatever other column it wrote)
HideSurvivesReconcile == \A r \in Rows : (fresh[r] /\ hideEv[r] # None /\ hideEv[r] = ev[r]) => hide[r]

\* D43: once a reconcile has run on new evidence, the row carries no hide decided on the old evidence (the plan weighs it again)
StaleHideDropped == \A r \in Rows : (hide[r] /\ fresh[r]) => hideEv[r] = ev[r]

\* re-planning converges: eventually the plan stays empty
Converges == <>[](PlanRows = {})

=============================================================================
