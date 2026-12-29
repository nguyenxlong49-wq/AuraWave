"""Phase 9B — static validation of Docker, Compose, CI and ops documentation.

These tests do not need Docker or network access; they guard the deployment
contracts (service names, images, ports, CI jobs, secret placeholders, docs)
against accidental regressions in the repository.
"""

from __future__ import annotations

from pathlib import Path

import pytest

yaml = pytest.importorskip("yaml")

REPO_ROOT = Path(__file__).resolve().parents[2]


def _read(relative: str) -> str:
    path = REPO_ROOT / relative
    assert path.is_file(), f"missing required file: {relative}"
    return path.read_text(encoding="utf-8")


def test_dockerfiles_exist_and_use_expected_runtimes():
    backend = _read("Dockerfile.backend")
    assert "FROM node:22-bookworm-slim AS frontend" in backend
    assert "FROM rust:1-bookworm AS backend-builder" in backend
    assert "cargo build --release --manifest-path rust-backend/Cargo.toml --locked" in backend
    assert "COPY migrations ./migrations" in backend
    assert "aurawave-server" in backend
    assert "USER aurawave" in backend  # non-root runtime
    assert "HEALTHCHECK" in backend and "/api/health" in backend
    assert "AURAWAVE_BIND_HOST=0.0.0.0" in backend
    assert "EXPOSE 47831" in backend
    assert "socat" not in backend

    ml = _read("Dockerfile.ml")
    assert "FROM python:3.11-slim" in ml
    assert "https://download.pytorch.org/whl/cpu" in ml  # CPU-only torch wheel
    assert "libgomp1" in ml
    assert 'pip install -e ".[dev]"' in ml
    assert "USER areml" in ml
    assert 'CMD ["python", "-m", "pytest", "tests", "-q"]' in ml

    dockerignore = _read(".dockerignore")
    for entry in ("rust-backend/target", "node_modules", ".git", ".env"):
        assert entry in dockerignore


def test_compose_stack_matches_handover_contract():
    compose = yaml.safe_load(_read("docker-compose.yml"))
    assert compose["name"] == "aurawave-are"
    services = compose["services"]
    assert set(services.keys()) == {"postgres", "redis", "aurawave-backend", "are-ml"}

    assert services["postgres"]["image"] == "pgvector/pgvector:pg16"
    assert services["redis"]["image"] == "redis:7-alpine"

    backend = services["aurawave-backend"]
    assert backend["build"]["dockerfile"] == "Dockerfile.backend"
    assert backend["build"]["context"] == "."
    assert "postgres" in backend["depends_on"] and "redis" in backend["depends_on"]
    assert backend["depends_on"]["postgres"]["condition"] == "service_healthy"
    assert any("DATABASE_URL" in k for k in backend["environment"])
    assert any("REDIS_URL" in k for k in backend["environment"])
    # Host port publishes container 47831 directly via AURAWAVE_BIND_HOST=0.0.0.0.
    assert any(str(p).endswith(":47831") for p in backend["ports"])

    ml = services["are-ml"]
    assert ml["build"]["dockerfile"] == "Dockerfile.ml"
    assert ml["restart"] == "no"
    assert any("DATABASE_URL" in k for k in ml["environment"])
    assert any("ARE_MODEL_REGISTRY" in k for k in ml["environment"])

    assert set(compose["volumes"].keys()) == {
        "are_pg_data",
        "are_redis_data",
        "are_backend_data",
        "are_ml_data",
        "are_models",
    }


