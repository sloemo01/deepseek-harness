import asyncio
import json
from pathlib import Path

ROOT = Path("/Users/devin/repos/deepseek-harness")
MANIFEST_PATH = ROOT / "rust/migration/manifest.json"
REPO = "sloemo01/deepseek-harness"
BASE_BRANCH = "gpui-rust-rewrite"
ORIGINAL_REPO = "deepseek-ai/deepseek-harness"
MAIN_CHECKOUT = "/Users/devin/repos/deepseek-harness"
WORKTREE_ROOT = "/Users/devin/dsh-shared-agent-worktrees"
CARGO_TARGET = "/Users/devin/dsh-shared-cargo-target/target"
REMOTE = "fork"


def worktree_setup(label, branch, start_ref):
    path = f"{WORKTREE_ROOT}/{label}"
    return f"""Shared-VM isolation setup (mandatory):
1. You are one of at most 3 agents sharing this VM. Never edit or switch branches in `{MAIN_CHECKOUT}` directly, and never touch another agent's worktree.
2. Use your own isolated worktree exactly at `{path}`, preserving prior work if a retry already created it or pushed the branch:
   - If `{path}` already exists as a git worktree, reuse it and inspect its current state before editing; do not reset it.
   - Otherwise run `git -C {MAIN_CHECKOUT} fetch {REMOTE} '+refs/heads/*:refs/remotes/{REMOTE}/*'`.
   - If branch `{branch}` already exists locally or as `refs/remotes/{REMOTE}/{branch}`, add the worktree with `git -C {MAIN_CHECKOUT} worktree add --force {path} {branch}`.
   - Otherwise create it with `git -C {MAIN_CHECKOUT} worktree add --force -b {branch} {path} {REMOTE}/{start_ref}`.
3. Work only inside `{path}`. Use `CARGO_TARGET_DIR={CARGO_TARGET}` for every cargo command so agents share compilation cache safely.
4. Commit there and push with `git push {REMOTE} HEAD:refs/heads/{branch}`. Do not open a PR. Never use force-push.
5. Before finishing, after every change is pushed, remove only your own worktree with `git -C {MAIN_CHECKOUT} worktree remove --force {path}` to preserve shared disk space. Never remove another agent's worktree. If you are not finished or have unpushed work, leave the worktree intact and explain why.
"""

USER_REQUEST = """https://github.com/deepseek-ai/deepseek-harness rewrite this application to gpui ui same, backend same all same but in gpui the whole thing should look behave feel and work the same in gpui, u can clone and do what is necessary, and use 100 subagents

Follow-up requirements:
- "do 200 subagents fuck i want same ui and every pixel for pixel gpui clone"
- "write backend whole thing in rust"
- "put all agents in swe 2.1 free"
- User authorized the only available free execution route: "Yes — use shared-VM agents, max 3 concurrent"
- User decided plugin parity strategy: "Hybrid: native Rust core plus a JS compatibility bridge for existing plugins"
"""

DOMAINS = [
    "architecture-plugin-system",
    "architecture-core-runtime",
    "architecture-model-layer",
    "architecture-tools-execution",
    "architecture-api-host",
    "architecture-ui-foundation",
    "architecture-ui-conversation",
    "architecture-ui-workspace",
    "architecture-ui-settings",
    "architecture-apps-shell",
    "architecture-experimental-support",
]

DOMAIN_TITLES = {
    "architecture-plugin-system": "Cordis plugin system, boot, bundles, presets, and extension composition",
    "architecture-core-runtime": "sessions, durable events, agent loop, compaction, context, and storage",
    "architecture-model-layer": "LLM providers, streaming, model vocabulary, and Typert",
    "architecture-tools-execution": "filesystem, shell, subprocess, sandbox, terminal, SSH, LSP, web, browser/computer use, MCP, and PTC",
    "architecture-api-host": "remote API, gateway, controllers, authentication, SDK, ACP, interaction, credentials, and account",
    "architecture-ui-foundation": "client connection, store, locale, theme, primitives, layout, renderer, shortcuts, and shared UI infrastructure",
    "architecture-ui-conversation": "chat, conversation, sessions, approvals, feedback, renderer, and user-question UI",
    "architecture-ui-workspace": "workspace, files, terminal, browser, document preview, deliverables, and file-action UI",
    "architecture-ui-settings": "settings, plugin management/market, agent teams/presets, workflows, jobs, schedules, and skill UI",
    "architecture-apps-shell": "CLI, desktop shell behavior, web compatibility surface, Python runtime, and packaging",
    "architecture-experimental-support": "experimental capabilities plus test-support and utility packages",
}

