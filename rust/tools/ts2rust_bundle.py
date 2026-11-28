#!/usr/bin/env python3
"""Build a deterministic TypeScript-to-Rust migration bundle for one assigned lane.

Usage:
  python3 rust/tools/ts2rust_bundle.py --assignments <assignments.json> --lane <lane> \
    --repo-root <typescript-repo> --tools-root <rewrite-repo> --out <bundle-dir>
"""
import argparse
import hashlib
import json
import posixpath
import re
import subprocess
import sys
from pathlib import Path

TEST_NAME = re.compile(r"(?:describe|it|test)\s*\(\s*['\"`]([^'\"`]+)")
ASSET_MEDIA_TYPES = {
    '.svg': 'image/svg+xml',
    '.png': 'image/png',
    '.webp': 'image/webp',
    '.jpg': 'image/jpeg',
    '.jpeg': 'image/jpeg',
    '.gif': 'image/gif',
    '.woff': 'font/woff',
    '.woff2': 'font/woff2',
    '.ttf': 'font/ttf',
    '.otf': 'font/otf',
    '.ico': 'image/x-icon',
    '.icns': 'image/x-icns',
}
STYLESHEET_REQUEST = re.compile(r'\.css(?:\?inline)?$', re.I)
CSS_URL = re.compile(r'url\(\s*([\'\"]?)(.*?)\1\s*\)', re.I | re.S)
SKIP_CSS_URL_SCHEMES = ('data:', 'http:', 'https:', 'blob:', 'var:', '#')
SKIP_PACKAGE_FILE_PARTS = {'node_modules', 'lib', 'dist', 'target'}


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


def split_suffix(specifier):
    """Split a module or URL into its resolvable path and exact query/hash suffix."""
    cut = len(specifier)
    for marker in ('?', '#'):
        index = specifier.find(marker)
        if index >= 0:
            cut = min(cut, index)
    return specifier[:cut], specifier[cut:]


def asset_media_type(path):
    return ASSET_MEDIA_TYPES.get(posixpath.splitext(path)[1].lower())


def repo_join(base_file, specifier):
    """Resolve a relative repository-local specifier without leaving the repository."""
    path, suffix = split_suffix(specifier)
    joined = posixpath.normpath(posixpath.join(posixpath.dirname(base_file), path))
    if joined.startswith('../') or joined == '..' or posixpath.isabs(joined):
        return None, suffix
    return joined, suffix


def file_digest(path):
    data = path.read_bytes()
    return {
        'bytes': len(data),
        'sha256': hashlib.sha256(data).hexdigest(),
    }


def resolution(root, resolved_path):
    if resolved_path is None:
        return {'status': 'external-or-out-of-root'}
    absolute = root / resolved_path
    if not absolute.is_file():
        return {'status': 'missing', 'resolved': resolved_path}
    return {'status': 'resolved', 'resolved': resolved_path, **file_digest(absolute)}


def workspace_package_index(root):
    """Map workspace package names to repository-relative roots for source-plane resolution."""
    result = {}
    for pattern in ('packages/*/*/package.json', 'apps/*/package.json'):
        for manifest in sorted(root.glob(pattern), key=lambda item: item.as_posix()):
            try:
                name = json.loads(manifest.read_text()).get('name')
            except (OSError, json.JSONDecodeError):
                continue
            if isinstance(name, str) and name:
                result[name] = manifest.parent.relative_to(root).as_posix()
    return result


def export_target(value):
    if isinstance(value, str):
        return value
    if isinstance(value, dict):
        for key in ('default', 'types'):
            if isinstance(value.get(key), str):
                return value[key]
    return None


def resolve_workspace_specifier(root, packages_by_name, specifier):
    """Resolve a bare workspace package subpath to its source-plane file when possible.

    Published CSS subpaths often target `lib/styles` while a migration lane
    must consume the source input under `src/styles`; the candidates therefore
    include the exact export target and its source-plane counterpart. Missing
    candidates remain missing rather than being silently discarded.
    """
    clean, _suffix = split_suffix(specifier)
    for name in sorted(packages_by_name, key=len, reverse=True):
        if clean != name and not clean.startswith(name + '/'):
            continue
        subpath = clean[len(name):].lstrip('/')
        if not subpath:
            return None
        package_root = packages_by_name[name]
        candidates = [posixpath.normpath(posixpath.join(package_root, subpath))]
        manifest_path = root / package_root / 'package.json'
        try:
            manifest = json.loads(manifest_path.read_text())
        except (OSError, json.JSONDecodeError):
            manifest = {}
        target = export_target((manifest.get('exports') or {}).get('./' + subpath))
        if target and target.startswith('./'):
            target_path = posixpath.normpath(posixpath.join(package_root, target[2:]))
            candidates.append(target_path)
            if target.startswith('./lib/'):
                source_rest = target[len('./lib/'):]
                candidates.append(posixpath.normpath(posixpath.join(package_root, 'src', source_rest)))
        base = posixpath.basename(subpath)
        candidates.extend([
            posixpath.normpath(posixpath.join(package_root, 'src', subpath)),
            posixpath.normpath(posixpath.join(package_root, 'src', 'styles', base)),
        ])
        for candidate in dict.fromkeys(candidates):
            if (root / candidate).is_file():
                return candidate
        return candidates[0]
    return None


