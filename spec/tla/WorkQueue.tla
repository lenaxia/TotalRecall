------------------------------ MODULE WorkQueue ------------------------------
(***************************************************************************)
(* The work queue of model steps: work items, leases, submissions.          *)
(*                                                                         *)
(* One document has NSteps steps answered in order; the passes files are   *)
(* the truth (`cursor` = steps answered). A work item is (document, step); *)
(* a worker leases the current step's item, answers it and submits:        *)
(*   check  - the lease is live and the caller's, the item is leased, the  *)
(*            step is still the current one, the step token is current;    *)
(*   write  - the answer goes into the passes files (the step moves on);   *)
(*   commit - the accepted response row, lease released, item submitted.   *)
(* A lapsed lease returns its item to the pool (attempts + 1, needs        *)
(* attention at the cap; a person requeues it). A restarted worker gets    *)
(* its own live leases back (reclaim_own). A person may reopen the last    *)
(* answered step (redo): its token changes. The answer of a crash between  *)
(* write and commit is found again by the same lease's retry.              *)
(* SubmitUnderLock: check..commit run under one writer lock (and lapsed    *)
(* leases are settled under it too).                                       *)
(* The work item of a step has no redo generation: a redo reopens the SAME *)
(* item, and its earlier accepted row stays until a new answer is          *)
(* accepted. Supersede: that acceptance marks every earlier accepted row   *)
(* of the item superseded (D34), so one live accepted row per step.        *)
(* RedoRequeues: the redo also puts the reopened step's item back into the *)
(* pool (D56). A `NextItem` takes only an item in the pool: the daily      *)
(* offers a document to its extractors only when `tasks.status` counts a   *)
(* pending item, so a reopened item left `submitted` is never offered.     *)
(* `Requeue` is a person's `tasks.requeue` or a second `tks agent redo` of *)
(* the same document (D56: it requeues a needs_attention item too).        *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Workers, NoWorker,
    NSteps, MaxLeases, MaxAttempts, MaxDisrupt, MaxRedo,
    \* guards (TRUE in the design)
    CheckLease,         \* a submission is refused unless its lease is live and the caller's
    CheckToken,         \* a submission whose step token is not the current one is refused
    UniqueActiveLease,  \* at most one live lease per item
    SubmitUnderLock,    \* check, write and commit of a submission hold one writer lock
    ExpireReturnsItem,  \* a lapsed lease puts its item back into the pool
    Supersede,          \* accepting an answer supersedes the item's earlier accepted rows (D34)
    RedoRequeues        \* a redo puts the reopened step's work item back to pending, 0 attempts (D56)

ASSUME NoWorker \notin Workers

Steps == 1..NSteps
LeaseIds == 1..MaxLeases

VARIABLES
    cursor,     \* steps answered in the passes files
    epoch,      \* bumped by each redo; the step token is (step, epoch)
    written,    \* answers in the passes files: [step, ep (the token's epoch), cur (epoch when written), lease]
    accepted,   \* accepted response rows: [step, ep, lease, by, live (the lease was live at commit), sup (superseded)]
    lease,      \* [LeaseIds -> [st, item, ep, worker]]
    nextLease,
    istate,     \* [Steps -> "none"|"pending"|"leased"|"submitted"|"attention"]
    attempts,   \* [Steps -> Nat]
    wpc,        \* [Workers -> "idle"|"holding"|"checked"|"written"|"crashed"]
    wl,         \* [Workers -> 0..MaxLeases] the lease a worker submits with
    lock,       \* NoWorker or the worker inside check..commit
    disrupt

vars == <<cursor, epoch, written, accepted, lease, nextLease, istate, attempts, wpc, wl, lock, disrupt>>

Unused == [st |-> "unused", item |-> 0, ep |-> 0, worker |-> NoWorker]

Init ==
    /\ cursor = 0 /\ epoch = 0 /\ written = {} /\ accepted = {}
    /\ lease = [l \in LeaseIds |-> Unused] /\ nextLease = 1
    /\ istate = [k \in Steps |-> IF k = 1 THEN "pending" ELSE "none"]
    /\ attempts = [k \in Steps |-> 0]
    /\ wpc = [w \in Workers |-> "idle"] /\ wl = [w \in Workers |-> 0]
    /\ lock = NoWorker /\ disrupt = 0

TypeOK ==
    /\ cursor \in 0..NSteps /\ epoch \in 0..MaxRedo
    /\ nextLease \in 1..(MaxLeases + 1)
    /\ istate \in [Steps -> {"none", "pending", "leased", "submitted", "attention"}]
    /\ wpc \in [Workers -> {"idle", "holding", "checked", "written", "crashed"}]
    /\ lock \in Workers \cup {NoWorker}
    /\ disrupt \in 0..MaxDisrupt

LiveLeases(k) == {l \in LeaseIds : lease[l].st = "live" /\ lease[l].item = k}
Cur == cursor + 1
LockFree(w) == ~SubmitUnderLock \/ lock \in {NoWorker, w}

\* the accepted rows after a new accepted row `row` of step k: with Supersede, the item's earlier rows are superseded
Accept(k, row) ==
    {IF Supersede /\ a.step = k THEN [a EXCEPT !.sup = TRUE] ELSE a : a \in accepted} \cup {row}

-----------------------------------------------------------------------------
(* leasing *)

\* `next`: a worker that still holds a live lease of the current step gets it back with a fresh token (reclaim_own);
\* otherwise it leases the current step's item when the item is in the pool
NextItem(w) ==
    /\ wpc[w] = "idle" /\ Cur <= NSteps
    /\ LET own == {l \in LiveLeases(Cur) : lease[l].worker = w /\ istate[Cur] = "leased"} IN
       IF own # {}
         THEN \E l \in own :
                /\ lease' = [lease EXCEPT ![l].ep = epoch]
                /\ wl' = [wl EXCEPT ![w] = l] /\ wpc' = [wpc EXCEPT ![w] = "holding"]
                /\ UNCHANGED <<nextLease, istate>>
         ELSE /\ nextLease <= MaxLeases
              /\ istate[Cur] \in {"pending", "none"} \/ (~UniqueActiveLease /\ istate[Cur] = "leased")
              /\ lease' = [lease EXCEPT ![nextLease] = [st |-> "live", item |-> Cur, ep |-> epoch, worker |-> w]]
              /\ nextLease' = nextLease + 1
              /\ istate' = [istate EXCEPT ![Cur] = "leased"]
              /\ wl' = [wl EXCEPT ![w] = nextLease] /\ wpc' = [wpc EXCEPT ![w] = "holding"]
    /\ UNCHANGED <<cursor, epoch, written, accepted, attempts, lock, disrupt>>

Lapse(l) ==
    /\ lease' = [lease EXCEPT ![l].st = "expired"]
    /\ LET k == lease[l].item IN
       /\ attempts' = [attempts EXCEPT ![k] = @ + 1]
       /\ istate' = IF ExpireReturnsItem /\ istate[k] = "leased"
                      THEN [istate EXCEPT ![k] = IF attempts[k] + 1 >= MaxAttempts THEN "attention" ELSE "pending"]
                      ELSE istate

Holds(w, l) == wpc[w] \in {"holding", "checked", "written"} /\ wl[w] = l

\* a lease whose worker is gone (crashed, or moved on) lapses: fair
ExpireDead(l) ==
    /\ lease[l].st = "live" /\ ~\E w \in Workers : Holds(w, l)
    /\ LockFree(NoWorker) /\ Lapse(l)
    /\ UNCHANGED <<cursor, epoch, written, accepted, nextLease, wpc, wl, lock, disrupt>>

\* a timeout while the worker still works on it (a slow answer): a disruption
ExpireLive(l) ==
    /\ lease[l].st = "live" /\ (\E w \in Workers : Holds(w, l)) /\ disrupt < MaxDisrupt
    /\ LockFree(NoWorker) /\ Lapse(l) /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<cursor, epoch, written, accepted, nextLease, wpc, wl, lock>>

-----------------------------------------------------------------------------
(* submitting *)

Refuse(w) == /\ wpc' = [wpc EXCEPT ![w] = "idle"] /\ lock' = IF lock = w THEN NoWorker ELSE lock

Check(w) ==
    /\ wpc[w] = "holding" /\ LockFree(w)
    /\ LET l == wl[w]  k == lease[l].item IN
       IF CheckLease /\ ~(lease[l].st = "live" /\ lease[l].worker = w /\ istate[k] = "leased")
         THEN /\ Refuse(w) /\ UNCHANGED <<cursor, written, accepted, lease, istate, attempts, disrupt>>     \* LEASE_EXPIRED / LEASE_MISMATCH
       ELSE IF cursor >= k
         THEN \* the step was answered: QF-6 recovery when this lease wrote it and no row was accepted, else refused
              /\ IF (\E a \in written : a.lease = l /\ a.step = k) /\ ~\E a \in accepted : a.step = k /\ a.ep = lease[l].ep
                   THEN accepted' = Accept(k, [step |-> k, ep |-> lease[l].ep, lease |-> l, by |-> w,
                                               live |-> lease[l].st = "live", sup |-> FALSE])
                   ELSE UNCHANGED accepted
              /\ lease' = IF lease[l].st = "live" THEN [lease EXCEPT ![l].st = "released"] ELSE lease
              /\ istate' = [istate EXCEPT ![k] = "submitted"]
              /\ Refuse(w) /\ UNCHANGED <<cursor, written, attempts, disrupt>>
       ELSE IF CheckToken /\ lease[l].ep # epoch
         THEN /\ Refuse(w) /\ UNCHANGED <<cursor, written, accepted, lease, istate, attempts, disrupt>>     \* STEP_TOKEN_MISMATCH
       ELSE \/ /\ wpc' = [wpc EXCEPT ![w] = "checked"]
               /\ lock' = IF SubmitUnderLock THEN w ELSE lock
               /\ UNCHANGED <<cursor, written, accepted, lease, istate, attempts, disrupt>>
            \/ \* the answer does not validate (malformed): in band, attempts + 1, the lease stays
               /\ disrupt < MaxDisrupt /\ disrupt' = disrupt + 1
               /\ attempts' = [attempts EXCEPT ![k] = @ + 1]
               /\ IF attempts[k] + 1 >= MaxAttempts
                    THEN /\ istate' = [istate EXCEPT ![k] = "attention"]
                         /\ lease' = [lease EXCEPT ![l].st = "released"]
                         /\ Refuse(w)
                    ELSE /\ UNCHANGED <<istate, lease, wpc>>
                         /\ lock' = IF lock = w THEN NoWorker ELSE lock
               /\ UNCHANGED <<cursor, written, accepted>>
    /\ UNCHANGED <<epoch, nextLease, wl>>

Write(w) ==
    /\ wpc[w] = "checked"
    /\ LET l == wl[w]  k == lease[l].item IN
       \/ /\ written' = written \cup {[step |-> k, ep |-> lease[l].ep, cur |-> epoch, lease |-> l]}
          /\ cursor' = IF cursor < k THEN k ELSE cursor
          /\ istate' = IF k < NSteps /\ istate[k + 1] = "none" THEN [istate EXCEPT ![k + 1] = "pending"] ELSE istate
          /\ wpc' = [wpc EXCEPT ![w] = "written"]
          /\ UNCHANGED <<lock, disrupt>>
       \/ \* disk full: nothing is written, the call fails, the worker tries again
          /\ disrupt < MaxDisrupt /\ disrupt' = disrupt + 1
          /\ wpc' = [wpc EXCEPT ![w] = "holding"]
          /\ lock' = IF lock = w THEN NoWorker ELSE lock
          /\ UNCHANGED <<written, cursor, istate>>
    /\ UNCHANGED <<epoch, accepted, lease, nextLease, attempts, wl>>

Commit(w) ==
    /\ wpc[w] = "written"
    /\ LET l == wl[w]  k == lease[l].item IN
       /\ accepted' = Accept(k, [step |-> k, ep |-> lease[l].ep, lease |-> l, by |-> w,
                                  live |-> lease[l].st = "live", sup |-> FALSE])
       /\ lease' = IF lease[l].st = "live" THEN [lease EXCEPT ![l].st = "released"] ELSE lease
       /\ istate' = [istate EXCEPT ![k] = "submitted"]
    /\ wpc' = [wpc EXCEPT ![w] = "idle"]
    /\ lock' = IF lock = w THEN NoWorker ELSE lock
    /\ UNCHANGED <<cursor, epoch, written, nextLease, attempts, wl, disrupt>>

-----------------------------------------------------------------------------
(* failures, duplicates, people *)

\* the worker dies; the kernel drops its lock
Crash(w) ==
    /\ wpc[w] \in {"holding", "checked", "written"} /\ disrupt < MaxDisrupt
    /\ wpc' = [wpc EXCEPT ![w] = "crashed"] /\ disrupt' = disrupt + 1
    /\ lock' = IF lock = w THEN NoWorker ELSE lock
    /\ UNCHANGED <<cursor, epoch, written, accepted, lease, nextLease, istate, attempts, wl>>

\* the same worker id starts again (crash resume)
Restart(w) ==
    /\ wpc[w] = "crashed"
    /\ wpc' = [wpc EXCEPT ![w] = "idle"]
    /\ UNCHANGED <<cursor, epoch, written, accepted, lease, nextLease, istate, attempts, wl, lock, disrupt>>

\* a submission sent again (its answer was lost, or a retry after a timeout): the same lease id
Resend(w) ==
    /\ wpc[w] = "idle" /\ wl[w] # 0 /\ disrupt < MaxDisrupt
    /\ wpc' = [wpc EXCEPT ![w] = "holding"] /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<cursor, epoch, written, accepted, lease, nextLease, istate, attempts, wl, lock>>

\* a submission naming another worker's lease (a stale or crossed message)
CrossLease(w) ==
    /\ wpc[w] = "idle" /\ disrupt < MaxDisrupt
    /\ \E l \in LeaseIds : lease[l].st = "live" /\ lease[l].worker # w
                          /\ wl' = [wl EXCEPT ![w] = l]
    /\ wpc' = [wpc EXCEPT ![w] = "holding"] /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<cursor, epoch, written, accepted, lease, nextLease, istate, attempts, lock>>

\* a person reopens the last answered step (redo): it is asked again, under a new token; the item is the same one (no redo
\* generation in its id) and its accepted row is left as it is. With RedoRequeues the item goes back to the pool (D56); without
\* it (the build before D56) it stays `submitted`, so no worker is offered the step
Redo ==
    /\ cursor >= 1 /\ epoch < MaxRedo /\ lock = NoWorker
    /\ cursor' = cursor - 1 /\ epoch' = epoch + 1
    /\ istate' = IF RedoRequeues THEN [istate EXCEPT ![cursor] = "pending"] ELSE istate
    /\ attempts' = IF RedoRequeues THEN [attempts EXCEPT ![cursor] = 0] ELSE attempts
    /\ UNCHANGED <<written, accepted, lease, nextLease, wpc, wl, lock, disrupt>>

\* a person puts an item that needs attention back into the pool
Requeue(k) ==
    /\ istate[k] = "attention" /\ k = Cur
    /\ istate' = [istate EXCEPT ![k] = "pending"] /\ attempts' = [attempts EXCEPT ![k] = 0]
    /\ UNCHANGED <<cursor, epoch, written, accepted, lease, nextLease, wpc, wl, lock, disrupt>>

Work(w) == NextItem(w) \/ Check(w) \/ Write(w) \/ Commit(w) \/ Restart(w)

Next ==
    \/ \E w \in Workers : Work(w) \/ Crash(w) \/ Resend(w) \/ CrossLease(w)
    \/ \E l \in LeaseIds : ExpireDead(l) \/ ExpireLive(l)
    \/ Redo \/ \E k \in Steps : Requeue(k)

Fairness ==
    /\ \A w \in Workers : WF_vars(Work(w))
    /\ \A l \in LeaseIds : WF_vars(ExpireDead(l))
    /\ \A k \in Steps : WF_vars(Requeue(k))

Spec == Init /\ [][Next]_vars /\ Fairness

-----------------------------------------------------------------------------
(* properties *)

\* the passes files hold at most one answer per step and token
AtMostOneAnswer ==
    \A k \in Steps, e \in 0..MaxRedo : Cardinality({a \in written : a.step = k /\ a.ep = e}) <= 1

\* at most one accepted submission per step and token
AtMostOneAccepted ==
    \A k \in Steps, e \in 0..MaxRedo : Cardinality({a \in accepted : a.step = k /\ a.ep = e}) <= 1

\* D34: at most one live (not superseded) accepted row per step, across redos
SingleAccepted ==
    \A k \in Steps : Cardinality({a \in accepted : a.step = k /\ ~a.sup}) <= 1

\* a step that has an accepted row keeps one live accepted row (a redo without a new accepted answer keeps the old one)
KeepsOneAccepted ==
    \A k \in Steps : (\E a \in accepted : a.step = k) => (\E a \in accepted : a.step = k /\ ~a.sup)

\* an accepted submission came from the live lease of the worker that held it (stale and cross-lease ones are refused)
AcceptedFromLiveLease == \A a \in accepted : a.live /\ lease[a.lease].worker = a.by

\* an answer written to the passes files was asked under the current token (a reopened step is not answered with the old one)
NoStaleAnswer == \A a \in written : a.ep = a.cur

\* nothing is lost: every step is eventually answered (or the bounded lease ids run out)
AllAnswered == <>[](cursor = NSteps) \/ <>(nextLease > MaxLeases)

=============================================================================