ARCH_SCHEMA = {
    "type": "object",
    "properties": {
        "domain": {"type": "string"},
        "contract_summary": {"type": "string"},
        "parity_invariants": {"type": "string"},
        "implementation_guidance": {"type": "string"},
        "integration_risks": {"type": "string"},
    },
    "required": ["domain", "contract_summary", "parity_invariants", "implementation_guidance", "integration_risks"],
}

IMPL_SCHEMA = {
    "type": "object",
    "properties": {
        "unit": {"type": "string"},
        "branch": {"type": "string"},
        "status": {"type": "string"},
        "summary": {"type": "string"},
        "compile_passed": {"type": "boolean"},
        "compile_command": {"type": "string"},
        "remaining_gaps": {"type": "string"},
    },
    "required": ["unit", "branch", "status", "summary", "compile_passed", "compile_command", "remaining_gaps"],
}

INTEGRATION_SCHEMA = {
    "type": "object",
    "properties": {
        "group": {"type": "string"},
        "branch": {"type": "string"},
        "merged_count": {"type": "number"},
        "status": {"type": "string"},
        "summary": {"type": "string"},
        "remaining_gaps": {"type": "string"},
    },
    "required": ["group", "branch", "merged_count", "status", "summary", "remaining_gaps"],
}

FIX_SCHEMA = {
    "type": "object",
    "properties": {
        "area": {"type": "string"},
        "branch": {"type": "string"},
        "status": {"type": "string"},
        "summary": {"type": "string"},
        "remaining_gaps": {"type": "string"},
    },
    "required": ["area", "branch", "status", "summary", "remaining_gaps"],
}

ASSEMBLY_SCHEMA = {
    "type": "object",
    "properties": {
        "branch": {"type": "string"},
        "status": {"type": "string"},
        "summary": {"type": "string"},
        "remaining_gaps": {"type": "string"},
    },
    "required": ["branch", "status", "summary", "remaining_gaps"],
}

VALIDATION_SCHEMA = {
    "type": "object",
    "properties": {
        "kind": {"type": "string"},
        "status": {"type": "string"},
        "summary": {"type": "string"},
        "critical_gaps": {"type": "string"},
        "recommendation": {"type": "string"},
    },
    "required": ["kind", "status", "summary", "critical_gaps", "recommendation"],
}


def compact_unit(unit):
    return {
        "id": unit["id"],
        "loc": unit["loc"],
        "domain": unit["domains"][0],
        "packages": unit["packages"],
    }


def architecture_prompt(domain):
    title = DOMAIN_TITLES[domain]
    return f"""You are one of 11 architecture-mapping agents in an exactly 200-agent full Rust rewrite of DeepSeek Harness.

USER REQUEST (verbatim):
{USER_REQUEST}

Repository: {REPO}, a fork of {ORIGINAL_REPO}. Inspect the original TypeScript implementation in `{MAIN_CHECKOUT}`. You share this VM with other agents: read only, and do not edit, commit, switch branches, or push anything.

Your domain is `{domain}`: {title}.

Produce the implementation contract that Rust migration agents must follow. Read the relevant package READMEs, source, tests, wire/session types, configuration, locale files, CSS, and docs. Be concrete and evidence-based; do not guess.

Cover, as applicable:
- exact externally visible behavior and invariants;
- service/API/trait boundaries and dependency direction;
- durable session events, persistence formats, ordering, cancellation, lifecycle/disposal semantics;
- HTTP/Remote RPC/WebSocket/stream contracts and authentication behavior;
- model/tool/plugin behavior and failure semantics;
- UI information architecture, exact visual/copy/interaction invariants, localization, keyboard/focus/scroll behavior;
- recommended Rust crate/module mapping using the scaffold under `rust/`;
- cross-domain integration risks and the mistakes implementation agents are most likely to make.

Return structured output only. Make `implementation_guidance` detailed enough that an implementation agent can start without talking to you.
"""


