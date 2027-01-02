# RESULTS

TLC 2.19 (tla2tools.jar of release v1.7.4), 2 workers, `run_tlc.sh --all` (one model at a time). State counts of a model that
stops at a violation vary a little between runs (the workers interleave). `states` = distinct states found (for a model
that stops at a violation: up to the counterexample). `verdict`: PASS when TLC's outcome matches the expectation in
`models.tsv` (no error for `ok`; the named property violated for `violate:`).

**92 of 92 models meet their expectation.** Full run of `run_tlc.sh --all`, 2027-01-01 (WP19), JDK 21, TLC_MAX_LOAD=16, one
model at a time. WP19 renamed the rows whose gap the build has closed from `asis_*` to `m_*` (PullWatermarks `m_adapterskip`,
`m_adaptertrunc`, `m_alllisted`, `m_reoffer`, `m_reofferwindow`; CacheCoherence `m_st1`, `m_mw1`, `m_lv1`; WalOpen `m_rc38`;
UndoComposition `m_fr2`), kept `UndoComposition_asis_sg3` (the post-pass commitment fixes still had no sticky undo), and added
`WorkQueue_m_nolock_accepted` and a `v_deep` variant for RunStateFile, PullWatermarks, CacheCoherence, WalOpen and
UndoComposition. D58 closed that gap (a person's undo of the commitment fixes is kept while the row's evidence is unchanged) and
renamed the row `UndoComposition_m_sg3`; the UndoComposition section below is from `run_tlc.sh --all --only UndoComposition`
on 2027-01-01 (D58, 9 of 9 PASS), the other sections are WP19's full run. D43 added the reconcile-versus-hide composition to
UndoComposition (guard `HideOnEvidence`, mutants `m_reconcilehide`, `m_reconcilestale`); its section below is from
`run_tlc.sh --all --only UndoComposition` on 2027-01-02 (D43, 11 of 11 PASS; the state counts of the older rows grew with the
two new actions).

## DailyRun

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `DailyRun.cfg` | (base: every guard on) | ok | PASS | 592631 | 49s | no error |
| `DailyRun_m_atomictakeover.cfg` | AtomicTakeover=FALSE | violate:SingleSession | PASS | 14313 | 00s | Invariant SingleSession is violated. |
| `DailyRun_m_choose.cfg` | ChooseUnderLock=FALSE | violate:OneOpenRun | PASS | 1268 | 00s | Invariant OneOpenRun is violated. |
| `DailyRun_assume_longphase.cfg` | StaleOnlyIfDead=FALSE | violate:SingleSession | PASS | 1737 | 00s | Invariant SingleSession is violated. |
| `DailyRun_m_exclusive.cfg` | ExclusiveCreate=FALSE | violate:SingleSession | PASS | 96 | 00s | Invariant SingleSession is violated. |
| `DailyRun_m_checklock.cfg` | CheckLock=FALSE | ok | PASS | 592631 | 49s | no error |
| `DailyRun_m_takeover.cfg` | Takeover=FALSE | violate:EveryRunFinishes | PASS | 37092 | 03s | Temporal properties were violated. |
| `DailyRun_m_resume.cfg` | ResumeOpenRun=FALSE | violate:OneOpenRun | PASS | 917 | 00s | Invariant OneOpenRun is violated. |
| `DailyRun_m_keepphase.cfg` | ResumeKeepsPhase=FALSE | violate:PhaseMonotone | PASS | 1546 | 00s | Action property PhaseMonotone is violated. |
| `DailyRun_m_release.cfg` | ReleaseOnPrepFail=FALSE | violate:NoOrphanLock | PASS | 38 | 00s | Invariant NoOrphanLock is violated. |
| `DailyRun_m_reclaimown.cfg` | ReclaimOwn=FALSE | violate:NoWaitOnOwnLease | PASS | 21631 | 01s | Invariant NoWaitOnOwnLease is violated. |
| `DailyRun_m_pulllock.cfg` | PullLock=FALSE | violate:PullExclusive | PASS | 160 | 00s | Invariant PullExclusive is violated. |
| `DailyRun_v_deep.cfg` | MaxDisrupt=3 | ok | PASS | 2959203 | 23s | no error |

