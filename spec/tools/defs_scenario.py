"""Scenario transcript schema."""
from lib import *
from defs_common import *
from defs_objects1 import *

SC_STEP = {"n": 1, "operation": "documents.put", "caller": "jvalden", "request": {"external_key": "notes/a.md"}, "response": {"ok": True},
           "error": None, "note": "ingest a toy document"}
_step = {"n": I(1), "operation": C("OperationId"), "caller": S(1, 128),
         "request": {"type": "object", "x-reason": "validated against the operation's request schema by validate.py"},
         "note": nul(S(1, 500))}
schema("ScenarioStep", U(O({**_step, "response": {"type": "object", "x-reason": "validated against the operation's result schema by validate.py"},
                            "error": NULL}),
                         O({**_step, "response": NULL, "error": R("Error")}),
                         desc="one call in a transcript; exactly one of response/error is non-null"),
       SC_STEP, [("both_null", {**SC_STEP, "response": None})], kind="transcript")
schema("Scenario", O({"name": C("Slug"), "description": S(1, 1000), "steps": A(R("ScenarioStep"), 200, 1)},
                     "ordered, replayable end-to-end transcript"),
       {"name": "toy", "description": "x", "steps": [SC_STEP]}, [("no_steps", {"name": "toy", "description": "x", "steps": []})],
       kind="transcript")
