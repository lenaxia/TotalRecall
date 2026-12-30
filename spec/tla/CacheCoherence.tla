---------------------------- MODULE CacheCoherence ----------------------------
(***************************************************************************)
(* Derived read caches shared by processes (persisted cache files and the  *)
(* in-process memos).                                                       *)
(*                                                                         *)
(* A reader computes its key from the workspace it reads (validity key:    *)
(* the workspace, the content the cache depends on, the change counters),  *)
(* answers from the cache when the key is there, else computes from the    *)
(* data and stores the value under the key it read first, but only when    *)
(* the key still holds after the computation. A real write changes the     *)
(* content (and bumps the counter); a no-op write (a seed that changes     *)
(* nothing, an UPDATE to the same value) changes neither when the seed     *)
(* skips an unchanged registry; a write to a table the cache does not read *)
(* changes nothing in its key.                                              *)
(* Data is one value per workspace ("c0"/"c1"); `ver` counts real changes. *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Workspaces, Contents, MaxWrites,
    \* guards (TRUE in the design)
    KeyHasContent,    \* the key covers every value the cache reads (not only row ids): in-place edits move it
    KeyHasWorkspace,  \* the key names the workspace (a memo is never shared across workspaces)
    KeyHasCounters,   \* the key carries the change counters
    PostCheck,        \* a computed value is stored only if the key still holds after the computation
    SeedSkipsNoOp     \* an open whose seed would change nothing does not run it (no counter moves)

VARIABLES
    data, ver, ctr, writes,
    cache,     \* [Keys -> entry]: entry = [val, ws, ver] or NoEntry
    rpc,       \* [Workspaces -> "idle"|"computed"] one reader process per workspace
    rkey,      \* [Workspaces -> key] the key read at the start
    rstart,    \* [Workspaces -> [ver, val]] the data version and value when the read started
    rval,      \* [Workspaces -> entry] what the computation read
    ans        \* [Workspaces -> answer]: [val, ws, ver, start] of the last answer, or NoAns

vars == <<data, ver, ctr, writes, cache, rpc, rkey, rstart, rval, ans>>

WsPart   == IF KeyHasWorkspace THEN Workspaces ELSE {"any"}
CPart    == IF KeyHasContent THEN Contents ELSE {"rows"}
AllKeys  == WsPart \X CPart \X (0..MaxWrites)
Key(d, c, w) == <<IF KeyHasWorkspace THEN w ELSE "any",
                  IF KeyHasContent THEN d[w] ELSE "rows",
                  IF KeyHasCounters THEN c[w] ELSE 0>>
NoEntry == [val |-> "none", ws |-> "none", ver |-> 0]
NoAns   == [val |-> "none", ws |-> "none", ver |-> 0, start |-> 0, startVal |-> "none"]

Init ==
    /\ data = [w \in Workspaces |-> "c0"] /\ ver = [w \in Workspaces |-> 0]
    /\ ctr = [w \in Workspaces |-> 0] /\ writes = 0
    /\ cache = [k \in AllKeys |-> NoEntry]
    /\ rpc = [w \in Workspaces |-> "idle"]
    /\ rkey = [w \in Workspaces |-> Key(data, ctr, w)]
    /\ rstart = [w \in Workspaces |-> [ver |-> 0, val |-> "c0"]]
    /\ rval = [w \in Workspaces |-> NoEntry]
    /\ ans = [w \in Workspaces |-> NoAns]

-----------------------------------------------------------------------------
(* writers *)
Write(w, c) ==
    /\ writes < MaxWrites /\ c # data[w]
    /\ data' = [data EXCEPT ![w] = c] /\ ver' = [ver EXCEPT ![w] = @ + 1]
    /\ ctr' = [ctr EXCEPT ![w] = @ + 1] /\ writes' = writes + 1
    /\ UNCHANGED <<cache, rpc, rkey, rstart, rval, ans>>

\* an open that replays the registry, a no-op UPDATE: the data stays
NoOpWrite(w) ==
    /\ writes < MaxWrites
    /\ ctr' = IF SeedSkipsNoOp THEN ctr ELSE [ctr EXCEPT ![w] = @ + 1]
    /\ writes' = writes + 1
    /\ UNCHANGED <<data, ver, cache, rpc, rkey, rstart, rval, ans>>

\* a person deletes the cache directory (always safe)
Clear ==
    /\ cache' = [k \in AllKeys |-> NoEntry]
    /\ UNCHANGED <<data, ver, ctr, writes, rpc, rkey, rstart, rval, ans>>

-----------------------------------------------------------------------------
(* readers *)
ReadStart(w) ==
    /\ rpc[w] = "idle"
    /\ LET k == Key(data, ctr, w) IN
       IF cache[k] # NoEntry
         THEN /\ ans' = [ans EXCEPT ![w] = [val |-> cache[k].val, ws |-> cache[k].ws, ver |-> cache[k].ver,
                                             start |-> ver[w], startVal |-> data[w]]]
              /\ UNCHANGED <<rpc, rkey, rstart, rval>>
         ELSE /\ rpc' = [rpc EXCEPT ![w] = "computing"]
              /\ rkey' = [rkey EXCEPT ![w] = k] /\ rstart' = [rstart EXCEPT ![w] = [ver |-> ver[w], val |-> data[w]]]
              /\ UNCHANGED <<rval, ans>>
    /\ UNCHANGED <<data, ver, ctr, writes, cache>>

\* the computation reads the data (a writer may have committed since the key was read)
Compute(w) ==
    /\ rpc[w] = "computing"
    /\ rval' = [rval EXCEPT ![w] = [val |-> data[w], ws |-> w, ver |-> ver[w]]]
    /\ rpc' = [rpc EXCEPT ![w] = "computed"]
    /\ UNCHANGED <<data, ver, ctr, writes, cache, rkey, rstart, ans>>

Store(w) ==
    /\ rpc[w] = "computed"
    /\ cache' = IF ~PostCheck \/ Key(data, ctr, w) = rkey[w] THEN [cache EXCEPT ![rkey[w]] = rval[w]] ELSE cache
    /\ ans' = [ans EXCEPT ![w] = [val |-> rval[w].val, ws |-> w, ver |-> rval[w].ver,
                                   start |-> rstart[w].ver, startVal |-> rstart[w].val]]
    /\ rpc' = [rpc EXCEPT ![w] = "idle"]
    /\ UNCHANGED <<data, ver, ctr, writes, rkey, rstart, rval>>

\* the reader dies before it stores (nothing half written: the cache file is replaced atomically)
ReaderCrash(w) ==
    /\ rpc[w] # "idle"
    /\ rpc' = [rpc EXCEPT ![w] = "idle"]
    /\ UNCHANGED <<data, ver, ctr, writes, cache, rkey, rstart, rval, ans>>

Next ==
    \/ \E w \in Workspaces, c \in Contents : Write(w, c)
    \/ \E w \in Workspaces : NoOpWrite(w) \/ ReadStart(w) \/ Compute(w) \/ Store(w) \/ ReaderCrash(w)
    \/ Clear

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* an answer comes from the reader's own workspace and equals what the data was when the read started, or is
\* computed from data committed after that (never from older, different data)
FreshAnswers ==
    \A w \in Workspaces : ans[w] # NoAns =>
        /\ ans[w].ws = w
        /\ (ans[w].val = ans[w].startVal \/ ans[w].ver > ans[w].start)

\* a write that changes nothing the cache reads keeps the key (no cache is thrown away for it)
NoOpKeepsKey == [][\A w \in Workspaces : data'[w] = data[w] => Key(data', ctr', w) = Key(data, ctr, w)]_vars

=============================================================================
