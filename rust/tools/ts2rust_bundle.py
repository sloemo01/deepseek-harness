#!/usr/bin/env python3
"""Build a deterministic TypeScript-to-Rust migration bundle for one assigned lane.

Usage:
  python3 rust/tools/ts2rust_bundle.py --assignments <assignments.json> --lane <lane> \
    --repo-root <typescript-repo> --tools-root <rewrite-repo> --out <bundle-dir>
"""
import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

def source_path(entry):
    if isinstance(entry, str):
        return entry
    if isinstance(entry, dict) and isinstance(entry.get('path'), str):
        return entry['path']
    return None

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--assignments', required=True)
    parser.add_argument('--lane', required=True)
    parser.add_argument('--repo-root', required=True)
    parser.add_argument('--tools-root', default=str(Path(__file__).resolve().parents[2]))
    parser.add_argument('--out', required=True)
    args = parser.parse_args()

    data = json.load(open(args.assignments))
    lane = None
    if isinstance(data, dict) and 'lanes' in data and isinstance(data['lanes'], list):
        lane = next((x for x in data['lanes'] if x.get('lane') == args.lane), None)
        packages = lane.get('packages', []) if lane else []
        if lane and 'source_files' in lane:
            files = [source_path(x) for x in lane['source_files']]
        elif lane:
            files = [source_path(x) for x in lane.get('files', [])]
        else:
            files = []
    else:
        lane = data.get(args.lane) if isinstance(data, dict) else None
        packages = lane.get('packages', []) if lane else []
        files = [source_path(x) for p in packages for x in p.get('files', [])]
    if lane is None:
        raise SystemExit(f'lane not found: {args.lane}')
    if not files and packages:
        files = [source_path(x) for p in packages for x in p.get('files', [])]
    files = [x for x in files if x and x.endswith(('.ts', '.tsx', '.js', '.mjs'))]
    files = sorted(dict.fromkeys(files))
    if not files:
        raise SystemExit(f'no TypeScript source files found for {args.lane}')

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    ir_path = out / 'ts2rust-ir.json'
    tools = Path(args.tools_root) / 'rust' / 'tools'
    cmd = ['node', str(tools / 'ts2rust-extract.mjs'), '--root', args.repo_root, '--out', str(ir_path), *files]
    subprocess.run(cmd, check=True)
    subprocess.run(['node', str(tools / 'ts2rust-skeleton.mjs'), '--ir', str(ir_path), '--out', str(out)], check=True)
    manifest = {
        'schema': 'dsh-ts2rust-bundle-v1',
        'lane': args.lane,
        'file_count': len(files),
        'files': files,
        'ir': 'ts2rust-ir.json',
        'skeletons': ['types.generated.rs', 'functions.generated.rs', 'components.generated.jsxmap', 'skeleton-index.json'],
    }
    (out / 'bundle-manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(f'wrote {out}: {len(files)} source files')

if __name__ == '__main__':
    main()
