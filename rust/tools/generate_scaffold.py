#!/usr/bin/env python3
"""Generate the initial Rust migration scaffold and deterministic unit manifest."""

from __future__ import annotations

import json
import os
import re
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RUST = ROOT / "rust"
EXTS = (".ts", ".tsx", ".css", ".scss", ".py", ".js", ".mjs")
IMPLEMENTATION_UNITS = 169
CHUNK_TARGET = 4500
SPLIT_PACKAGE_THRESHOLD = 6500


def count_file(path: Path) -> int:
    try:
        with path.open(errors="ignore") as handle:
            return sum(1 for _ in handle)
    except OSError:
        return 0


def rust_ident(value: str) -> str:
    value = re.sub(r"[^a-zA-Z0-9_]", "_", value)
    if not value or value[0].isdigit():
        value = "x_" + value
    return value.lower()


def crate_name(source: str) -> str:
    parts = source.split("/")
    if parts[0] == "packages":
        return "dsh-" + "-".join(parts[1:])
    if parts[0] == "vendor":
        return "dsh-vendor-" + "-".join(parts[1:])
    if parts[0] == "apps":
        return "dsh-app-" + "-".join(parts[1:])
    if parts[0] == "python":
        return "dsh-python-" + "-".join(parts[1:])
    return "dsh-" + "-".join(parts)


def target_dir(source: str) -> str:
    parts = source.split("/")
    if parts[0] == "packages":
        return "rust/crates/" + "/".join(parts[1:])
    if parts[0] == "vendor":
        return "rust/crates/vendor/" + "/".join(parts[1:])
    if parts[0] == "apps":
        return "rust/apps/" + "/".join(parts[1:])
    if parts[0] == "python":
        return "rust/python/" + "/".join(parts[1:])
    return "rust/crates/misc/" + source.replace("/", "-")


def domain_for(source: str) -> str:
    parts = source.split("/")
    group = parts[1] if parts[0] == "packages" and len(parts) > 1 else parts[0]
    if source.startswith("vendor/") or group in {"boot", "bundle", "preset", "extensions"}:
        return "architecture-plugin-system"
    if group in {"core", "session", "session-query", "context", "compaction", "goal", "plan", "todo", "spill", "storage"}:
        return "architecture-core-runtime"
    if group in {"llm", "typert"}:
        return "architecture-model-layer"
    if group in {"shell", "subprocess", "sandbox", "terminal", "ssh", "fs", "lsp", "web", "computer-use", "browser-use", "mcp", "ptc-runtime"}:
        return "architecture-tools-execution"
    if group in {"api", "host", "sdk", "acp", "interaction", "credentials", "account", "identity", "feedback", "attachment"}:
        return "architecture-api-host"
    if source.startswith("apps/") or source.startswith("python/"):
        return "architecture-apps-shell"
    if group == "client":
        ui = parts[2] if len(parts) > 2 else ""
        if ui in {"ui-chat", "ui-conversation", "ui-session", "ui-session-panel", "ui-renderer", "ui-message-feedback", "ui-user-questions", "ui-approval"}:
            return "architecture-ui-conversation"
        if "sidebar" in ui or ui in {"ui-workspace", "ui-deliverables", "ui-file-actions", "ui-open-in-app", "ui-file-drag", "file-upload"}:
            return "architecture-ui-workspace"
        if "settings" in ui or "plugin" in ui or ui in {"ui-agent-team", "ui-agent-preset", "ui-workflow-run", "ui-jobs", "ui-schedule", "ui-subagent", "ui-skill"}:
            return "architecture-ui-settings"
        return "architecture-ui-foundation"
    if group in {"experimental", "test-support", "util"}:
        return "architecture-experimental-support"
    return "architecture-core-runtime"


