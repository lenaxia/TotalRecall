"""Operation registration helper. An operation = id + request schema + result schema + metadata."""
from lib import *
from defs_common import *

RECEIPT = {"idempotency_key": IDEM, "replayed": False, "audit_id": AUD, "at": T0}


def cap(s):
    return "".join(p.capitalize() for p in s.split("_"))


def op(op_id, summary, *, ro=False, req=None, req_ex=None, res=None, res_ex=None, errors=(), req_name=None, res_name=None,
       destructive=False, stability="stable", idem=None, max_input_chars=20000, max_result_chars=60000, receipt=None,
       actor=True, answers=()):
    """req/res: dict of properties for O() (key '?' suffix = optional) or a ready schema when *_name names an existing one."""
    group, verb = op_id.split(".")
    base = cap(group) + cap(verb)
    rq = req_name or base + "Request"
    rs = res_name or base + "Result"
    if receipt is None:
        receipt = not ro
    if isinstance(req, dict):
        props = dict(req)
        if not ro:
            props["idempotency_key"] = C("IdempotencyKey")
            if actor:
                props["actor?"] = R("ActorRef")
        ex = dict(req_ex or {})
        if not ro:
            ex["idempotency_key"] = IDEM
        schema(rq, O(props, f"request of {op_id}"), ex, kind="request")
    if isinstance(res, dict):
        props = dict(res)
        ex = dict(res_ex or {})
        if receipt:
            props["receipt"] = R("Receipt")
            ex["receipt"] = RECEIPT
        schema(rs, O(props, f"result of {op_id}"), ex, kind="result")
    assert op_id not in OPS, op_id
    OPS[op_id] = {"id": op_id, "summary": summary, "readonly": ro, "request": rq, "result": rs, "errors": list(errors),
                  "destructive": destructive, "stability": stability, "idempotent": not ro,
                  "max_input_chars": max_input_chars, "max_result_chars": max_result_chars, "answers": list(answers)}
