#!/usr/bin/env python3
"""Static locale parity gate for the generated ui-theme locale tables."""
import re
import sys
from pathlib import Path

root = Path(__file__).resolve().parents[1]
text = (root / "src/units/u138a/locales.rs").read_text()
required_fr = {
    "fontSize.code.description": "Utilisé pour les blocs de code, le code en ligne et la sortie de l'outil",
    "fontFamily.text.description": "Utilisé pour l'interface et le texte de la conversation. Séparez les polices par des virgules\u00a0; laisser vide pour la valeur par défaut",
    "fontFamily.code.description": "Utilisé pour les blocs de code, le code en ligne et la sortie de l'outil. Séparez les polices par des virgules\u00a0; laisser vide pour la valeur par défaut",
}

def table(name):
    match = re.search(rf"pub const {name}: &\[\(&str, &str\)\] = &\[(.*?)\n\];", text, re.S)
    if not match:
        raise SystemExit(f"missing locale table {name}")
    return dict(re.findall(r'\(\s*"([^"]+)",\s*"((?:\\.|[^"\\])*)"\s*,?\s*\)', match.group(1)))

tables = {name: table(name) for name in ("ZH","EN","JA","ES","FR","DE","RU","PT")}
base = set(tables["EN"])
errors=[]
for name, entries in tables.items():
    keys=set(entries)
    if keys != base:
        errors.append(f"{name}: missing {sorted(base-keys)} extra {sorted(keys-base)}")
french=tables["FR"]
for key, expected in required_fr.items():
    if french.get(key) != expected:
        errors.append(f"FR {key}: expected exact oracle string, got {french.get(key)!r}")
if errors:
    print("locale parity failed:", file=sys.stderr)
    for error in errors: print(f"  {error}", file=sys.stderr)
    raise SystemExit(1)
print(f"locale parity ok: {len(base)} keys across {len(tables)} locales")