def test_env_example_has_no_hardcoded_real_secrets():
    env_text = _read(".env.example")
    lines = [
        line.strip()
        for line in env_text.splitlines()
        if line.strip() and not line.strip().startswith("#")
    ]
    values = {}
    for line in lines:
        key, _, value = line.partition("=")
        values[key.strip()] = value.strip()

    # Required keys are present and documented.
    for key in (
        "AURAWAVE_BIND_HOST",
        "AURAWAVE_PORT",
        "AURAWAVE_SESSION_TOKEN",
        "ARE_SERVICE_TOKEN",
        "AURAWAVE_VAULT_KEY_SECRET",
        "POSTGRES_DB",
        "POSTGRES_USER",
        "POSTGRES_PASSWORD",
        "DATABASE_URL",
        "REDIS_URL",
        "ARE_MODEL_DIR",
        "ARE_MODEL_REGISTRY",
    ):
        assert key in values, f"missing {key} in .env.example"

    # Secrets are placeholders / empty, never production-looking values.
    assert values["POSTGRES_PASSWORD"] == "change_me_in_production"
    assert values["AURAWAVE_SESSION_TOKEN"] == ""
    assert "change_me_in_production" in values["DATABASE_URL"]
    # URL credentials should never be embedded as a real password.
    assert "aurawave_dev_password" not in env_text
    assert ".env.example" in env_text  # documents git add -f tracking note


def test_ci_workflow_covers_rust_pgvector_redis_and_python_ml():
    workflow = yaml.safe_load(_read(".github/workflows/are-ci.yml"))
    jobs = workflow["jobs"]
    assert {"rust-tests", "ml-tests", "docker-config"} <= set(jobs.keys())

    rust_job = jobs["rust-tests"]
    services = rust_job["services"]
    assert services["postgres"]["image"] == "pgvector/pgvector:pg16"
    assert services["redis"]["image"] == "redis:7-alpine"
    rust_steps = "\n".join(str(step.get("run", "")) for step in rust_job["steps"])
    assert "cargo test --manifest-path rust-backend/Cargo.toml --locked" in rust_steps
    assert "enterprise_postgres_loader_reads_interactions -- --ignored" in rust_steps
    assert "CREATE EXTENSION IF NOT EXISTS vector" in rust_steps
    env = rust_job["env"]
    assert env["DATABASE_URL"].startswith("postgres://")
    assert env["REDIS_URL"].startswith("redis://")

    ml_job = jobs["ml-tests"]
    setup_steps = [s for s in ml_job["steps"] if str(s.get("uses", "")).startswith("actions/setup-python")]
    assert setup_steps and str(setup_steps[0]["with"]["python-version"]) == "3.11"
    ml_runs = "\n".join(str(step.get("run", "")) for step in ml_job["steps"])
    assert "download.pytorch.org/whl/cpu" in ml_runs
    assert 'pip install -e ".[dev]"' in ml_runs
    assert "mlflow, torch, lightgbm, sklearn" in ml_runs
    assert "pytest tests -v --durations=10" in ml_runs
    assert ml_job["defaults"]["run"]["working-directory"] == "ml-pipeline"

    # Trigger key is quoted in the YAML source so YAML 1.1 parsers (PyYAML) keep it as "on".
    assert "on" in workflow
    triggers = workflow["on"]
    assert "push" in triggers and "pull_request" in triggers and "workflow_dispatch" in triggers


def test_operations_docs_cover_required_sections():
    architecture = _read("docs/ARE_ARCHITECTURE.md")
    for needle in (
        "Collaborative Filtering",
        "LightGBM",
        "Two-Tower",
        "seq_eval",
        "Recall@K",
        "Precision@K",
        "NDCG@K",
        "MAP@K",
        "Coverage",
        "Diversity",
        "Novelty",
        "Calibration",
        "Temporal split",
        "staging → canary → production",
        "monitoring",
        "Docker Compose",
        "are-ci.yml",
    ):
        assert needle.lower() in architecture.lower(), f"architecture doc missing: {needle}"

    backup = _read("docs/ARE_BACKUP_RECOVERY.md")
    for needle in (
        "are_relational.sqlite",
        "VACUUM INTO",
        "pg_dump",
        "pg_restore",
        "pgvector",
        "registry.json",
        "master.dpapi",
        "Rollback",
        "Restore Drill",
    ):
        assert needle.lower() in backup.lower(), f"backup/recovery doc missing: {needle}"
