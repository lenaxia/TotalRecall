# RESULTS

TLC 2.19 (tla2tools.jar of release v1.7.4), 2 workers, JDK 17, `run_tlc.sh --all` (one model at a time). State counts of a model that stops at a violation vary a little between runs (the workers interleave). `states` = distinct states found (for a model
that stops at a violation: up to the counterexample). `verdict`: PASS when TLC's outcome matches the expectation in
`models.tsv` (no error for `ok`; the named property violated for `violate:`).

**84 of 84 models meet their expectation.** (D47: the 15 PullWatermarks models re-run with JDK 21 after the OwnerWarned change; wp-d55 (D56): the 9 WorkQueue models re-run with JDK 21 after the `RedoRequeues` guard; the other modules are unchanged.)

## DailyRun

WP12 (D09-D11) re-run, 2026-12-31, JDK 21, TLC_MAX_LOAD=16: every DailyRun model meets its expectation (`asis_takeover` renamed
`m_atomictakeover`, `asis_choose` renamed `m_choose`: the build judges, removes and creates the run lock and chooses resume or new
under the guard `out/.daily.lock.guard`; the base config, guards on, describes the build).

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `DailyRun.cfg` | (base: every guard on) | ok | PASS | 592631 | 50s | no error |
| `DailyRun_m_atomictakeover.cfg` | AtomicTakeover=FALSE | violate:SingleSession | PASS | 14368 | 00s | Invariant SingleSession is violated. |
| `DailyRun_m_choose.cfg` | ChooseUnderLock=FALSE | violate:OneOpenRun | PASS | 1253 | 00s | Invariant OneOpenRun is violated. |
| `DailyRun_assume_longphase.cfg` | StaleOnlyIfDead=FALSE | violate:SingleSession | PASS | 1591 | 00s | Invariant SingleSession is violated. |
| `DailyRun_m_exclusive.cfg` | ExclusiveCreate=FALSE | violate:SingleSession | PASS | 98 | 00s | Invariant SingleSession is violated. |
| `DailyRun_m_checklock.cfg` | CheckLock=FALSE | ok | PASS | 592631 | 49s | no error |
| `DailyRun_m_takeover.cfg` | Takeover=FALSE | violate:EveryRunFinishes | PASS | 39025 | 03s | Temporal properties were violated. |
| `DailyRun_m_resume.cfg` | ResumeOpenRun=FALSE | violate:OneOpenRun | PASS | 975 | 00s | Invariant OneOpenRun is violated. |
| `DailyRun_m_keepphase.cfg` | ResumeKeepsPhase=FALSE | violate:PhaseMonotone | PASS | 1411 | 00s | Action property PhaseMonotone is violated. |
| `DailyRun_m_release.cfg` | ReleaseOnPrepFail=FALSE | violate:NoOrphanLock | PASS | 38 | 00s | Invariant NoOrphanLock is violated. |
| `DailyRun_m_reclaimown.cfg` | ReclaimOwn=FALSE | violate:NoWaitOnOwnLease | PASS | 22267 | 01s | Invariant NoWaitOnOwnLease is violated. |
| `DailyRun_m_pulllock.cfg` | PullLock=FALSE | violate:PullExclusive | PASS | 163 | 00s | Invariant PullExclusive is violated. |
| `DailyRun_v_deep.cfg` | MaxDisrupt=3 | ok | PASS | 2959203 | 24s | no error |

## Registry