## Registry

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `Registry.cfg` | (base: every guard on) | ok | PASS | 151263 | 02s | no error |
| `Registry_m_orderguard.cfg` | OrderGuard=FALSE | violate:ReplayEqualsLive | PASS | 2701 | 00s | Invariant ReplayEqualsLive is violated. |
| `Registry_m_readsets.cfg` | DepsReadSets=FALSE | violate:ReplayEqualsLive | PASS | 3709 | 00s | Invariant ReplayEqualsLive is violated. |
| `Registry_m_undorevert.cfg` | NoUndoOfRevert=FALSE | violate:ReplayEqualsLive | PASS | 38034 | 01s | Invariant ReplayEqualsLive is violated. |
| `Registry_m_rollback.cfg` | RollbackLog=FALSE | violate:ReplayEqualsLive | PASS | 32 | 00s | Invariant ReplayEqualsLive is violated. |
| `Registry_m_seed.cfg` | SeedOnOpen=FALSE | violate:ReplayEqualsLive | PASS | 75 | 00s | Invariant ReplayEqualsLive is violated. |
| `Registry_m_torntail.cfg` | RepairTornTail=FALSE | violate:CommittedLinesKept | PASS | 415 | 00s | Invariant CommittedLinesKept is violated. |
| `Registry_v_deep.cfg` | MaxEvents=5 | ok | PASS | 1527387 | 12s | no error |

## WorkQueue

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `WorkQueue.cfg` | (base: every guard on) | ok | PASS | 189305 | 08s | no error |
| `WorkQueue_m_nolock.cfg` | SubmitUnderLock=FALSE | violate:AtMostOneAnswer | PASS | 908 | 00s | Invariant AtMostOneAnswer is violated. |
| `WorkQueue_m_supersede.cfg` | Supersede=FALSE | violate:SingleAccepted | PASS | 2145 | 00s | Invariant SingleAccepted is violated. |
| `WorkQueue_m_checklease.cfg` | CheckLease=FALSE | violate:AcceptedFromLiveLease | PASS | 164 | 00s | Invariant AcceptedFromLiveLease is violated. |
| `WorkQueue_m_checktoken.cfg` | CheckToken=FALSE | violate:NoStaleAnswer | PASS | 940 | 00s | Invariant NoStaleAnswer is violated. |
| `WorkQueue_m_unique.cfg` | UniqueActiveLease=FALSE | ok | PASS | 4000889 | 03min 01s | no error |
| `WorkQueue_m_expirereturns.cfg` | ExpireReturnsItem=FALSE | violate:AllAnswered | PASS | 26217 | 01s | Temporal properties were violated. |
| `WorkQueue_m_redorequeues.cfg` | RedoRequeues=FALSE | violate:AllAnswered | PASS | 15467 | 01s | Temporal properties were violated. |
| `WorkQueue_m_nolock_accepted.cfg` | SubmitUnderLock=FALSE | violate:AtMostOneAccepted | PASS | 3789 | 00s | Invariant AtMostOneAccepted is violated. |
| `WorkQueue_v_deep.cfg` | MaxDisrupt=3 | ok | PASS | 1320765 | 15s | no error |

## RunStateFile

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `RunStateFile.cfg` | (base: every guard on) | ok | PASS | 6493 | 00s | no error |
| `RunStateFile_m_merge.cfg` | MergeOnSave=FALSE | violate:NoLostItem | PASS | 730 | 00s | Invariant NoLostItem is violated. |
| `RunStateFile_m_lock.cfg` | LockOnSave=FALSE | violate:NoLostItem | PASS | 821 | 00s | Invariant NoLostItem is violated. |
| `RunStateFile_m_atomic.cfg` | AtomicReplace=FALSE | violate:NeverTorn | PASS | 76 | 00s | Invariant NeverTorn is violated. |
| `RunStateFile_m_atomic_live.cfg` | AtomicReplace=FALSE | violate:AllSaved | PASS | 6693 | 00s | Temporal properties were violated. |
| `RunStateFile_m_claim.cfg` | ClaimStem=FALSE | violate:DistinctStems | PASS | 51 | 00s | Invariant DistinctStems is violated. |
| `RunStateFile_v_deep.cfg` | MaxDisrupt=3,Stems={1, 2, 3, 4, 5} | ok | PASS | 43220 | 01s | no error |

