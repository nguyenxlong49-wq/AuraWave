"""Pytest bootstrap: make ``are_ml`` importable without an editable install."""

from __future__ import annotations

import sys
from pathlib import Path

ML_PIPELINE_ROOT = Path(__file__).resolve().parents[1]
if str(ML_PIPELINE_ROOT) not in sys.path:
    sys.path.insert(0, str(ML_PIPELINE_ROOT))
