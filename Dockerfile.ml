# syntax=docker/dockerfile:1.7
# =============================================================================
# AuraWave ARE ML image (Python 3.11 + PyTorch CPU + LightGBM + scikit-learn + MLflow)
# Build from repo root:  docker build -f Dockerfile.ml -t aurawave-are-ml .
# Default command runs the full offline test suite; use `docker compose run --rm are-ml
# python -m are_ml.pipeline --help` (or any are_ml module) for batch jobs.
# =============================================================================
FROM python:3.11-slim AS runtime

ENV PYTHONDONTWRITEBYTECODE=1 \
    PYTHONUNBUFFERED=1 \
    PIP_NO_CACHE_DIR=1 \
    PIP_DISABLE_PIP_VERSION_CHECK=1

# libgomp1 is required by LightGBM / PyTorch CPU wheels at runtime.
RUN apt-get update \
 && apt-get install -y --no-install-recommends libgomp1 \
 && rm -rf /var/lib/apt/lists/*

WORKDIR /app/ml-pipeline

# Install the CPU-only PyTorch wheel first so `.[dev]` (which requires torch>=2.2)
# does not pull multi-GB CUDA libraries.
RUN pip install --index-url https://download.pytorch.org/whl/cpu "torch>=2.2"

COPY ml-pipeline/pyproject.toml ./
COPY ml-pipeline/are_ml ./are_ml
COPY ml-pipeline/tests ./tests
RUN pip install -e ".[dev]"

RUN useradd --create-home --uid 10001 areml \
 && mkdir -p /data /models \
 && chown -R areml:areml /app /data /models

USER areml
ENV ARE_MODEL_REGISTRY=/data/registry.json \
    ARE_MODEL_DIR=/models
VOLUME ["/data", "/models"]

CMD ["python", "-m", "pytest", "tests", "-q"]