def iter_packages() -> list[dict]:
    packages: list[dict] = []

    def add(source: str) -> None:
        root = ROOT / source
        files = []
        for dirpath, dirnames, filenames in os.walk(root):
            dirnames[:] = [d for d in dirnames if d not in {"node_modules", "lib", "dist", "tests", "target", ".git"}]
            if "/tests/" in dirpath or dirpath.endswith("/tests"):
                continue
            for filename in filenames:
                if not filename.endswith(EXTS):
                    continue
                path = Path(dirpath) / filename
                loc = count_file(path)
                if loc:
                    files.append({"path": str(path.relative_to(ROOT)), "loc": loc})
        if not files:
            return
        total = sum(item["loc"] for item in files)
        packages.append({
            "source": source,
            "crate": crate_name(source),
            "target": target_dir(source),
            "domain": domain_for(source),
            "loc": total,
            "files": sorted(files, key=lambda item: (-item["loc"], item["path"])),
        })

    packages_root = ROOT / "packages"
    for group in sorted(os.listdir(packages_root)):
        group_dir = packages_root / group
        if not group_dir.is_dir():
            continue
        for pkg in sorted(os.listdir(group_dir)):
            if (group_dir / pkg).is_dir():
                add(f"packages/{group}/{pkg}")
    for base in ("apps", "vendor", "python"):
        base_dir = ROOT / base
        for child in sorted(os.listdir(base_dir)):
            if (base_dir / child).is_dir():
                add(f"{base}/{child}")
    return packages


def atomic_chunks(packages: list[dict]) -> list[dict]:
    chunks: list[dict] = []
    for package in packages:
        files = package["files"]
        if package["loc"] <= SPLIT_PACKAGE_THRESHOLD:
            chunks.append({**package, "part": None, "files": files})
            continue
        current: list[dict] = []
        current_loc = 0
        part = 1
        for file_info in files:
            if current and current_loc + file_info["loc"] > CHUNK_TARGET:
                chunks.append({**package, "part": part, "files": current, "loc": current_loc})
                part += 1
                current = []
                current_loc = 0
            current.append(file_info)
            current_loc += file_info["loc"]
        if current:
            chunks.append({**package, "part": part, "files": current, "loc": current_loc})
    return chunks


def binpack(chunks: list[dict], bins: int) -> list[list[dict]]:
    result: list[list[dict]] = [[] for _ in range(bins)]
    loads = [0] * bins
    for chunk in sorted(chunks, key=lambda item: (-item["loc"], item["source"], item.get("part") or 0)):
        index = min(range(bins), key=lambda i: loads[i])
        result[index].append(chunk)
        loads[index] += chunk["loc"]
    return result


def domain_binpack(chunks: list[dict], bins: int) -> list[tuple[str, list[dict]]]:
    """Allocate implementation bins proportionally while keeping units domain-pure."""
    locs: dict[str, int] = {}
    grouped: dict[str, list[dict]] = {}
    for chunk in chunks:
        locs[chunk["domain"]] = locs.get(chunk["domain"], 0) + chunk["loc"]
        grouped.setdefault(chunk["domain"], []).append(chunk)
    total_loc = sum(locs.values())
    domains = sorted(locs)
    exact = {domain: locs[domain] / total_loc * bins for domain in domains}
    counts = {domain: max(1, int(exact[domain])) for domain in domains}
    remainder = bins - sum(counts.values())
    for domain in sorted(domains, key=lambda item: exact[item] - int(exact[item]), reverse=True):
        if remainder <= 0:
            break
        counts[domain] += 1
        remainder -= 1
    while remainder > 0:
        for domain in sorted(domains, key=lambda item: counts[item]):
            counts[domain] += 1
            remainder -= 1
            if remainder == 0:
                break
    result: list[tuple[str, list[dict]]] = []
    for domain in domains:
        for unit_chunks in binpack(grouped[domain], counts[domain]):
            result.append((domain, unit_chunks))
    return result


def write(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content)