def implementation_prompt(unit, architecture):
    unit_json = json.dumps(compact_unit(unit), sort_keys=True, separators=(",", ":"))
    crates = sorted({pkg["crate"] for pkg in unit["packages"]})
    scopes = sorted({pkg["target_scope"] for pkg in unit["packages"]})
    sources = sorted({pkg["source"] for pkg in unit["packages"]})
    domain = unit["domains"][0]
    branch = f"devin/gpui-{unit['id']}"
    checks = " && ".join(f"cargo check -p {crate}" for crate in crates[:8])
    arch_text = json.dumps(architecture, sort_keys=True)
    return f"""You are implementation agent `{unit['id']}` in an exactly 200-agent full Rust rewrite of DeepSeek Harness.

USER REQUEST (verbatim):
{USER_REQUEST}

Repository: {REPO}, a fork of {ORIGINAL_REPO}.
Base branch: `{BASE_BRANCH}` (contains the compiling Rust scaffold and migration manifest).
Your output branch must be `{branch}`.

{worktree_setup(unit["id"], branch, BASE_BRANCH)}

Assigned migration unit (authoritative JSON):
{unit_json}

Architecture contract for `{domain}`:
{arch_text}

You must rewrite the assigned production source files into Rust. The TypeScript source files are the oracle. Also read neighboring source, package READMEs, locale/CSS/assets, and tests as behavioral evidence even though tests are not assigned as input files. If `rust/migration/fusion/` exists in your checkout, read every relevant audit/report there before implementing; those reports are additional guidance, not a substitute for the TypeScript oracle. Use `rust/migration/asset-inventory.json` to locate every icon, image, font, style, theme, and locale file relevant to your assigned packages; visual assets and localized copy are in scope, not optional.

Hard ownership rules:
- Write only inside these unit-owned directories: {json.dumps(scopes)}.
- You may make minimal dependency edits only in these crate manifests: {json.dumps(crates)}. Union dependencies; never remove another dependency.
- Never edit another unit directory, shared workspace files, generated `src/units/mod.rs`, the original TypeScript, tests, docs, or files outside your assigned crates.
- Do not delete or replace the migration scaffold outside your ownership.

Implementation requirements:
- Implement behavior, not a superficial syntax transliteration and not a skeleton. No TODO-only modules.
- Preserve externally visible behavior exactly: wire protocols, persistence/session event ordering, configuration semantics, error behavior, cancellation/lifecycle, streaming, model/tool behavior, localization, UI copy, keyboard/focus/scroll behavior, geometry, color, typography, hover/active states, overflow/truncation, icons, animations, and platform shell behavior.
- Backend code must be native Rust except for the user-approved hybrid compatibility seam: isolate legacy `cordis.yml` `!!js` evaluation and existing JavaScript plugin execution behind a narrow JavaScript compatibility bridge. Keep the core, product behavior, and all new implementation native Rust; do not use the bridge for product UI or as a general shortcut. UI code must be native GPUI Rust. Do not embed Electron, a browser, a WebView, React, or a TypeScript runtime as the product UI.
- Where a contract crosses into another unimplemented unit, define the narrowest local Rust trait/facade in your owned module and document the integration point in `README.md` inside the unit directory. Do not invent a different external behavior.
- For generated catalogs/locales/theme values, preserve data exactly; use Rust constants or generated static data inside your unit.
- For GPUI components, use the existing `dsh-ui-prelude`/gpui surface and encode spacing, typography, color, and layout as faithfully as gpui allows.
- Keep public items documented enough for integration agents to wire them.

Validation before finishing:
1. Run `cargo fmt`.
2. Run from `rust/`: `{checks}`. Fix every compile error caused by your code. If a cross-unit contract makes compilation impossible, document the precise missing contract in `remaining_gaps` and still implement all local behavior.
3. Review your diff for ownership violations before committing.
4. Commit all owned changes and push `HEAD:{branch}`.

Return structured output only. `status` must be one of `implemented`, `implemented-with-gaps`, or `blocked`. `summary` must name the most important behaviors implemented. `remaining_gaps` must be precise, not generic.
"""


