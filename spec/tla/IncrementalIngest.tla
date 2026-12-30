--------------------------- MODULE IncrementalIngest ---------------------------
(***************************************************************************)
(* Document revisions (documents.put) and the incremental apply of their   *)
(* extracted rows.                                                          *)
(*                                                                         *)
(* A put of a changed text makes revision N+1: it reads the manifest and   *)
(* the document's row, writes the revision archive, then the manifest (the *)
(* commit point of the file side), then the current text file, then        *)
(* commits the database rows. Any error restores every file it wrote to    *)
(* the bytes it saw before writing and rolls the database back. A crash    *)
(* leaves the files as they are; the next writable open heals a manifest   *)
(* ahead of the database from the revision archive. The same text again is *)
(* a no-op. The rows of a document are replaced for its current revision   *)
(* in one transaction (two rows here). Readers: a database reader (one     *)
(* snapshot) and a catalogue reader (the revision it shows per document).  *)
(* Texts are put-attempt ids, so every attempt has its own text.           *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Docs, Procs, MaxPuts, MaxDisrupt, NoProc,
    \* guards (TRUE in the design)
    PutLock,               \* a put holds a writer lock from its first read to its commit
    ArchiveBeforeManifest, \* the archive is written before the manifest names the revision
    FileUndo,              \* a failed put restores the files it wrote
    HealOnOpen,            \* a writable open heals a manifest ahead of the database
    SameTextNoOp,          \* a put of the current text makes no revision
    ApplyInOneTx,          \* a document's rows are replaced in one transaction
    CatalogFromDb          \* the catalogue takes a document's revision from the database, not from the manifest file

None == [rev |-> 0, text |-> 0]

VARIABLES
    man,      \* the manifest file: [Docs -> [rev, text]]
    arch,     \* revision archives: set of <<doc, rev, text>>
    dfile,    \* the current-text file: [Docs -> text]
    db,       \* committed documents row: [Docs -> [rev, text]]
    rowsA, rowsB,  \* committed extracted rows: the revision each was extracted from
    ppc,      \* [Procs -> "idle"|"arch"|"man"|"file"|"commit"]
    pdoc, ptext, snapMan, snapDb, undoMan, undoFile, wroteArch,
    lockH, opened, attempts, failed, dup, cat, disrupt

vars == <<man, arch, dfile, db, rowsA, rowsB, ppc, pdoc, ptext, snapMan, snapDb, undoMan, undoFile, wroteArch,
          lockH, opened, attempts, failed, dup, cat, disrupt>>

Init ==
    /\ man = [d \in Docs |-> None] /\ arch = {} /\ dfile = [d \in Docs |-> 0]
    /\ db = [d \in Docs |-> None] /\ rowsA = [d \in Docs |-> 0] /\ rowsB = [d \in Docs |-> 0]
    /\ ppc = [p \in Procs |-> "idle"] /\ pdoc = [p \in Procs |-> CHOOSE d \in Docs : TRUE]
    /\ ptext = [p \in Procs |-> 0] /\ snapMan = [p \in Procs |-> man] /\ snapDb = [p \in Procs |-> None]
    /\ undoMan = [p \in Procs |-> man] /\ undoFile = [p \in Procs |-> 0] /\ wroteArch = [p \in Procs |-> FALSE]
    /\ lockH = NoProc /\ opened = TRUE /\ attempts = 0 /\ failed = {} /\ dup = FALSE
    /\ cat = [cat |-> 0, dbr |-> 0]
    /\ disrupt = 0

Idle == \A p \in Procs : ppc[p] = "idle"
NewRev(p) == snapDb[p].rev + 1
RevOf(p) == [rev |-> NewRev(p), text |-> ptext[p]]
FileVars == <<man, arch, dfile>>
ProcVars == <<pdoc, ptext, snapMan, snapDb, undoMan, undoFile, wroteArch>>

-----------------------------------------------------------------------------
\* the put reads the manifest and the document's row; a new text, or the text of an earlier attempt sent again
Start(p, d, t) ==
    /\ ppc[p] = "idle" /\ opened /\ (PutLock => lockH = NoProc)
    /\ IF SameTextNoOp /\ db[d].text = t /\ t # 0
         THEN UNCHANGED <<ppc, lockH, ProcVars>>            \* the current text: nothing to do
         ELSE /\ ppc' = [ppc EXCEPT ![p] = IF ArchiveBeforeManifest THEN "arch" ELSE "man"]
              /\ lockH' = IF PutLock THEN p ELSE lockH
              /\ pdoc' = [pdoc EXCEPT ![p] = d] /\ ptext' = [ptext EXCEPT ![p] = t]
              /\ snapMan' = [snapMan EXCEPT ![p] = man] /\ snapDb' = [snapDb EXCEPT ![p] = db[d]]
              /\ wroteArch' = [wroteArch EXCEPT ![p] = FALSE]
              /\ UNCHANGED <<undoMan, undoFile>>
    \* a put sent again replaces the answer its caller had: an earlier failure of this text no longer counts
    /\ failed' = failed \ {<<d, t>>}
    /\ UNCHANGED <<man, arch, dfile, db, rowsA, rowsB, opened, dup, cat>>

NewPut(p, d) == attempts < MaxPuts /\ attempts' = attempts + 1 /\ Start(p, d, attempts + 1) /\ UNCHANGED disrupt
\* a put whose answer was lost is sent again, with its own text
Resend(p, d) == \E t \in 1..attempts : disrupt < MaxDisrupt /\ disrupt' = disrupt + 1
                   /\ Start(p, d, t) /\ UNCHANGED attempts

WriteArch(p) ==
    /\ ppc[p] = "arch"
    /\ arch' = arch \cup {<<pdoc[p], NewRev(p), ptext[p]>>} /\ wroteArch' = [wroteArch EXCEPT ![p] = TRUE]
    /\ ppc' = [ppc EXCEPT ![p] = IF ArchiveBeforeManifest THEN "man" ELSE "file"]
    /\ UNCHANGED <<man, dfile, db, rowsA, rowsB, pdoc, ptext, snapMan, snapDb, undoMan, undoFile,
                   lockH, opened, attempts, failed, dup, cat, disrupt>>

\* the manifest the put read, with this document's entry: the whole file is written back
WriteMan(p) ==
    /\ ppc[p] = "man"
    /\ undoMan' = [undoMan EXCEPT ![p] = man]
    /\ man' = [snapMan[p] EXCEPT ![pdoc[p]] = RevOf(p)]
    /\ ppc' = [ppc EXCEPT ![p] = IF ArchiveBeforeManifest THEN "file" ELSE "arch"]
    /\ UNCHANGED <<arch, dfile, db, rowsA, rowsB, pdoc, ptext, snapMan, snapDb, undoFile, wroteArch,
                   lockH, opened, attempts, failed, dup, cat, disrupt>>

WriteFile(p) ==
    /\ ppc[p] = "file"
    /\ undoFile' = [undoFile EXCEPT ![p] = dfile[pdoc[p]]]
    /\ dfile' = [dfile EXCEPT ![pdoc[p]] = ptext[p]]
    /\ ppc' = [ppc EXCEPT ![p] = "commit"]
    /\ UNCHANGED <<man, arch, db, rowsA, rowsB, pdoc, ptext, snapMan, snapDb, undoMan, wroteArch,
                   lockH, opened, attempts, failed, dup, cat, disrupt>>

\* undo of a failed put: the files it wrote go back to what it saw before writing them
Undo(p) ==
    /\ LET manWritten == IF ArchiveBeforeManifest THEN ppc[p] \in {"file", "commit"}
                                                  ELSE ppc[p] \in {"arch", "file", "commit"}
       IN man' = IF FileUndo /\ manWritten THEN undoMan[p] ELSE man
    /\ dfile' = IF FileUndo /\ ppc[p] = "commit" THEN [dfile EXCEPT ![pdoc[p]] = undoFile[p]] ELSE dfile
    /\ arch' = IF FileUndo /\ wroteArch[p] THEN arch \ {<<pdoc[p], NewRev(p), ptext[p]>>} ELSE arch

Fail(p) ==
    /\ Undo(p)
    /\ ppc' = [ppc EXCEPT ![p] = "idle"] /\ lockH' = IF lockH = p THEN NoProc ELSE lockH
    /\ failed' = failed \cup {<<pdoc[p], ptext[p]>>}

Commit(p) ==
    /\ ppc[p] = "commit"
    /\ IF db[pdoc[p]].rev >= NewRev(p)
         THEN \* the revision row exists already (another put): the commit fails
              /\ Fail(p) /\ UNCHANGED <<db, dup>>
         ELSE /\ dup' = (dup \/ db[pdoc[p]].text = ptext[p])
              /\ db' = [db EXCEPT ![pdoc[p]] = RevOf(p)]
              /\ ppc' = [ppc EXCEPT ![p] = "idle"] /\ lockH' = IF lockH = p THEN NoProc ELSE lockH
              /\ failed' = failed \ {<<pdoc[p], ptext[p]>>}
              /\ UNCHANGED FileVars
    /\ UNCHANGED <<rowsA, rowsB, ProcVars, opened, attempts, cat, disrupt>>

\* disk full on any file step: the put fails
IOError(p) ==
    /\ ppc[p] \in {"arch", "man", "file", "commit"} /\ disrupt < MaxDisrupt
    /\ Fail(p) /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<db, rowsA, rowsB, ProcVars, opened, attempts, dup, cat>>

\* the process dies: files stay as they are, nothing committed; the lock goes with the process
Crash(p) ==
    /\ ppc[p] # "idle" /\ disrupt < MaxDisrupt
    /\ ppc' = [ppc EXCEPT ![p] = "idle"] /\ lockH' = IF lockH = p THEN NoProc ELSE lockH
    /\ opened' = FALSE /\ disrupt' = disrupt + 1
    /\ UNCHANGED <<man, arch, dfile, db, rowsA, rowsB, ProcVars, attempts, failed, dup, cat>>

\* the next writable open: backfill heals a manifest entry ahead of the database from its archive
Open ==
    /\ ~opened /\ Idle
    /\ LET heal(d) == HealOnOpen /\ man[d].rev > db[d].rev /\ <<d, man[d].rev, man[d].text>> \in arch IN
       /\ db' = [d \in Docs |-> IF heal(d) THEN man[d] ELSE db[d]]
       /\ dfile' = [d \in Docs |-> IF heal(d) THEN man[d].text ELSE dfile[d]]
    /\ opened' = TRUE
    /\ UNCHANGED <<man, arch, rowsA, rowsB, ppc, ProcVars, lockH, attempts, failed, dup, cat, disrupt>>

\* reconcile + apply: the rows of the document's current revision replace the old ones
ApplyRows(d) ==
    /\ opened /\ (rowsA[d] # db[d].rev \/ rowsB[d] # db[d].rev)
    /\ IF ApplyInOneTx \/ rowsA[d] = db[d].rev
         THEN rowsA' = [rowsA EXCEPT ![d] = db[d].rev] /\ rowsB' = [rowsB EXCEPT ![d] = db[d].rev]
         ELSE rowsA' = [rowsA EXCEPT ![d] = db[d].rev] /\ UNCHANGED rowsB          \* row by row
    /\ UNCHANGED <<man, arch, dfile, db, ppc, ProcVars, lockH, opened, attempts, failed, dup, cat, disrupt>>

\* the catalogue reader: the revision it shows for a document, and the database's at the same moment
CatRead(d) ==
    /\ cat' = [cat |-> IF CatalogFromDb THEN db[d].rev ELSE man[d].rev, dbr |-> db[d].rev]
    /\ UNCHANGED <<man, arch, dfile, db, rowsA, rowsB, ppc, ProcVars, lockH, opened, attempts, failed, dup, disrupt>>

Next ==
    \/ \E p \in Procs, d \in Docs : NewPut(p, d) \/ Resend(p, d)
    \/ \E p \in Procs : WriteArch(p) \/ WriteMan(p) \/ WriteFile(p) \/ Commit(p) \/ IOError(p) \/ Crash(p)
    \/ Open
    \/ \E d \in Docs : ApplyRows(d) \/ CatRead(d)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* a database reader sees a document's rows from one revision (never half of an apply)
OneRevisionRows == \A d \in Docs : rowsA[d] = rowsB[d]

\* the catalogue never shows a revision the database has not committed (or has gone past)
CatalogConsistent == cat.cat = cat.dbr

\* with no put running and the workspace opened, manifest, current file, archive and database agree
FilesAgree ==
    (opened /\ Idle) =>
        \A d \in Docs :
            /\ man[d] = db[d]
            /\ dfile[d] = db[d].text
            /\ db[d].rev >= 1 => <<d, db[d].rev, db[d].text>> \in arch

\* a put that answered "failed" never shows up later (no revision of a failed text is current)
NoGhostRevision == (opened /\ Idle) => \A d \in Docs : <<d, db[d].text>> \notin failed

\* the same text never becomes a second revision
NoDuplicateRevision == ~dup

=============================================================================
