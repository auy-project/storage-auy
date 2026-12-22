#!/usr/bin/env python3
"""Gera docs/ref/boundary-contracts.jsonl a partir de MODULE.md (derivado)."""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MODULE = ROOT / "MODULE.md"
TARGET = ROOT / "docs" / "ref" / "boundary-contracts.jsonl"


def parse_invariants(text: str) -> list[dict[str, str]]:
    if not text.startswith("---\n"):
        raise SystemExit("MODULE.md sem front matter")
    end = text.find("\n---", 4)
    if end == -1:
        raise SystemExit("MODULE.md sem fechamento de front matter")
    front = text[4:end].splitlines()
    invariants: list[dict[str, str]] = []
    current: dict[str, str] | None = None
    in_invariants = False
    for line in front:
        if re.match(r"^invariants:\s*$", line):
            in_invariants = True
            continue
        if in_invariants and line and not line.startswith(" "):
            in_invariants = False
        if not in_invariants:
            continue
        m = re.match(r"^\s{2}-\s+(\w+):\s*(.*)$", line)
        if m:
            current = {m.group(1): m.group(2).strip().strip('"')}
            invariants.append(current)
            continue
        m = re.match(r"^\s{4}(\w+):\s*(.*)$", line)
        if m and current is not None:
            current[m.group(1)] = m.group(2).strip().strip('"')
    return invariants


def build(invariants: list[dict[str, str]]) -> str:
    lines = []
    for inv in invariants:
        inv_id = inv.get("id", "").replace("_", "-")
        rule = inv.get("rule", "")
        tests = [t.strip() for t in inv.get("test", "").split(",") if t.strip()]
        witness = tests[0] if tests else "not_measured"
        counterexample = inv.get("counterexample", "not_measured")
        oracle = inv.get("oracle", "derived")
        entry = {
            "schema": "boundary-contract/1",
            "unit": "invariant",
            "id": inv_id,
            "claim": rule[:280],
            "oracle": oracle,
            "adoption": "critical",
            "form": {
                "input": "valores validados do contrato storage (ObjectPath, Body, Options, Tokens)",
                "output": "Result<ObjectInfo|stream|token, Error> ou efeito atômico observável",
                "deps": ["StorageBackend", "WallClock", "TokenCodec"],
            },
            "limits": {
                "ensures": [rule[:280]] if rule else [],
                "rejects": [
                    {
                        "when": counterexample[:200],
                        "error": "storage.* nomeado no contrato",
                        "effect": "none",
                        "test": witness,
                    }
                ],
            },
            "evidence": {
                "witness": witness,
                "counterexample": counterexample,
                "counterexample_kind": "compile_fail"
                if "UI " in rule or "compila" in counterexample
                else "runtime",
            },
            "ceiling": "Testes do crate não substituem verificação em serviço S3/RustFS real, revisão humana de acessibilidade/segurança nem auditoria de terceiros.",
            "adr": None,
            "revalidate_at": None,
        }
        lines.append(json.dumps(entry, ensure_ascii=False, sort_keys=False))
    return "\n".join(lines) + "\n"


def main() -> int:
    text = MODULE.read_text(encoding="utf-8")
    invariants = parse_invariants(text)
    if not invariants:
        raise SystemExit("nenhuma invariante encontrada em MODULE.md")
    rendered = build(invariants)
    if "--check" in sys.argv:
        if not TARGET.exists():
            print(f"gen_boundaries: ausente {TARGET.relative_to(ROOT)}", file=sys.stderr)
            return 1
        if TARGET.read_text(encoding="utf-8") != rendered:
            print("gen_boundaries: derivado divergente; rode python3 tools/gen_boundaries.py", file=sys.stderr)
            return 1
        print(f"gen_boundaries: ok ({len(invariants)} invariantes)")
        return 0
    TARGET.parent.mkdir(parents=True, exist_ok=True)
    TARGET.write_text(rendered, encoding="utf-8")
    print(f"gen_boundaries: gerado {TARGET.relative_to(ROOT)} ({len(invariants)} linhas)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