def integration_prompt(group, domains, units, results):
    slug = group.lower().replace("_", "-")
    branch = f"devin/gpui-integrate-{slug}"
    unit_lines = []
    result_by_unit = {item.get("unit"): item for item in results if isinstance(item, dict)}
    for unit in units:
        uid = unit["id"]
        result = result_by_unit.get(uid, {})
        status = result.get("status", "no-result")
        gaps = result.get("remaining_gaps", "")[:700]
        unit_lines.append({
            "unit": uid,
            "branch": f"devin/gpui-{uid}",
            "domain": unit["domains"][0],
            "reported_status": status,
            "reported_gaps": gaps,
            "target_scopes": sorted({pkg["target_scope"] for pkg in unit["packages"]}),
        })
    units_json = json.dumps(unit_lines, sort_keys=True)
    return f"""You are domain integration agent `{group}` in the full Rust rewrite of DeepSeek Harness.

USER REQUEST (verbatim):
{USER_REQUEST}

Repository: {REPO}. Base branch: `{BASE_BRANCH}`. Output branch: `{branch}`.

Integrate the implementation branches for domains {json.dumps(domains)}. Unit branch inventory and reported gaps:
{units_json}

{worktree_setup(f"integrate-{slug}", branch, BASE_BRANCH)}
After creating the worktree, fetch and merge every listed implementation branch that exists from `{REMOTE}`. Do not open a PR.

Integration rules:
- Preserve all implementation work. Unit directories are disjoint by design; resolve Cargo.toml and other rare conflicts by unioning dependencies/config, never by deleting implementations.
- If an implementation branch is missing, continue with the rest and report it.
- Wire crate-local module graphs and re-export usable APIs without moving behavior outside owned migration crates.
- Keep GPUI UI native and backend behavior unchanged. Do not introduce a WebView/Electron shortcut.
- Fix compile errors caused by merge integration within these domains only. Do not rewrite another domain's public contract.
- Run `cargo fmt` and the most focused cargo checks covering these domains; then run broader checks if useful.
- Commit and push `HEAD:{branch}`.

Return structured output only.
"""


def compile_fix_prompt(area, domains, source_branch):
    if isinstance(domains, str):
        domains = [domains]
    domain_text = ", ".join(domains)
    slug = area.lower().replace("_", "-")
    branch = f"devin/gpui-compile-{slug}"
    return f"""You are compile-fix agent `{area}` in the full Rust rewrite of DeepSeek Harness.

USER REQUEST (verbatim):
{USER_REQUEST}

Repository: {REPO}. Input branch: `{source_branch}`. Output branch: `{branch}`.
{worktree_setup(f"compile-{slug}", branch, source_branch)}
Do not open a PR.

Your compile-fix area is `{area}` corresponding to migration domains `{domain_text}`. Fix build/type/module integration failures only in crates whose source domains are `{domain_text}`. Use `rust/migration/manifest.json` to identify those crates. Do not edit crates owned by another area except for narrow public contract corrections absolutely required to compile, and document any such edit.

Focus on making the real implementation compile, not deleting behavior. Never fix errors by emptying modules, deleting units, or replacing behavior with placeholders. Preserve GPUI-native UI and exact backend behavior. Run `cargo fmt` and focused cargo checks; finish with the broadest cargo check that is practical. Commit and push `HEAD:{branch}`.

Return structured output only.
"""


def assembly_prompt(domain_branches, fix_branches):
    return f"""You are the final assembly agent in the full Rust rewrite of DeepSeek Harness.

USER REQUEST (verbatim):
{USER_REQUEST}

Repository: {REPO}. Base branch: `{BASE_BRANCH}`. Output branch: `devin/gpui-assembled`.

{worktree_setup("final-assembly", "devin/gpui-assembled", BASE_BRANCH)}
Merge these domain integration branches first: {json.dumps(domain_branches)}. Then merge these compile-fix branches: {json.dumps(fix_branches)}. Fetch each from `{REMOTE}`; if a branch is missing, continue and report it. Do not open a PR.

Resolve conflicts by preserving implementation behavior and unioning dependencies. Never resolve by deleting migration units. After merging, fix cross-domain compile errors narrowly, run `cargo fmt` and `cargo check --workspace` from `rust/`, and push `HEAD:devin/gpui-assembled`.

Return structured output only.
"""


def validation_prompt(kind, branch):
    validation_branch = f"devin/gpui-validation-{kind}"
    details = {
        "backend-behavior": "Compare the Rust backend architecture and implemented behavior against the TypeScript backend: plugin lifecycle, agent loop, session events, tools, persistence, cancellation, streaming, and error behavior.",
        "protocol-persistence": "Compare wire protocols, Remote RPC shapes, WebSocket stream behavior, authentication admission, HTTP routes, config semantics, SQLite/JSONL/session persistence, and SDK/API compatibility.",
        "gpui-visual": "Compare the GPUI UI against the React/Web UI pixel-for-pixel: layout geometry, spacing, typography, color, icons, focus/hover/active states, scrolling, overflow, truncation, localization, keyboard interaction, and platform shell behavior. Do not accept WebView/Electron embedding.",
        "launch-packaging": "Validate CLI/desktop launch, Rust workspace composition, packaging implications, platform behavior, startup/shutdown lifecycle, and practical build/run instructions.",
    }[kind]
    return f"""You are validation agent `{kind}` in the full Rust rewrite of DeepSeek Harness.

USER REQUEST (verbatim):
{USER_REQUEST}

Repository: {REPO}. Validate branch `{branch}`.
{worktree_setup(f"validate-{kind}", validation_branch, branch)}
Prefer read-only validation; if you make a tiny correction, commit and push it to `{validation_branch}` and report it. Do not open a PR.

Validation focus: {details}

Inspect the actual implementation and compare it to the original TypeScript source, tests, docs, snapshots, and UI assets. Run focused compile/tests/smokes where useful. Distinguish verified parity from inference. Report critical gaps precisely with file/crate references and prioritize what must be fixed before the user can run the clone.

Return structured output only.
"""


