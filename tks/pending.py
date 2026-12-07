"""Human-readable inbox: clarifications, fuzzy confirms, contested slots.

  python3 -m tks.pending
"""
from __future__ import annotations

from .api import TKS

if __name__ == "__main__":
    kb = TKS.open()
    items = kb.pending()
    if not items:
        print("inbox empty — nothing needs you")
    for it in items:
        print(f"[{it['type']}] {it['question']}")
        if "sides" in it:
            for s in it["sides"]:
                print(f"    - {s['object']} @ {s['valid_from']} ({s['source']}) claim={s['claim_key']}")
        print(f"    options: {', '.join(it['options'])}")
