"""Token-based API list-price estimates; Codex subscription billing is separate."""

# Short-context Standard USD per million text tokens on the official model pages,
# checked 2026-12-04: (uncached input, cache reads, output). Actual Codex bills are unavailable.
STANDARD = {"gpt-6.1-terra": (1.00, 0.05, 5.00), "gpt-6-luna": (0.10, 0.01, 0.50)}


def standard_estimate(model, usage):
    if not usage or usage.get("cacheWriteInputTokens", 0):
        return None
    uncached, cached, output = STANDARD[model]
    reads = usage["cachedInputTokens"]
    return (
        (usage["inputTokens"] - reads) * uncached + reads * cached + usage["outputTokens"] * output
    ) / 1_000_000