WP08 (D04) re-run, 2026-12-31, JDK 17: every Registry model meets its expectation (`asis_torntail` renamed `m_torntail`: the build
now moves a torn tail aside before appending; the base config, guard on, describes the build).

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `Registry.cfg` | (base: every guard on) | ok | PASS | 151263 | 04s | no error |
| `Registry_m_orderguard.cfg` | OrderGuard=FALSE | violate:ReplayEqualsLive | PASS | 3052 | 00s | Invariant ReplayEqualsLive is violated. |
| `Registry_m_readsets.cfg` | DepsReadSets=FALSE | violate:ReplayEqualsLive | PASS | 3851 | 00s | Invariant ReplayEqualsLive is violated. |
| `Registry_m_undorevert.cfg` | NoUndoOfRevert=FALSE | violate:ReplayEqualsLive | PASS | 37672 | 01s | Invariant ReplayEqualsLive is violated. |
| `Registry_m_rollback.cfg` | RollbackLog=FALSE | violate:ReplayEqualsLive | PASS | 30 | 00s | Invariant ReplayEqualsLive is violated. |
| `Registry_m_seed.cfg` | SeedOnOpen=FALSE | violate:ReplayEqualsLive | PASS | 68 | 00s | Invariant ReplayEqualsLive is violated. |
| `Registry_m_torntail.cfg` | RepairTornTail=FALSE | violate:CommittedLinesKept | PASS | 433 | 00s | Invariant CommittedLinesKept is violated. |
| `Registry_v_deep.cfg` | MaxEvents=5 | ok | PASS | 1527387 | 15s | no error |

## WorkQueue

wp-d55 (D56) re-run, 2027-01-01, JDK 21, TLC_MAX_LOAD=16: every WorkQueue model meets its expectation; new mutant `m_redorequeues`
(a redo leaves its work item `submitted`, the build before D56).

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `WorkQueue.cfg` | (base: every guard on) | ok | PASS | 189305 | 09s | no error |
| `WorkQueue_m_nolock.cfg` | SubmitUnderLock=FALSE | violate:AtMostOneAnswer | PASS | 944 | 00s | Invariant AtMostOneAnswer is violated. |
| `WorkQueue_m_supersede.cfg` | Supersede=FALSE | violate:SingleAccepted | PASS | 2263 | 00s | Invariant SingleAccepted is violated. |
| `WorkQueue_m_checklease.cfg` | CheckLease=FALSE | violate:AcceptedFromLiveLease | PASS | 163 | 00s | Invariant AcceptedFromLiveLease is violated. |
| `WorkQueue_m_checktoken.cfg` | CheckToken=FALSE | violate:NoStaleAnswer | PASS | 993 | 00s | Invariant NoStaleAnswer is violated. |
| `WorkQueue_m_unique.cfg` | UniqueActiveLease=FALSE | ok | PASS | 4000889 | 03min 12s | no error |
| `WorkQueue_m_expirereturns.cfg` | ExpireReturnsItem=FALSE | violate:AllAnswered | PASS | 26217 | 01s | Temporal properties were violated. |
| `WorkQueue_m_redorequeues.cfg` | RedoRequeues=FALSE | violate:AllAnswered | PASS | 15467 | 01s | Temporal properties were violated. |
| `WorkQueue_v_deep.cfg` | MaxDisrupt=3 | ok | PASS | 1320765 | 17s | no error |

## RunStateFile

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `RunStateFile.cfg` | (base: every guard on) | ok | PASS | 6493 | 01s | no error |
| `RunStateFile_m_merge.cfg` | MergeOnSave=FALSE | violate:NoLostItem | PASS | 739 | 00s | Invariant NoLostItem is violated. |
| `RunStateFile_m_lock.cfg` | LockOnSave=FALSE | violate:NoLostItem | PASS | 809 | 00s | Invariant NoLostItem is violated. |
| `RunStateFile_m_atomic.cfg` | AtomicReplace=FALSE | violate:NeverTorn | PASS | 76 | 00s | Invariant NeverTorn is violated. |
| `RunStateFile_m_atomic_live.cfg` | AtomicReplace=FALSE | violate:AllSaved | PASS | 6693 | 00s | Temporal properties were violated. |
| `RunStateFile_m_claim.cfg` | ClaimStem=FALSE | violate:DistinctStems | PASS | 50 | 00s | Invariant DistinctStems is violated. |

