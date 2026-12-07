"""Corpus/db selection: env TKS_CORPUS (default 'corpus'), TKS_DB (default 'tks.db')."""
from __future__ import annotations

import os
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORPUS = ROOT / os.environ.get("TKS_CORPUS", "corpus")
OUT = ROOT / "out"
DB = OUT / os.environ.get("TKS_DB", "tks.db")
