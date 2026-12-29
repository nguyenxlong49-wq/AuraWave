"""Phase 6 — Deep Learning Retrieval (Two-Tower + sequential architectures feasibility).

Public names are resolved lazily (PEP 562) so that `python -m are_ml.deep.seq_eval` and
`python -m are_ml.deep.two_tower` do not double-import their own submodule via this package.
"""

from importlib import import_module

_EXPORTS = {
    "AWAITING_STATE": ".two_tower",
    "READY_STATE": ".two_tower",
    "SeqGateConfig": ".seq_eval",
    "TwoTowerGateConfig": ".two_tower",
    "encode_user_python": ".two_tower",
    "evaluate_sequential_feasibility": ".seq_eval",
    "evaluate_two_tower_artifact": ".two_tower",
    "export_two_tower_artifact": ".two_tower",
    "fit_two_tower": ".two_tower",
    "load_sequences_json": ".seq_eval",
    "load_two_tower_artifact": ".two_tower",
    "top_k_python": ".two_tower",
}

__all__ = sorted(_EXPORTS)


def __getattr__(name: str):
    module_name = _EXPORTS.get(name)
    if module_name is None:
        raise AttributeError(f"module {__name__!r} has no attribute {name!r}")
    module = import_module(module_name, __name__)
    value = getattr(module, name)
    globals()[name] = value
    return value