## PullWatermarks

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `PullWatermarks.cfg` | (base: every guard on) | ok | PASS | 52221 | 04s | no error |
| `PullWatermarks_m_lv3.cfg` | AdapterSkipsDecided=FALSE,LV3=FALSE | violate:AllHandled | PASS | 60941 | 02s | Temporal properties were violated. |
| `PullWatermarks_asis_adapterskip.cfg` | AdapterSkipsDecided=FALSE | violate:AllHandled | PASS | 18873 | 01s | Temporal properties were violated. |
| `PullWatermarks_asis_adaptertrunc.cfg` | KeepAdapterTruncated=FALSE | violate:NoItemBehindMark | PASS | 170 | 00s | Invariant NoItemBehindMark is violated. |
| `PullWatermarks_asis_alllisted.cfg` | AllListedDecided=FALSE | violate:NoItemBehindMark | PASS | 3101 | 00s | Invariant NoItemBehindMark is violated. |
| `PullWatermarks_m_pastdecided.cfg` | MarkPastDecided=FALSE | ok | PASS | 52221 | 04s | no error |
| `PullWatermarks_m_neverback.cfg` | MarkNeverBack=FALSE,ItemLast<-BackLast,ItemVisible<-BackVisible | violate:MarkMonotone | PASS | 1434 | 00s | Action property MarkMonotone is violated. |
| `PullWatermarks_m_errorkeeps.cfg` | ErrorKeepsMark=FALSE | violate:NoItemBehindMark | PASS | 66 | 00s | Invariant NoItemBehindMark is violated. |
| `PullWatermarks_assume_lag.cfg` | ItemVisible<-LagVisible | violate:NoItemBehindMark | PASS | 1311 | 00s | Invariant NoItemBehindMark is violated. |
| `PullWatermarks_m_lv3_only.cfg` | LV3=FALSE | ok | PASS | 52221 | 03s | no error |
| `PullWatermarks_v_limit1.cfg` | Limit=1,AdapterCap=2 | ok | PASS | 52221 | 04s | no error |
| `PullWatermarks_v_back.cfg` | ItemLast<-BackLast,ItemVisible<-BackVisible | ok | PASS | 20981 | 02s | no error |
| `PullWatermarks_asis_reoffer.cfg` | Reoffer=FALSE | violate:OwnerWarned | PASS | 38237 | 02s | Temporal properties were violated. |
| `PullWatermarks_asis_reofferwindow.cfg` | ReofferWindow=FALSE | violate:OwnerWarned | PASS | 51667 | 03s | Temporal properties were violated. |
| `PullWatermarks_v_noowner.cfg` | OwnerItems={} | ok | PASS | 58714 | 04s | no error |

## CacheCoherence

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `CacheCoherence.cfg` | (base: every guard on) | ok | PASS | 25026 | 01s | no error |
| `CacheCoherence_asis_st1.cfg` | KeyHasContent=FALSE,KeyHasCounters=FALSE | violate:FreshAnswers | PASS | 651 | 00s | Invariant FreshAnswers is violated. |
| `CacheCoherence_m_content_only.cfg` | KeyHasContent=FALSE | ok | PASS | 25026 | 01s | no error |
| `CacheCoherence_asis_mw1.cfg` | KeyHasWorkspace=FALSE | violate:FreshAnswers | PASS | 313 | 00s | Invariant FreshAnswers is violated. |
| `CacheCoherence_m_postcheck.cfg` | PostCheck=FALSE,KeyHasCounters=FALSE | violate:FreshAnswers | PASS | 1266 | 00s | Invariant FreshAnswers is violated. |
| `CacheCoherence_m_postcheck_only.cfg` | PostCheck=FALSE | ok | PASS | 33434 | 01s | no error |
| `CacheCoherence_m_counters.cfg` | KeyHasCounters=FALSE | violate:FreshAnswers | PASS | 1323 | 00s | Invariant FreshAnswers is violated. |
| `CacheCoherence_asis_lv1.cfg` | SeedSkipsNoOp=FALSE | violate:NoOpKeepsKey | PASS | 7 | 00s | Action property NoOpKeepsKey is violated. |