SHARED_AGENT_LIMIT = asyncio.Semaphore(3)


async def safe_agent(prompt, phase, schema, label, fallback):
    try:
        # User explicitly authorized: "Yes — use shared-VM agents, max 3 concurrent"
        async with SHARED_AGENT_LIMIT:
            return await agent(
                prompt,
                phase=phase,
                schema=schema,
                label=label,
                vm_mode="shared",
                soft_time_limit_minutes=60,
            )
    except Exception as exc:
        result = dict(fallback)
        result["status"] = "agent-error"
        result["summary"] = f"Agent failed before returning structured output: {exc}"
        if "remaining_gaps" in result:
            result["remaining_gaps"] = result["summary"]
        if "critical_gaps" in result:
            result["critical_gaps"] = result["summary"]
        return result


async def main():
    manifest = json.loads(MANIFEST_PATH.read_text())
    units = manifest["units"]
    assert len(units) == 169, len(units)

    implementation_labels = [unit["id"] for unit in units]
    await register_workflow({
        "name": "deepseek-harness-rust-gpui-200",
        "description": "Exactly 200 shared-VM agents rewriting DeepSeek Harness backend and UI in Rust/GPUI",
        "product": "DeepSeek Harness Rust/GPUI migration",
        "soft_time_limit_minutes": 60,
        "phases": [
            {"title": "architecture", "detail": "Map exact domain contracts", "count": 11},
            {"title": "implementation", "detail": "Rewrite assigned production source in Rust/GPUI", "count": 169, "labels": implementation_labels},
            {"title": "domain-integration", "detail": "Merge and wire implementation branches by domain", "count": 5},
            {"title": "compile-fix", "detail": "Fix domain compile and type integration failures", "count": 10},
            {"title": "final-assembly", "detail": "Assemble all migration domains", "count": 1},
            {"title": "validation", "detail": "Validate backend, protocol, visual, and launch parity", "count": 4},
        ],
    })

    log("stage architecture: 11 agents")
    architecture_results = await parallel([
        (lambda domain=domain: safe_agent(
            architecture_prompt(domain),
            "architecture",
            ARCH_SCHEMA,
            f"arch-{domain.removeprefix('architecture-')}",
            {"domain": domain, "contract_summary": "", "parity_invariants": "", "implementation_guidance": "", "integration_risks": ""},
        ))
        for domain in DOMAINS
    ])
    architecture = {item.get("domain", domain): item for item, domain in zip(architecture_results, DOMAINS)}
    for domain in DOMAINS:
        architecture.setdefault(domain, {
            "domain": domain,
            "contract_summary": "Architecture agent failed; use the TypeScript source, tests, READMEs, and wire/session types as the authoritative contract.",
            "parity_invariants": "Preserve externally visible behavior exactly.",
            "implementation_guidance": "Implement production behavior in Rust/GPUI with no skeleton-only output.",
            "integration_risks": "Cross-unit contracts require narrow facades and precise documentation.",
        })

    log("stage implementation: 169 agents")

    async def run_implementation(unit):
        domain = unit["domains"][0]
        return await safe_agent(
            implementation_prompt(unit, architecture[domain]),
            "implementation",
            IMPL_SCHEMA,
            unit["id"],
            {"unit": unit["id"], "branch": f"devin/gpui-{unit['id']}", "status": "agent-error", "summary": "", "compile_passed": False, "compile_command": "", "remaining_gaps": ""},
        )

    implementation_results = await parallel([
        (lambda unit=unit: run_implementation(unit))
        for unit in units
    ])

    log("stage domain integration: 5 agents")
    groups = [
        ("plugin-core", ["architecture-plugin-system", "architecture-core-runtime"]),
        ("model-tools", ["architecture-model-layer", "architecture-tools-execution"]),
        ("api-apps", ["architecture-api-host", "architecture-apps-shell"]),
        ("ui-core", ["architecture-ui-foundation", "architecture-ui-conversation"]),
        ("ui-ops-experimental", ["architecture-ui-workspace", "architecture-ui-settings", "architecture-experimental-support"]),
    ]

    async def run_integration(group, domains):
        group_units = [unit for unit in units if unit["domains"][0] in domains]
        return await safe_agent(
            integration_prompt(group, domains, group_units, implementation_results),
            "domain-integration",
            INTEGRATION_SCHEMA,
            f"integrate-{group}",
            {"group": group, "branch": f"devin/gpui-integrate-{group}", "merged_count": 0, "status": "agent-error", "summary": "", "remaining_gaps": ""},
        )

    integration_results = await parallel([
        (lambda group=group, domains=domains: run_integration(group, domains))
        for group, domains in groups
    ])
    integration_by_group = {item.get("group", group): item for item, (group, _) in zip(integration_results, groups)}
    for group, _ in groups:
        integration_by_group.setdefault(group, {"group": group, "branch": f"devin/gpui-integrate-{group}"})

    log("stage compile fixing: 10 agents")
    compile_areas = [
        ("plugin-system", "architecture-plugin-system", "plugin-core"),
        ("core-runtime", "architecture-core-runtime", "plugin-core"),
        ("model-and-tools", "architecture-model-layer", "model-tools"),
        ("tools-execution", "architecture-tools-execution", "model-tools"),
        ("api-host", "architecture-api-host", "api-apps"),
        ("apps-shell", "architecture-apps-shell", "api-apps"),
        ("ui-foundation", "architecture-ui-foundation", "ui-core"),
        ("ui-conversation", "architecture-ui-conversation", "ui-core"),
        ("ui-workspace-settings", ["architecture-ui-workspace", "architecture-ui-settings"], "ui-ops-experimental"),
        ("experimental-support", "architecture-experimental-support", "ui-ops-experimental"),
    ]

    async def run_compile_fix(area, domain, group):
        source_branch = integration_by_group[group].get("branch", f"devin/gpui-integrate-{group}")
        return await safe_agent(
            compile_fix_prompt(area, domain, source_branch),
            "compile-fix",
            FIX_SCHEMA,
            f"compile-{area}",
            {"area": area, "branch": f"devin/gpui-compile-{area.lower().replace('_', '-')}", "status": "agent-error", "summary": "", "remaining_gaps": ""},
        )

    compile_results = await parallel([
        (lambda area=area, domain=domain, group=group: run_compile_fix(area, domain, group))
        for area, domain, group in compile_areas
    ])

    log("stage final assembly")
    domain_branches = [integration_by_group[group].get("branch", f"devin/gpui-integrate-{group}") for group, _ in groups]
    fix_branches = [item.get("branch", f"devin/gpui-compile-{area.lower().replace('_', '-')}") for item, (area, _, _) in zip(compile_results, compile_areas)]
    assembly = await safe_agent(
        assembly_prompt(domain_branches, fix_branches),
        "final-assembly",
        ASSEMBLY_SCHEMA,
        "final-assembly",
        {"branch": "devin/gpui-assembled", "status": "agent-error", "summary": "", "remaining_gaps": ""},
    )
    assembled_branch = assembly.get("branch", "devin/gpui-assembled")

    log("stage validation: 4 agents")
    validation_kinds = ["backend-behavior", "protocol-persistence", "gpui-visual", "launch-packaging"]
    validation_results = await parallel([
        (lambda kind=kind: safe_agent(
            validation_prompt(kind, assembled_branch),
            "validation",
            VALIDATION_SCHEMA,
            f"validate-{kind}",
            {"kind": kind, "status": "agent-error", "summary": "", "critical_gaps": "", "recommendation": ""},
        ))
        for kind in validation_kinds
    ])

    implemented = sum(1 for item in implementation_results if item.get("status") == "implemented")
    with_gaps = sum(1 for item in implementation_results if item.get("status") == "implemented-with-gaps")
    errors = sum(1 for item in implementation_results if item.get("status") not in {"implemented", "implemented-with-gaps"})
    log(f"implementation status: {implemented} implemented, {with_gaps} implemented-with-gaps, {errors} blocked/error")
    log(f"assembled branch: {assembled_branch}; assembly status: {assembly.get('status')}")
    for item in validation_results:
        log(f"validation {item.get('kind')}: {item.get('status')} — {item.get('summary', '')[:500]}")


asyncio.run(main())
