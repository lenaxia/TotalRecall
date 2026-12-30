------------------------------ MODULE DailyRun ------------------------------
(***************************************************************************)
(* The daily run: begin / step commands / extract / finish, the run lock,  *)
(* the pull writer lock, the extractor lease, crash resume (reclaim_own).  *)
(*                                                                         *)
(* A session is one agent session running the daily commands. The run lock *)
(* is a file created exclusively; its content is the run id. Every command *)
(* checks that the lock names its run and touches it. A lock untouched for *)
(* the takeover age is "stale": the next begin removes it, creates its own *)
(* and resumes the open run with the same answerer ids. Writes of a step   *)
(* also hold the pull lock (a kernel lock: released when the process dies).*)
(* The extraction step leases one work item under the run's extractor id;  *)
(* a resumed session gets that lease back at once (reclaim_own).           *)
(*                                                                         *)
(* Each guard of the protocol is a BOOLEAN constant; the main cfg sets all *)
(* of them TRUE, each mutant cfg sets one FALSE.                           *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Sessions,        \* agent sessions that may run daily commands
    Runs,            \* run ids
    NoRun,           \* "no run" / "no lock file"
    NPhases,         \* steps of a run; step NPhases is finish, step NPhases-1 is the extraction
    MaxDisrupt,      \* bound on crashes, aborts, failed backups, lease timeouts, manual pulls
    \* guards (TRUE in the design)
    ExclusiveCreate,   \* the lock file is created exclusively (O_EXCL)
    AtomicTakeover,    \* a stale lock is removed only if it is still the file that was judged stale
    CheckLock,         \* every command checks that the lock names its run
    Takeover,          \* a stale lock is taken over at all
    ResumeOpenRun,     \* begin resumes the open run instead of starting a second one
    ChooseUnderLock,   \* the resume-or-new choice is checked again after the lock is taken
    ResumeKeepsPhase,  \* a resumed run continues from its recorded progress
    ReleaseOnPrepFail, \* a begin whose backup / check fails releases the lock it took
    ReclaimOwn,        \* a resumed session gets the leases of its own worker id back
    PullLock,          \* a step's write holds the pull writer lock
    \* environment assumption (TRUE in the design): only a dead holder's lock ages past the takeover age
    StaleOnlyIfDead

ASSUME NPhases >= 2 /\ NoRun \notin Runs

ExtractStep == NPhases - 1
FinishStep  == NPhases

VARIABLES
    lock,      \* NoRun or the run id the lock file names
    lockGen,   \* identity of the lock file (bumped on every create); what an atomic takeover compares
    stale,     \* the lock file is older than the takeover age
    status,    \* [Runs -> {"none","open","finished"}]
    phase,     \* [Runs -> 0..NPhases] steps done
    lease,     \* [Runs -> {"free","held","done"}] the extraction work item of the run
    pc,        \* [Sessions -> state]
    sr,        \* [Sessions -> Runs \cup {NoRun}] the run a session works on
    resumed,   \* [Sessions -> BOOLEAN]
    seenGen,   \* [Sessions -> Nat] the lock identity a begin judged stale
    myGen,     \* [Sessions -> Nat] the lock identity a session created
    tries,     \* [Sessions -> 0..2] create attempts of one begin
    pull,      \* "free" | "daily" | "manual" : the pull writer lock
    disrupt    \* disruptions used

vars == <<lock, lockGen, stale, status, phase, lease, pc, sr, resumed, seenGen, myGen, tries, pull, disrupt>>

PCs == {"idle", "try", "remove", "prep", "active", "write", "extract", "submit",
        "waitown", "crashed", "done", "failed"}

TypeOK ==
    /\ lock \in Runs \cup {NoRun}
    /\ lockGen \in Nat
    /\ stale \in BOOLEAN
    /\ status \in [Runs -> {"none", "open", "finished"}]
    /\ phase \in [Runs -> 0..NPhases]
    /\ lease \in [Runs -> {"free", "held", "done"}]
    /\ pc \in [Sessions -> PCs]
    /\ sr \in [Sessions -> Runs \cup {NoRun}]
    /\ resumed \in [Sessions -> BOOLEAN]
    /\ tries \in [Sessions -> 0..2]
    /\ pull \in {"free", "daily", "manual"}
    /\ disrupt \in 0..MaxDisrupt

Init ==
    /\ lock = NoRun /\ lockGen = 0 /\ stale = FALSE
    /\ status = [r \in Runs |-> "none"]
    /\ phase = [r \in Runs |-> 0]
    /\ lease = [r \in Runs |-> "free"]
    /\ pc = [s \in Sessions |-> "idle"]
    /\ sr = [s \in Sessions |-> NoRun]
    /\ resumed = [s \in Sessions |-> FALSE]
    /\ seenGen = [s \in Sessions |-> 0]
    /\ myGen = [s \in Sessions |-> 0]
    /\ tries = [s \in Sessions |-> 0]
    /\ pull = "free"
    /\ disrupt = 0

Live(s)   == pc[s] \notin {"idle", "crashed", "done", "failed"}
\* a session past begin, working on the run its lock names
Holder(s) == pc[s] \in {"prep", "active", "write", "extract", "submit", "waitown"} /\ sr[s] = lock
OpenRuns  == {r \in Runs : status[r] = "open"}

-----------------------------------------------------------------------------
(* begin: pick the run (resume the open one, else a new id), then take the lock *)
Begin(s) ==
    /\ pc[s] = "idle"
    /\ IF ResumeOpenRun /\ OpenRuns # {}
         THEN \E r \in OpenRuns :
                /\ sr' = [sr EXCEPT ![s] = r] /\ resumed' = [resumed EXCEPT ![s] = TRUE]
                /\ pc' = [pc EXCEPT ![s] = "try"]
         ELSE IF \E r \in Runs : status[r] = "none"
                THEN \E r \in {x \in Runs : status[x] = "none"} :
                       /\ sr' = [sr EXCEPT ![s] = r] /\ resumed' = [resumed EXCEPT ![s] = FALSE]
                       /\ pc' = [pc EXCEPT ![s] = "try"]
                ELSE /\ pc' = [pc EXCEPT ![s] = "done"] /\ UNCHANGED <<sr, resumed>>
    /\ tries' = [tries EXCEPT ![s] = 0]
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, lease, seenGen, myGen, pull, disrupt>>

\* one create attempt; on "exists" the content and age are read
Try(s) ==
    /\ pc[s] = "try"
    /\ IF (lock = NoRun \/ ~ExclusiveCreate) /\ ChooseUnderLock /\ resumed[s] /\ status[sr[s]] # "open"
         THEN \* the run it meant to resume finished meanwhile: give the lock back at once and stop
              /\ pc' = [pc EXCEPT ![s] = "done"]
              /\ UNCHANGED <<lock, lockGen, stale, phase, tries, myGen, sr, resumed, seenGen>>
       ELSE IF lock = NoRun \/ ~ExclusiveCreate
         THEN \* with ChooseUnderLock the resume-or-new choice is made again once the lock is held
              LET switch == ChooseUnderLock /\ ResumeOpenRun /\ OpenRuns # {} /\ ~resumed[s]
                  run    == IF ~switch THEN sr[s]
                            ELSE IF sr[s] \in OpenRuns THEN sr[s] ELSE CHOOSE r \in OpenRuns : TRUE
                  res    == resumed[s] \/ switch
              IN /\ lock' = run /\ lockGen' = lockGen + 1 /\ stale' = FALSE
                 /\ myGen' = [myGen EXCEPT ![s] = lockGen + 1]
                 /\ sr' = [sr EXCEPT ![s] = run] /\ resumed' = [resumed EXCEPT ![s] = res]
                 /\ pc' = [pc EXCEPT ![s] = IF res THEN "active" ELSE "prep"]
                 /\ phase' = IF res /\ ~ResumeKeepsPhase THEN [phase EXCEPT ![run] = 0] ELSE phase
                 /\ UNCHANGED <<seenGen, tries>>
         ELSE /\ IF stale /\ Takeover /\ tries[s] < 2
                   THEN /\ pc' = [pc EXCEPT ![s] = "remove"]
                        /\ seenGen' = [seenGen EXCEPT ![s] = lockGen]
                   ELSE /\ pc' = [pc EXCEPT ![s] = "done"]     \* exit 3: locked
                        /\ UNCHANGED seenGen
              /\ UNCHANGED <<lock, lockGen, stale, phase, tries, myGen, sr, resumed>>
    /\ UNCHANGED <<status, lease, pull, disrupt>>

\* remove the stale lock, then try to create again
Remove(s) ==
    /\ pc[s] = "remove"
    /\ IF ~AtomicTakeover \/ (lock # NoRun /\ lockGen = seenGen[s])
         THEN /\ lock' = NoRun /\ stale' = FALSE
         ELSE UNCHANGED <<lock, stale>>
    /\ tries' = [tries EXCEPT ![s] = @ + 1]
    /\ pc' = [pc EXCEPT ![s] = "try"]
    /\ UNCHANGED <<lockGen, status, phase, lease, sr, resumed, seenGen, myGen, pull, disrupt>>

\* the new run's directory, check and backup: success opens the run
PrepOk(s) ==
    /\ pc[s] = "prep"
    /\ status[sr[s]] = "none"
    /\ status' = [status EXCEPT ![sr[s]] = "open"]
    /\ phase' = [phase EXCEPT ![sr[s]] = 0]
    /\ pc' = [pc EXCEPT ![s] = "active"]
    /\ UNCHANGED <<lock, lockGen, stale, lease, sr, resumed, seenGen, myGen, tries, pull, disrupt>>

\* the run directory exists already (an id taken in the same second), or disk full / a failed check:
\* the run is not created
PrepFail(s) ==
    /\ pc[s] = "prep"
    /\ (status[sr[s]] = "none" => disrupt < MaxDisrupt)
    /\ lock' = IF ReleaseOnPrepFail /\ lock = sr[s] THEN NoRun ELSE lock
    /\ pc' = [pc EXCEPT ![s] = "failed"]
    /\ disrupt' = IF status[sr[s]] = "none" THEN disrupt + 1 ELSE disrupt
    /\ UNCHANGED <<lockGen, stale, status, phase, lease, sr, resumed, seenGen, myGen, tries, pull>>

-----------------------------------------------------------------------------
(* a step command: check the lock (and touch it), then write under the pull lock *)
Check(s) ==
    /\ pc[s] = "active"
    /\ sr[s] # NoRun /\ phase[sr[s]] < NPhases
    /\ IF ~CheckLock \/ lock = sr[s]
         THEN /\ stale' = IF lock = sr[s] THEN FALSE ELSE stale
              /\ IF phase[sr[s]] + 1 = ExtractStep
                   THEN /\ pc' = [pc EXCEPT ![s] = "extract"] /\ UNCHANGED pull
                   ELSE /\ (PullLock => pull = "free")
                        /\ pull' = IF PullLock THEN "daily" ELSE pull
                        /\ pc' = [pc EXCEPT ![s] = "write"]
         ELSE /\ pc' = [pc EXCEPT ![s] = "done"] /\ UNCHANGED <<stale, pull>>   \* refused: not this run's lock
    /\ UNCHANGED <<lock, lockGen, status, phase, lease, sr, resumed, seenGen, myGen, tries, disrupt>>

\* a command on a finished run is refused ("begin starts the next one"); the lock it took stays until it ages out
Refused(s) ==
    /\ pc[s] = "active" /\ sr[s] # NoRun /\ phase[sr[s]] = NPhases
    /\ pc' = [pc EXCEPT ![s] = "done"]
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, lease, sr, resumed, seenGen, myGen, tries, pull, disrupt>>

Write(s) ==
    /\ pc[s] = "write"
    /\ LET r == sr[s] IN
       IF phase[r] + 1 = FinishStep
         THEN /\ status' = [status EXCEPT ![r] = "finished"]
              /\ phase' = [phase EXCEPT ![r] = NPhases]
              /\ lock' = IF lock = r THEN NoRun ELSE lock
              /\ pc' = [pc EXCEPT ![s] = "done"]
         ELSE /\ phase' = [phase EXCEPT ![r] = @ + 1]
              /\ pc' = [pc EXCEPT ![s] = "active"]
              /\ UNCHANGED <<status, lock>>
    /\ pull' = IF PullLock /\ pull = "daily" THEN "free" ELSE pull
    /\ UNCHANGED <<lockGen, stale, lease, sr, resumed, seenGen, myGen, tries, disrupt>>

(* extraction: lease the run's item under the run's extractor id, answer it *)
Extract(s) ==
    /\ pc[s] = "extract"
    /\ LET r == sr[s] IN
       CASE lease[r] = "free" -> /\ lease' = [lease EXCEPT ![r] = "held"]
                                 /\ pc' = [pc EXCEPT ![s] = "submit"]
         [] lease[r] = "held" -> /\ pc' = [pc EXCEPT ![s] = IF ReclaimOwn THEN "submit" ELSE "waitown"]
                                 /\ UNCHANGED lease
         [] lease[r] = "done" -> /\ (PullLock => pull = "free")
                                 /\ pull' = IF PullLock THEN "daily" ELSE pull
                                 /\ pc' = [pc EXCEPT ![s] = "write"]
                                 /\ UNCHANGED lease
    /\ (lease[sr[s]] # "done" => UNCHANGED pull)
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, sr, resumed, seenGen, myGen, tries, disrupt>>

\* submit: accepted while the lease holds; a lapsed lease is refused and the item is leased again
Submit(s) ==
    /\ pc[s] = "submit"
    /\ LET r == sr[s] IN
       IF lease[r] = "held"
         THEN lease' = [lease EXCEPT ![r] = "done"]
         ELSE UNCHANGED lease
    /\ pc' = [pc EXCEPT ![s] = "extract"]
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, sr, resumed, seenGen, myGen, tries, pull, disrupt>>

\* without reclaim_own the session waits until its own old lease lapses
WaitOwn(s) ==
    /\ pc[s] = "waitown" /\ lease[sr[s]] # "held"
    /\ pc' = [pc EXCEPT ![s] = "extract"]
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, lease, sr, resumed, seenGen, myGen, tries, pull, disrupt>>

-----------------------------------------------------------------------------
(* failures and people *)
Crash(s) ==
    /\ Live(s) /\ disrupt < MaxDisrupt
    /\ pc' = [pc EXCEPT ![s] = "crashed"]
    /\ pull' = IF pc[s] = "write" /\ pull = "daily" THEN "free" ELSE pull   \* the kernel drops the flock
    /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, lease, sr, resumed, seenGen, myGen, tries>>

\* a person gives the run up: the lock goes, the run stays open (the next begin resumes it)
Abort(s) ==
    /\ pc[s] = "active" /\ disrupt < MaxDisrupt
    /\ lock' = IF lock = sr[s] THEN NoRun ELSE lock
    /\ pc' = [pc EXCEPT ![s] = "done"]
    /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<lockGen, stale, status, phase, lease, sr, resumed, seenGen, myGen, tries, pull>>

\* a new trigger or a person starts the session again
Restart(s) ==
    /\ pc[s] \in {"crashed", "done", "failed"}
    /\ pc' = [pc EXCEPT ![s] = "idle"]
    /\ sr' = [sr EXCEPT ![s] = NoRun]
    /\ resumed' = [resumed EXCEPT ![s] = FALSE]
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, lease, seenGen, myGen, tries, pull, disrupt>>

\* time passes: an untouched lock reaches the takeover age
AgeDead ==
    /\ lock # NoRun /\ ~stale
    /\ ~\E s \in Sessions : Holder(s)
    /\ stale' = TRUE
    /\ UNCHANGED <<lock, lockGen, status, phase, lease, pc, sr, resumed, seenGen, myGen, tries, pull, disrupt>>

\* a live holder that runs no daily command for the takeover age (a very long extraction phase)
AgeLive ==
    /\ ~StaleOnlyIfDead
    /\ lock # NoRun /\ ~stale /\ disrupt < MaxDisrupt
    /\ stale' = TRUE /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<lock, lockGen, status, phase, lease, pc, sr, resumed, seenGen, myGen, tries, pull>>

\* a lease lapses: a timeout while its holder works (a disruption), or the holder is gone
LeaseTimeout(r) ==
    /\ lease[r] = "held" /\ disrupt < MaxDisrupt
    /\ lease' = [lease EXCEPT ![r] = "free"] /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, pc, sr, resumed, seenGen, myGen, tries, pull>>

LeaseOrphanExpire(r) ==
    /\ lease[r] = "held"
    /\ ~\E s \in Sessions : sr[s] = r /\ pc[s] = "submit"
    /\ lease' = [lease EXCEPT ![r] = "free"]
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, pc, sr, resumed, seenGen, myGen, tries, pull, disrupt>>

\* a manual pull writes under the pull lock
PullStart ==
    /\ pull = "free" /\ disrupt < MaxDisrupt
    /\ pull' = "manual" /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, lease, pc, sr, resumed, seenGen, myGen, tries>>
PullEnd ==
    /\ pull = "manual" /\ pull' = "free"
    /\ UNCHANGED <<lock, lockGen, stale, status, phase, lease, pc, sr, resumed, seenGen, myGen, tries, disrupt>>

Progress(s) ==
    \/ Begin(s) \/ Try(s) \/ Remove(s) \/ PrepOk(s) \/ Check(s) \/ Refused(s) \/ Write(s)
    \/ Extract(s) \/ Submit(s) \/ WaitOwn(s) \/ Restart(s)

Next ==
    \/ \E s \in Sessions : Progress(s) \/ PrepFail(s) \/ Crash(s) \/ Abort(s)
    \/ AgeDead \/ AgeLive \/ PullStart \/ PullEnd
    \/ \E r \in Runs : LeaseTimeout(r) \/ LeaseOrphanExpire(r)

Fairness ==
    /\ \A s \in Sessions : WF_vars(Progress(s))
    /\ WF_vars(AgeDead) /\ WF_vars(PullEnd)
    /\ \A r \in Runs : WF_vars(LeaseOrphanExpire(r))

Spec == Init /\ [][Next]_vars /\ Fairness

-----------------------------------------------------------------------------
(* properties *)

\* at most one live session works on the run the lock names
SingleSession == Cardinality({s \in Sessions : Holder(s)}) <= 1

\* never two open runs: a crashed run is resumed, not raced
OneOpenRun == Cardinality(OpenRuns) <= 1

\* a begin that failed (its backup or check) leaves no lock behind; a crashed begin's lock ages out like a crashed run's
NoOrphanLock ==
    ~\E s \in Sessions : pc[s] = "failed" /\ lock # NoRun /\ lockGen = myGen[s]

\* a resumed session never waits for a lease its own worker id holds
NoWaitOnOwnLease == \A s \in Sessions : pc[s] # "waitown"

\* a manual pull and a daily step never write at once
PullExclusive == ~(pull = "manual" /\ \E s \in Sessions : pc[s] = "write")

\* progress of a run never goes back (a resume continues, it does not redo)
PhaseMonotone == [][\A r \in Runs : phase'[r] >= phase[r]]_vars

\* every run that was opened is finished (under the fairness above and bounded disruptions)
EveryRunFinishes == \A r \in Runs : (status[r] = "open") ~> (status[r] = "finished")

=============================================================================