## PullWatermarks

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `PullWatermarks.cfg` | (base: every guard on) | ok | PASS | 52221 | 04s | no error |
| `PullWatermarks_m_lv3.cfg` | AdapterSkipsDecided=FALSE,LV3=FALSE | violate:AllHandled | PASS | 60941 | 02s | Temporal properties were violated. |
| `PullWatermarks_m_adapterskip.cfg` | AdapterSkipsDecided=FALSE | violate:AllHandled | PASS | 18873 | 01s | Temporal properties were violated. |
| `PullWatermarks_m_adaptertrunc.cfg` | KeepAdapterTruncated=FALSE | violate:NoItemBehindMark | PASS | 158 | 00s | Invariant NoItemBehindMark is violated. |
| `PullWatermarks_m_alllisted.cfg` | AllListedDecided=FALSE | violate:NoItemBehindMark | PASS | 3095 | 00s | Invariant NoItemBehindMark is violated. |
| `PullWatermarks_m_pastdecided.cfg` | MarkPastDecided=FALSE | ok | PASS | 52221 | 03s | no error |
| `PullWatermarks_m_neverback.cfg` | MarkNeverBack=FALSE,ItemLast<-BackLast,ItemVisible<-BackVisible | violate:MarkMonotone | PASS | 1491 | 00s | Action property MarkMonotone is violated. |
| `PullWatermarks_m_errorkeeps.cfg` | ErrorKeepsMark=FALSE | violate:NoItemBehindMark | PASS | 70 | 00s | Invariant NoItemBehindMark is violated. |
| `PullWatermarks_assume_lag.cfg` | ItemVisible<-LagVisible | violate:NoItemBehindMark | PASS | 1310 | 00s | Invariant NoItemBehindMark is violated. |
| `PullWatermarks_m_lv3_only.cfg` | LV3=FALSE | ok | PASS | 52221 | 03s | no error |
| `PullWatermarks_v_limit1.cfg` | Limit=1,AdapterCap=2 | ok | PASS | 52221 | 03s | no error |
| `PullWatermarks_v_back.cfg` | ItemLast<-BackLast,ItemVisible<-BackVisible | ok | PASS | 20981 | 02s | no error |
| `PullWatermarks_m_reoffer.cfg` | Reoffer=FALSE | violate:OwnerWarned | PASS | 38237 | 02s | Temporal properties were violated. |
| `PullWatermarks_m_reofferwindow.cfg` | ReofferWindow=FALSE | violate:OwnerWarned | PASS | 51667 | 02s | Temporal properties were violated. |
| `PullWatermarks_v_noowner.cfg` | OwnerItems={} | ok | PASS | 58714 | 04s | no error |
| `PullWatermarks_v_deep.cfg` | MaxDisrupt=3 | ok | PASS | 260068 | 18s | no error |

## CacheCoherence

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `CacheCoherence.cfg` | (base: every guard on) | ok | PASS | 25026 | 01s | no error |
| `CacheCoherence_m_st1.cfg` | KeyHasContent=FALSE,KeyHasCounters=FALSE | violate:FreshAnswers | PASS | 646 | 00s | Invariant FreshAnswers is violated. |
| `CacheCoherence_m_content_only.cfg` | KeyHasContent=FALSE | ok | PASS | 25026 | 01s | no error |
| `CacheCoherence_m_mw1.cfg` | KeyHasWorkspace=FALSE | violate:FreshAnswers | PASS | 328 | 00s | Invariant FreshAnswers is violated. |
| `CacheCoherence_m_postcheck.cfg` | PostCheck=FALSE,KeyHasCounters=FALSE | violate:FreshAnswers | PASS | 1290 | 00s | Invariant FreshAnswers is violated. |
| `CacheCoherence_m_postcheck_only.cfg` | PostCheck=FALSE | ok | PASS | 33434 | 01s | no error |
| `CacheCoherence_m_counters.cfg` | KeyHasCounters=FALSE | violate:FreshAnswers | PASS | 1321 | 00s | Invariant FreshAnswers is violated. |
| `CacheCoherence_m_lv1.cfg` | SeedSkipsNoOp=FALSE | violate:NoOpKeepsKey | PASS | 7 | 00s | Action property NoOpKeepsKey is violated. |
| `CacheCoherence_v_deep.cfg` | MaxWrites=4 | ok | PASS | 98167 | 03s | no error |