def collect_package_asset_inventory(root, packages):
    """Inventory every visual/font input below assigned package roots.

    The inventory is intentionally broader than the client runtime asset rule:
    package icons, documentation previews, installer artwork, font licenses'
    sibling font binaries, and test fixtures are all conversion inputs even
    when no TypeScript module imports them directly.
    """
    rows = []
    seen = set()
    for source in package_source_paths(packages):
        package_root = root / source
        if not package_root.is_dir():
            continue
        for path in sorted(package_root.rglob('*'), key=lambda item: item.as_posix()):
            if not path.is_file():
                continue
            relative = path.relative_to(root).as_posix()
            parts = set(path.relative_to(package_root).parts[:-1])
            if parts & SKIP_PACKAGE_FILE_PARTS or relative in seen:
                continue
            media_type = asset_media_type(path.name)
            if media_type is None:
                continue
            seen.add(relative)
            rows.append({
                'package': source,
                'path': relative,
                'extension': posixpath.splitext(path.name)[1].lower(),
                'mediaType': media_type,
                **file_digest(path),
            })
    return rows


def asset_manifest(repo_root, packages, ir_path, lane):
    """Build the exact visual-input manifest for one extraction bundle.

    TypeScript imports alone do not carry asset bytes, and CSS `url()` inputs
    are invisible to the TypeScript AST extractor. This post-pass resolves both
    reference forms, records exact file digests, and leaves unresolved inputs
    explicit instead of silently dropping them.
    """
    root = Path(repo_root).resolve()
    packages_by_name = workspace_package_index(root)
    ir = json.loads(ir_path.read_text())
    references = []
    resolved_asset_paths = set()
    style_imports = {}

    def add_resolution(row, base_file):
        path = row['path']
        if path.startswith('.'):
            resolved, _ = repo_join(base_file, row['specifier'] if row['kind'] == 'import' else row['url'])
        else:
            resolved = resolve_workspace_specifier(root, packages_by_name, row['specifier'] if row['kind'] == 'import' else row['url'])
        row.update(resolution(root, resolved))
        if row['status'] == 'resolved':
            resolved_asset_paths.add(row['resolved'])
        return row

    for file in ir.get('files', []):
        source = file['path']
        for imported in file.get('imports', []):
            specifier = imported.get('module', '')
            clean, _suffix = split_suffix(specifier)
            media_type = asset_media_type(clean)
            if media_type is not None:
                clause = imported.get('clause') or {}
                if clause.get('sideEffectOnly'):
                    binding = None
                elif clause.get('default'):
                    binding = clause['default']
                elif clause.get('namespace'):
                    binding = clause['namespace']
                else:
                    binding = ','.join(x.get('local', '') for x in clause.get('named', [])) or None
                row = {
                    'kind': 'import',
                    'source': source,
                    'specifier': specifier,
                    'path': clean,
                    'suffix': _suffix,
                    'binding': binding,
                    'typeOnly': bool(imported.get('typeOnly')),
                    'extension': posixpath.splitext(clean)[1].lower(),
                    'mediaType': media_type,
                }
                references.append(add_resolution(row, source))
            elif STYLESHEET_REQUEST.search(clean):
                style_imports.setdefault((source, specifier), imported)

    style_inputs = []
    stylesheet_assets = []
    for (source, specifier), imported in sorted(style_imports.items()):
        clean, suffix = split_suffix(specifier)
        resolved = None
        if clean.startswith('.'):
            resolved, _ = repo_join(source, specifier)
        else:
            resolved = resolve_workspace_specifier(root, packages_by_name, specifier)
        row = {
            'source': source,
            'specifier': specifier,
            'path': clean,
            'suffix': suffix,
            'binding': (imported.get('clause') or {}).get('default'),
        }
        row.update(resolution(root, resolved))
        style_inputs.append(row)
        if row['status'] != 'resolved':
            continue
        stylesheet = row['resolved']
        text = (root / stylesheet).read_text(errors='replace')
        for match in CSS_URL.finditer(text):
            url = match.group(2).strip()
            if not url or url.lower().startswith(SKIP_CSS_URL_SCHEMES):
                continue
            url_path, url_suffix = split_suffix(url)
            media_type = asset_media_type(url_path)
            if media_type is None:
                continue
            asset_row = {
                'kind': 'css-url',
                'source': source,
                'stylesheet': stylesheet,
                'url': url,
                'path': url_path,
                'suffix': url_suffix,
                'extension': posixpath.splitext(url_path)[1].lower(),
                'mediaType': media_type,
                'cssOffset': match.start(),
            }
            # CSS url() resolution is relative to the stylesheet, not to the TS importer.
            if url_path.startswith('.'):
                resolved_asset, _unused = repo_join(stylesheet, url)
            else:
                resolved_asset = None
            asset_row.update(resolution(root, resolved_asset))
            if asset_row['status'] == 'resolved':
                resolved_asset_paths.add(asset_row['resolved'])
            stylesheet_assets.append(asset_row)

    references.extend(stylesheet_assets)
    references.sort(key=lambda row: json.dumps(row, sort_keys=True))
    inventory = collect_package_asset_inventory(root, packages)
    inventory_paths = {row['path'] for row in inventory}
    referenced_inventory = sorted(inventory_paths & resolved_asset_paths)
    referenced_inventory_set = set(referenced_inventory)
    for row in inventory:
        row['referenced'] = row['path'] in referenced_inventory_set
    assets = {}
    for row in references:
        if row.get('status') != 'resolved':
            continue
        path = row['resolved']
        entry = assets.setdefault(path, {
            'path': path,
            'extension': row['extension'],
            'mediaType': row['mediaType'],
            'bytes': row['bytes'],
            'sha256': row['sha256'],
            'referencedBy': [],
        })
        entry['referencedBy'].append({
            'kind': row['kind'],
            'source': row['source'],
            **({'specifier': row['specifier']} if row['kind'] == 'import' else {'stylesheet': row['stylesheet'], 'url': row['url']}),
        })
    for entry in assets.values():
        entry['referencedBy'].sort(key=lambda row: json.dumps(row, sort_keys=True))
    total_references = len(references)
    resolved_references = sum(1 for row in references if row.get('status') == 'resolved')
    total_styles = len(style_inputs)
    resolved_styles = sum(1 for row in style_inputs if row.get('status') == 'resolved')
    return {
        'schema': 'dsh-ts2rust-asset-manifest-v1',
        'lane': lane,
        'referenceModel': 'TypeScript asset imports plus url() inputs in stylesheets imported by extracted TypeScript sources; unresolved inputs remain explicit rows',
        'references': references,
        'styleInputs': sorted(style_inputs, key=lambda row: (row['source'], row['specifier'])),
        'assets': [assets[path] for path in sorted(assets)],
        'packageAssetInventory': inventory,
        'totals': {
            'references': total_references,
            'resolvedReferences': resolved_references,
            'unresolvedReferences': total_references - resolved_references,
            'referenceResolutionRatio': (resolved_references / total_references) if total_references else 1.0,
            'styleInputs': total_styles,
            'resolvedStyleInputs': resolved_styles,
            'styleInputResolutionRatio': (resolved_styles / total_styles) if total_styles else 1.0,
            'uniqueResolvedAssets': len(assets),
            'packageAssetInventory': len(inventory),
            'packageInventoryReferenced': len(referenced_inventory),
            'packageInventoryReferencedRatio': (len(referenced_inventory) / len(inventory)) if inventory else 1.0,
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
    assets = asset_manifest(args.repo_root, packages, ir_path, args.lane)
    (out / 'assets.generated.json').write_text(json.dumps(assets, indent=2) + '\n')
    manifest = {
        'schema': 'dsh-ts2rust-bundle-v3',
        'lane': args.lane,
        'file_count': len(files),
        'typescript_file_count': len(typescript_files),
        'stylesheet_file_count': len(stylesheet_files),
        'files': files,
        'ir': 'ts2rust-ir.json',
        'skeletons': ['types.generated.rs', 'functions.generated.rs', 'components.generated.jsxmap', 'component-behavior.generated.json', 'skeleton-index.json', 'type-conversion-notes.json'],
        'styles': 'styles.generated.json',
        'styleTokenMap': 'style-token-map.generated.json',
        'fixtures': 'fixtures.generated.json',
        'assets': 'assets.generated.json',
    }
    (out / 'bundle-manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(
        f"wrote {out}: {len(typescript_files)} TypeScript source files, "
        f"{len(stylesheet_files)} stylesheets, {fixtures['totals']['testFiles']} oracle test files, "
        f"{assets['totals']['uniqueResolvedAssets']} resolved visual assets"
    )


if __name__ == '__main__':
    main()
