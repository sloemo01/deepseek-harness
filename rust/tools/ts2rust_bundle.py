#!/usr/bin/env python3
"""Build a deterministic TypeScript-to-Rust migration bundle for one assigned lane.

Usage:
  python3 rust/tools/ts2rust_bundle.py --assignments <assignments.json> --lane <lane> \
    --repo-root <typescript-repo> --tools-root <rewrite-repo> --out <bundle-dir>
"""
import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

TEST_NAME = re.compile(r"(?:describe|it|test)\s*\(\s*['\"`]([^'\"`]+)")


def source_path(entry):
    if isinstance(entry, str):
        return entry
    if isinstance(entry, dict) and isinstance(entry.get('path'), str):
        return entry['path']
    return None


def lane_packages_and_files(data, lane_name):
    lane = None
    packages = []
    files = []
    if isinstance(data, dict) and 'lanes' in data and isinstance(data['lanes'], list):
        lane = next((x for x in data['lanes'] if x.get('lane') == lane_name), None)
        packages = lane.get('packages', []) if lane else []
        if lane and 'source_files' in lane:
            files = [source_path(x) for x in lane['source_files']]
        elif lane:
            files = [source_path(x) for x in lane.get('files', [])]
    else:
        lane = data.get(lane_name) if isinstance(data, dict) else None
        packages = lane.get('packages', []) if lane else []
        files = [source_path(x) for p in packages for x in p.get('files', [])]
    if lane is not None and not files and packages:
        files = [source_path(x) for p in packages for x in p.get('files', [])]
    return lane, packages, files


def package_source_paths(packages):
    result = []
    for package in packages:
        if isinstance(package, dict) and isinstance(package.get('source'), str):
            result.append(package['source'])
    return sorted(dict.fromkeys(result))


def summarize_test_file(path, root):
    text = path.read_text(errors='replace')
    return {
        'path': path.relative_to(root).as_posix(),
        'lines': text.count('\n') + 1,
        'bytes': len(text.encode()),
        'sha256': hashlib.sha256(text.encode()).hexdigest(),
        'testNames': sorted(dict.fromkeys(TEST_NAME.findall(text))),
        'expectCount': text.count('expect('),
    }


def fixture_candidates(repo_root, packages):
    root = Path(repo_root).resolve()
    rows = []
    for source in package_source_paths(packages):
        package_root = root / source
        test_paths = set()
        tests_dir = package_root / 'tests'
        if tests_dir.is_dir():
            for pattern in ('**/*.ts', '**/*.tsx', '**/*.js', '**/*.mjs'):
                test_paths.update(tests_dir.glob(pattern))
        src_dir = package_root / 'src'
        if src_dir.is_dir():
            for pattern in ('**/*.spec.ts', '**/*.spec.tsx', '**/*.test.ts', '**/*.test.tsx'):
                test_paths.update(src_dir.glob(pattern))
        files = [summarize_test_file(path, root) for path in sorted(test_paths, key=lambda x: x.as_posix())]
        rows.append({
            'package': source,
            'testFileCount': len(files),
            'testFiles': files,
            'fixtureUse': 'oracle candidates; execute or transliterate each behavior fixture during the owning Rust conversion lane',
        })
    return {
        'schema': 'dsh-ts2rust-fixture-candidates-v1',
        'packages': rows,
        'totals': {
            'packages': len(rows),
            'packagesWithTests': sum(1 for row in rows if row['testFileCount']),
            'testFiles': sum(row['testFileCount'] for row in rows),
            'testNames': sum(len(test['testNames']) for row in rows for test in row['testFiles']),
        },
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--assignments', required=True)
    parser.add_argument('--lane', required=True)
    parser.add_argument('--repo-root', required=True)
    parser.add_argument('--tools-root', default=str(Path(__file__).resolve().parents[2]))
    parser.add_argument('--out', required=True)
    args = parser.parse_args()

    data = json.load(open(args.assignments))
    lane, packages, files = lane_packages_and_files(data, args.lane)
    if lane is None:
        raise SystemExit(f'lane not found: {args.lane}')
    files = [x for x in files if x and x.endswith(('.ts', '.tsx', '.js', '.mjs', '.css'))]
    files = sorted(dict.fromkeys(files))
    if not files:
        raise SystemExit(f'no TypeScript/style source files found for {args.lane}')
    root = Path(args.repo_root).resolve()
    missing = [x for x in files if not (root / x).is_file()]
    if missing:
        raise SystemExit('assigned source files missing: ' + ', '.join(missing))
    stylesheet_files = [x for x in files if x.endswith('.css')]
    typescript_files = [x for x in files if not x.endswith('.css')]
    if not typescript_files:
        raise SystemExit(f'no TypeScript source files found for {args.lane}')

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    ir_path = out / 'ts2rust-ir.json'
    styles_path = out / 'styles.generated.json'
    style_map_path = out / 'style-token-map.generated.json'
    tools = Path(args.tools_root) / 'rust' / 'tools'
    cmd = ['node', str(tools / 'ts2rust-extract.mjs'), '--root', args.repo_root, '--out', str(ir_path), *typescript_files]
    subprocess.run(cmd, check=True)
    subprocess.run([
        sys.executable, str(tools / 'ts2rust-style-extract.py'), '--root', args.repo_root,
        '--out', str(styles_path), *stylesheet_files,
    ], check=True)
    subprocess.run([
        'node', str(tools / 'ts2rust-skeleton.mjs'), '--ir', str(ir_path), '--out', str(out),
        '--styles', str(styles_path),
    ], check=True)
    subprocess.run([
        sys.executable, str(tools / 'ts2rust-style-map.py'), '--ir', str(ir_path),
        '--styles', str(styles_path), '--out', str(style_map_path),
    ], check=True)
    fixtures = fixture_candidates(args.repo_root, packages)
    (out / 'fixtures.generated.json').write_text(json.dumps(fixtures, indent=2) + '\n')
    manifest = {
        'schema': 'dsh-ts2rust-bundle-v3',
        'lane': args.lane,
        'file_count': len(files),
        'typescript_file_count': len(typescript_files),
        'stylesheet_file_count': len(stylesheet_files),
        'files': files,
        'ir': 'ts2rust-ir.json',
        'skeletons': ['types.generated.rs', 'functions.generated.rs', 'components.generated.jsxmap', 'skeleton-index.json', 'type-conversion-notes.json'],
        'styles': 'styles.generated.json',
        'styleTokenMap': 'style-token-map.generated.json',
        'fixtures': 'fixtures.generated.json',
    }
    (out / 'bundle-manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(
        f"wrote {out}: {len(typescript_files)} TypeScript source files, "
        f"{len(stylesheet_files)} stylesheets, {fixtures['totals']['testFiles']} oracle test files"
    )


if __name__ == '__main__':
    main()