def generate() -> None:
    packages = iter_packages()
    chunks = atomic_chunks(packages)
    bins = domain_binpack(chunks, IMPLEMENTATION_UNITS)

    # Clean only generated crate trees, not hand-authored support crates or docs.
    for generated_root in (RUST / "crates", RUST / "apps", RUST / "python"):
        if generated_root.exists():
            shutil.rmtree(generated_root)

    units = []
    for index, (domain, unit_chunks) in enumerate(bins, start=1):
        unit_id = f"u{index:03d}"
        unit_packages = []
        domains = [domain]
        for chunk in sorted(unit_chunks, key=lambda item: (item["source"], item.get("part") or 0)):
            target_scope = f"{chunk['target']}/src/units/{unit_id}"
            unit_packages.append({
                "source": chunk["source"],
                "crate": chunk["crate"],
                "target": chunk["target"],
                "target_scope": target_scope,
                "part": chunk["part"],
                "loc": chunk["loc"],
                "files": chunk["files"],
            })
        units.append({
            "id": unit_id,
            "loc": sum(chunk["loc"] for chunk in unit_chunks),
            "domains": domains,
            "packages": unit_packages,
        })

    # Generate one crate per source package, with predeclared unit-owned module directories.
    crate_members = []
    ownership: dict[str, list[str]] = {}
    for unit in units:
        for package in unit["packages"]:
            ownership.setdefault(package["target"], []).append(unit["id"])

    for package in packages:
        target = ROOT / package["target"]
        crate = package["crate"]
        rel_prefix = os.path.relpath(ROOT / "rust/crates/prelude", target)
        dep_lines = [f'dsh-prelude = {{ path = "{rel_prefix}" }}']
        is_ui = package["source"].startswith("packages/client/") or package["source"] in {"apps/web", "apps/desktop"}
        if is_ui:
            rel_ui = os.path.relpath(ROOT / "rust/crates/ui-prelude", target)
            dep_lines.append(f'dsh-ui-prelude = {{ path = "{rel_ui}" }}')
        cargo = f'''[package]
name = "{crate}"
version = "0.0.0"
edition = "2024"
license = "MIT"
publish = false

[dependencies]
{chr(10).join(dep_lines)}
'''
        write(target / "Cargo.toml", cargo)
        write(target / "src/lib.rs", f"""//! Rust migration crate for `{package['source']}`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod units;
""")
        unit_ids = sorted(set(ownership.get(package["target"], [])))
        mods = []
        for unit_id in unit_ids:
            mods.append(f"pub mod {unit_id};")
            write(target / "src/units" / unit_id / "mod.rs", f"""//! Migration unit `{unit_id}` for `{package['source']}`.
//!
//! Replace this placeholder with the Rust implementation owned by this unit.

""")
        if not mods:
            mods.append("// No migration unit assigned; this crate had no production source files.")
        write(target / "src/units/mod.rs", "\n".join(mods) + "\n")
        crate_members.append(package["target"])

    manifest = {
        "version": 1,
        "implementation_units": IMPLEMENTATION_UNITS,
        "total_production_loc": sum(package["loc"] for package in packages),
        "package_count": len(packages),
        "atomic_chunk_count": len(chunks),
        "workflow_budget": {
            "architecture_agents": 11,
            "implementation_agents": IMPLEMENTATION_UNITS,
            "domain_integration_agents": 5,
            "final_assembly_agents": 1,
            "compile_fix_agents": 10,
            "validation_agents": 4,
            "total": 200,
        },
        "units": units,
    }
    write(RUST / "migration/manifest.json", json.dumps(manifest, indent=2) + "\n")

    workspace_members = [
        "rust/crates/prelude",
        "rust/crates/ui-prelude",
        "rust/crates/core",
        "rust/crates/cordis",
        "rust/crates/host",
        "rust/apps/dsh",
        "rust/apps/dsh-gpui",
    ] + sorted(crate_members)
    # De-duplicate because hand-authored app paths overlap generated app package names.
    workspace_members = sorted(set(workspace_members))
    members = ",\n    ".join(json.dumps(member.removeprefix("rust/")) for member in workspace_members)
    workspace = f'''[workspace]
resolver = "3"
members = [
    {members}
]

[workspace.package]
edition = "2024"
license = "MIT"
publish = false

[workspace.dependencies]
anyhow = "1"
thiserror = "2"
serde = {{ version = "1", features = ["derive"] }}
serde_json = "1"
async-trait = "0.1"
futures = "0.3"
tokio = {{ version = "1", features = ["full"] }}
tracing = "0.1"
tracing-subscriber = {{ version = "0.3", features = ["env-filter"] }}
uuid = {{ version = "1", features = ["v4", "serde"] }}
chrono = {{ version = "0.4", features = ["serde"] }}
bytes = "1"
gpui = "0.2.2"
axum = "0.8"
tower = "0.5"
tower-http = {{ version = "0.6", features = ["trace", "cors"] }}
tokio-tungstenite = "0.27"
reqwest = {{ version = "0.12", features = ["json", "multipart", "stream"] }}
rusqlite = {{ version = "0.36", features = ["bundled"] }}
yaml-rust2 = "0.10"
'''
    write(RUST / "Cargo.toml", workspace)

    stats = {
        "packages": len(packages),
        "chunks": len(chunks),
        "units": len(units),
        "max_unit_loc": max(unit["loc"] for unit in units),
        "min_unit_loc": min(unit["loc"] for unit in units),
        "total_loc": sum(package["loc"] for package in packages),
    }
    print(json.dumps(stats, indent=2))


if __name__ == "__main__":
    generate()