## WalOpen

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `WalOpen.cfg` | (base: every guard on) | ok | PASS | 82150 | 02s | no error |
| `WalOpen_asis_rc38.cfg` | ReopenCheck=FALSE,PostValidate=FALSE | violate:NoTornRead | PASS | 309 | 00s | Invariant NoTornRead is violated. |
| `WalOpen_m_postvalidate.cfg` | PostValidate=FALSE | violate:NoTornRead | PASS | 612 | 00s | Invariant NoTornRead is violated. |
| `WalOpen_m_postvalidate_fresh.cfg` | PostValidate=FALSE | violate:FreshRead | PASS | 625 | 00s | Invariant FreshRead is violated. |
| `WalOpen_m_inode.cfg` | CheckInode=FALSE | violate:FreshRead | PASS | 593 | 00s | Invariant FreshRead is violated. |
| `WalOpen_m_unit.cfg` | UnitOnRo=FALSE | violate:UnitConsistent | PASS | 711 | 00s | Invariant UnitConsistent is violated. |
| `WalOpen_m_reopen.cfg` | ReopenCheck=FALSE | violate:FreshRead | PASS | 1685 | 00s | Invariant FreshRead is violated. |

## IncrementalIngest

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `IncrementalIngest.cfg` | (base: every guard on) | ok | PASS | 1118291 | 21s | no error |
| `IncrementalIngest_m_putlock.cfg` | PutLock=FALSE | violate:FilesAgree | PASS | 4558 | 00s | Invariant FilesAgree is violated. |
| `IncrementalIngest_m_archorder.cfg` | ArchiveBeforeManifest=FALSE | violate:FilesAgree | PASS | 67 | 00s | Invariant FilesAgree is violated. |
| `IncrementalIngest_m_fileundo.cfg` | FileUndo=FALSE | violate:FilesAgree | PASS | 83 | 00s | Invariant FilesAgree is violated. |
| `IncrementalIngest_m_fileundo_ghost.cfg` | FileUndo=FALSE | violate:NoGhostRevision | PASS | 849 | 00s | Invariant NoGhostRevision is violated. |
| `IncrementalIngest_m_heal.cfg` | HealOnOpen=FALSE | violate:FilesAgree | PASS | 201 | 00s | Invariant FilesAgree is violated. |
| `IncrementalIngest_m_sametext.cfg` | SameTextNoOp=FALSE | violate:NoDuplicateRevision | PASS | 6652 | 00s | Invariant NoDuplicateRevision is violated. |
| `IncrementalIngest_m_onetx.cfg` | ApplyInOneTx=FALSE | violate:OneRevisionRows | PASS | 281 | 00s | Invariant OneRevisionRows is violated. |
| `IncrementalIngest_m_catalog.cfg` | CatalogFromDb=FALSE | violate:CatalogConsistent | PASS | 72 | 00s | Invariant CatalogConsistent is violated. |
| `IncrementalIngest_v_deep.cfg` | MaxDisrupt=3 | ok | PASS | 12238335 | 03min 23s | no error |

## UndoComposition

| config | changes | expect | verdict | states | time | TLC says |
|---|---|---|---|---|---|---|
| `UndoComposition.cfg` | (base: every guard on) | ok | PASS | 4531 | 00s | no error |
| `UndoComposition_asis_fr2.cfg` | DropNoOp=FALSE,CancelRows={r2} | violate:Converges | PASS | 9284 | 01s | Temporal properties were violated. |
| `UndoComposition_v_cancel.cfg` | CancelRows={r2} | ok | PASS | 1817 | 00s | no error |
| `UndoComposition_assume_fixpoint.cfg` | Toggle=TRUE | violate:Converges | PASS | 12265 | 01s | Temporal properties were violated. |
| `UndoComposition_m_newestfirst.cfg` | NewestFirst=FALSE | violate:UndoRestores | PASS | 1956 | 00s | Invariant UndoRestores is violated. |
| `UndoComposition_m_undofilefirst.cfg` | UndoFileFirst=FALSE | violate:UndoRestores | PASS | 663 | 00s | Invariant UndoRestores is violated. |
| `UndoComposition_asis_sg3.cfg` | StickyUndo=FALSE | violate:PersonUndoSticks | PASS | 750 | 00s | Invariant PersonUndoSticks is violated. |
| `UndoComposition_m_undocheck.cfg` | UndoChecksCurrent=FALSE | violate:LaterWriteKept | PASS | 181 | 00s | Invariant LaterWriteKept is violated. |