## WalOpen

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `WalOpen.cfg` | (base: every guard on) | ok | PASS | 82150 | 01s | no error |
| `WalOpen_m_rc38.cfg` | ReopenCheck=FALSE,PostValidate=FALSE | violate:NoTornRead | PASS | 309 | 00s | Invariant NoTornRead is violated. |
| `WalOpen_m_postvalidate.cfg` | PostValidate=FALSE | violate:NoTornRead | PASS | 521 | 00s | Invariant NoTornRead is violated. |
| `WalOpen_m_postvalidate_fresh.cfg` | PostValidate=FALSE | violate:FreshRead | PASS | 666 | 00s | Invariant FreshRead is violated. |
| `WalOpen_m_inode.cfg` | CheckInode=FALSE | violate:FreshRead | PASS | 538 | 00s | Invariant FreshRead is violated. |
| `WalOpen_m_unit.cfg` | UnitOnRo=FALSE | violate:UnitConsistent | PASS | 709 | 00s | Invariant UnitConsistent is violated. |
| `WalOpen_m_reopen.cfg` | ReopenCheck=FALSE | violate:FreshRead | PASS | 1726 | 00s | Invariant FreshRead is violated. |
| `WalOpen_v_deep.cfg` | MaxVer=4,MaxRestore=2 | ok | PASS | 9111876 | 46s | no error |

## IncrementalIngest

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `IncrementalIngest.cfg` | (base: every guard on) | ok | PASS | 1118291 | 17s | no error |
| `IncrementalIngest_m_putlock.cfg` | PutLock=FALSE | violate:FilesAgree | PASS | 4179 | 00s | Invariant FilesAgree is violated. |
| `IncrementalIngest_m_archorder.cfg` | ArchiveBeforeManifest=FALSE | violate:FilesAgree | PASS | 89 | 00s | Invariant FilesAgree is violated. |
| `IncrementalIngest_m_fileundo.cfg` | FileUndo=FALSE | violate:FilesAgree | PASS | 85 | 00s | Invariant FilesAgree is violated. |
| `IncrementalIngest_m_fileundo_ghost.cfg` | FileUndo=FALSE | violate:NoGhostRevision | PASS | 848 | 00s | Invariant NoGhostRevision is violated. |
| `IncrementalIngest_m_heal.cfg` | HealOnOpen=FALSE | violate:FilesAgree | PASS | 128 | 00s | Invariant FilesAgree is violated. |
| `IncrementalIngest_m_sametext.cfg` | SameTextNoOp=FALSE | violate:NoDuplicateRevision | PASS | 5105 | 00s | Invariant NoDuplicateRevision is violated. |
| `IncrementalIngest_m_onetx.cfg` | ApplyInOneTx=FALSE | violate:OneRevisionRows | PASS | 280 | 00s | Invariant OneRevisionRows is violated. |
| `IncrementalIngest_m_catalog.cfg` | CatalogFromDb=FALSE | violate:CatalogConsistent | PASS | 85 | 00s | Invariant CatalogConsistent is violated. |
| `IncrementalIngest_v_deep.cfg` | MaxDisrupt=3 | ok | PASS | 12238335 | 03min 00s | no error |

## UndoComposition

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `UndoComposition.cfg` | (base: every guard on) | ok | PASS | 31508 | 03s | no error |
| `UndoComposition_m_fr2.cfg` | DropNoOp=FALSE,CancelRows={r2} | violate:Converges | PASS | 64559 | 02s | Temporal properties were violated. |
| `UndoComposition_v_cancel.cfg` | CancelRows={r2} | ok | PASS | 12554 | 01s | no error |
| `UndoComposition_assume_fixpoint.cfg` | Toggle=TRUE | violate:Converges | PASS | 81487 | 03s | Temporal properties were violated. |
| `UndoComposition_m_newestfirst.cfg` | NewestFirst=FALSE | violate:UndoRestores | PASS | 8769 | 00s | Invariant UndoRestores is violated. |
| `UndoComposition_m_undofilefirst.cfg` | UndoFileFirst=FALSE | violate:UndoRestores | PASS | 2464 | 00s | Invariant UndoRestores is violated. |
| `UndoComposition_m_sg3.cfg` | StickyUndo=FALSE | violate:PersonUndoSticks | PASS | 3061 | 00s | Invariant PersonUndoSticks is violated. |
| `UndoComposition_m_undocheck.cfg` | UndoChecksCurrent=FALSE | violate:LaterWriteKept | PASS | 419 | 00s | Invariant LaterWriteKept is violated. |
| `UndoComposition_m_reconcilehide.cfg` | HideOnEvidence=FALSE | violate:HideSurvivesReconcile | PASS | 80 | 00s | Invariant HideSurvivesReconcile is violated. |
| `UndoComposition_m_reconcilestale.cfg` | HideOnEvidence=FALSE | violate:StaleHideDropped | PASS | 321 | 00s | Invariant StaleHideDropped is violated. |
| `UndoComposition_v_deep.cfg` | MaxDisrupt=4 | ok | PASS | 193383 | 07s | no error |
