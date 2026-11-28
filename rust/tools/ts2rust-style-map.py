#!/usr/bin/env python3
"""Join TS2RUST JSX evidence with extracted oracle stylesheets.

The map makes styling loss explicit: every CSS-module import, static class
reference, dynamic class lookup, inline style attribute, and measurement-like
attribute is carried with exact source text and resolution status.
"""
import argparse
import json
import posixpath
import re
from pathlib import Path

DOT_CLASS_RE = r'\b{alias}\s*\.\s*([A-Za-z_$][A-Za-z0-9_$]*)'
BRACKET_CLASS_RE = r'\b{alias}\s*\[\s*[\'\"]([^\'\"]+)[\'\"]\s*\]'
DYNAMIC_CLASS_RE = r'\b{alias}\s*\[\s*([^\]\'\"][^\]]*)\]'
MEASUREMENT_ATTRIBUTES = {
    'width', 'height', 'minWidth', 'minHeight', 'maxWidth', 'maxHeight',
    'top', 'right', 'bottom', 'left', 'x', 'y', 'viewBox',
}


def dot_pattern(alias):
    return re.compile(DOT_CLASS_RE.format(alias=re.escape(alias)))


def bracket_pattern(alias):
    return re.compile(BRACKET_CLASS_RE.format(alias=re.escape(alias)))


def dynamic_pattern(alias):
    return re.compile(DYNAMIC_CLASS_RE.format(alias=re.escape(alias)))


def resolve_module(source, module):
    if not module.startswith('.'):
        return None
    return posixpath.normpath(posixpath.join(posixpath.dirname(source), module))


def stylesheet_imports(file_row):
    result = []
    for item in file_row.get('imports', []):
        module = item.get('module', '')
        if not module.endswith('.css'):
            continue
        clause = item.get('clause') or {}
        local = clause.get('default') or clause.get('namespace')
        kind = 'default' if clause.get('default') else 'namespace' if clause.get('namespace') else 'side-effect'
        result.append({
            'module': module,
            'path': resolve_module(file_row['path'], module),
            'local': local,
            'kind': kind,
        })
    return result


def class_reference_status(class_name, import_row, styles_by_path):
    path = import_row.get('path')
    if path is None:
        return {'resolved': False, 'reason': 'external-or-nonrelative-stylesheet'}
    style = styles_by_path.get(path)
    if style is None:
        return {'resolved': False, 'reason': 'stylesheet-not-in-ts2rust-bundle', 'stylesheet': path}
    if class_name not in style.get('classes', {}):
        return {'resolved': False, 'reason': 'class-not-found-in-extracted-stylesheet', 'stylesheet': path}
    return {'resolved': True, 'stylesheet': path, 'class': style['classes'][class_name]}


def dynamic_class_candidates(import_row, styles_by_path):
    path = import_row.get('path')
    style = styles_by_path.get(path) if path is not None else None
    if style is None:
        return []
    return sorted(style.get('classes', {}))


def declaration_class_references(file_row, imports, styles_by_path):
    by_alias = {item['local']: item for item in imports if item.get('local')}
    references = []
    dynamic = []
    for declaration in file_row.get('declarations', []):
        text = declaration.get('text') or ''
        for alias, import_row in by_alias.items():
            for regex, access_kind in ((dot_pattern(alias), 'property'), (bracket_pattern(alias), 'string-index')):
                for match in regex.finditer(text):
                    class_name = match.group(1)
                    references.append({
                        'declaration': declaration.get('name'),
                        'declarationKind': declaration.get('kind'),
                        'access': access_kind,
                        'importAlias': alias,
                        'className': class_name,
                        'text': match.group(0),
                        **class_reference_status(class_name, import_row, styles_by_path),
                    })
            for match in dynamic_pattern(alias).finditer(text):
                expression = match.group(1).strip()
                dynamic.append({
                    'declaration': declaration.get('name'),
                    'declarationKind': declaration.get('kind'),
                    'access': 'dynamic-index',
                    'importAlias': alias,
                    'expression': expression,
                    'text': match.group(0),
                    'stylesheet': import_row.get('path'),
                    'candidateClasses': dynamic_class_candidates(import_row, styles_by_path),
                    'preservation': 'exact expression retained; all candidate class rules are available in styles.generated.json',
                })
    return references, dynamic


def expression_nested_jsx(expression):
    """Return JSX trees owned by an expression, including lowered control/callable branches.

    IR v3 intentionally leaves the legacy flat `jsx` inventory empty when a
    control or callable lowering owns the same source positions. Walking the
    structured expression object keeps those branches visible without
    reintroducing duplicate flat entries.
    """
    found = []

    def visit(value):
        if isinstance(value, list):
            for child in value:
                visit(child)
            return
        if not isinstance(value, dict):
            return
        jsx = value.get('jsx')
        if isinstance(jsx, list):
            found.extend(child for child in jsx if isinstance(child, dict))
        for key, child in value.items():
            if key != 'jsx' and isinstance(child, (dict, list)):
                visit(child)

    visit(expression)
    return found


def walk_jsx(node, source, root_index, visitor, trail='$'):
    if not isinstance(node, dict):
        return
    node_type = node.get('type')
    if node_type == 'element':
        tag = node.get('tag', '')
        own_trail = f'{trail}.{tag}'
        visitor(node, source, root_index, own_trail)
        for index, child in enumerate(node.get('children', [])):
            walk_jsx(child, source, root_index, visitor, f'{own_trail}[{index}]')
        for prop in node.get('orderedProps', []):
            expression = prop.get('expression') or {}
            for index, nested in enumerate(expression_nested_jsx(expression)):
                walk_jsx(nested, source, root_index, visitor, f'{own_trail}@{prop.get("name", "prop")}.jsx[{index}]')
    elif node_type == 'fragment':
        for index, child in enumerate(node.get('children', [])):
            walk_jsx(child, source, root_index, visitor, f'{trail}[{index}]')
    elif node_type == 'expression':
        for index, nested in enumerate(expression_nested_jsx(node)):
            walk_jsx(nested, source, root_index, visitor, f'{trail}.jsx[{index}]')


def jsx_style_evidence(file_row, imports, styles_by_path):
    by_alias = {item['local']: item for item in imports if item.get('local')}
    class_attributes = []
    style_attributes = []
    measurement_attributes = []

    def visitor(node, source, root_index, trail):
        for prop in node.get('orderedProps', []):
            if prop.get('type') != 'attribute':
                continue
            name = prop.get('name', '')
            expression = prop.get('expression') or {}
            expression_text = expression.get('text') or prop.get('text') or ''
            base = {
                'tag': node.get('tag'),
                'jsxPath': trail,
                'rootIndex': root_index,
                'attribute': name,
                'text': prop.get('text'),
                'valueKind': prop.get('valueKind'),
                'expressionKind': expression.get('kind'),
                'expression': expression.get('text'),
            }
            if name in ('className', 'class'):
                references = []
                dynamic_references = []
                for alias, import_row in by_alias.items():
                    for regex, access_kind in ((dot_pattern(alias), 'property'), (bracket_pattern(alias), 'string-index')):
                        for match in regex.finditer(expression_text):
                            class_name = match.group(1)
                            references.append({
                                'access': access_kind,
                                'importAlias': alias,
                                'className': class_name,
                                **class_reference_status(class_name, import_row, styles_by_path),
                            })
                    for match in dynamic_pattern(alias).finditer(expression_text):
                        dynamic_references.append({
                            'access': 'dynamic-index',
                            'importAlias': alias,
                            'expression': match.group(1).strip(),
                            'stylesheet': import_row.get('path'),
                            'candidateClasses': dynamic_class_candidates(import_row, styles_by_path),
                        })
                literal_classes = []
                if not expression and prop.get('text'):
                    literal = prop['text'].strip()
                    if len(literal) >= 2 and literal[0] in '\'"' and literal[-1] == literal[0]:
                        literal_classes = literal[1:-1].split()
                class_attributes.append({
                    **base,
                    'references': references,
                    'dynamicReferences': dynamic_references,
                    'literalClasses': literal_classes,
                    'resolution': 'static' if references and not dynamic_references else 'dynamic' if dynamic_references else 'literal-or-computed',
                })
            elif name == 'style':
                style_attributes.append(base)
            elif name in MEASUREMENT_ATTRIBUTES:
                measurement_attributes.append(base)

    for root_index, root in enumerate(file_row.get('jsxRoots', [])):
        walk_jsx(root, file_row['path'], root_index, visitor)
    return class_attributes, style_attributes, measurement_attributes


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--ir', required=True)
    parser.add_argument('--styles', required=True)
    parser.add_argument('--out', required=True)
    args = parser.parse_args()
    ir = json.loads(Path(args.ir).read_text())
    styles = json.loads(Path(args.styles).read_text()) if Path(args.styles).is_file() else {'files': []}
    styles_by_path = {item['path']: item for item in styles.get('files', [])}

    rows = []
    all_references = []
    all_dynamic = []
    class_attribute_count = 0
    class_attribute_with_reference_count = 0
    style_attribute_count = 0
    measurement_attribute_count = 0
    for file_row in ir.get('files', []):
        imports = stylesheet_imports(file_row)
        references, dynamic = declaration_class_references(file_row, imports, styles_by_path)
        class_attributes, style_attributes, measurement_attributes = jsx_style_evidence(file_row, imports, styles_by_path)
        class_attribute_count += len(class_attributes)
        class_attribute_with_reference_count += sum(1 for item in class_attributes if item['references'] or item['dynamicReferences'])
        style_attribute_count += len(style_attributes)
        measurement_attribute_count += len(measurement_attributes)
        all_references.extend(references)
        all_dynamic.extend(dynamic)
        if imports or references or dynamic or class_attributes or style_attributes or measurement_attributes:
            rows.append({
                'source': file_row['path'],
                'styleImports': imports,
                'stylesheetReferences': references,
                'dynamicStylesheetReferences': dynamic,
                'classNameAttributes': class_attributes,
                'styleAttributes': style_attributes,
                'measurementAttributes': measurement_attributes,
            })

    resolved = sum(1 for item in all_references if item.get('resolved'))
    missing_stylesheet = sum(1 for item in all_references if item.get('reason') == 'stylesheet-not-in-ts2rust-bundle')
    missing_class = sum(1 for item in all_references if item.get('reason') == 'class-not-found-in-extracted-stylesheet')
    stylesheet_summaries = []
    for item in styles.get('files', []):
        constructs = item.get('constructs', {})
        stylesheet_summaries.append({
            'path': item['path'],
            'module': item['module'],
            'sha256': item['sha256'],
            'classes': sorted(item.get('classes', {})),
            'customPropertyNamesDefined': constructs.get('customPropertyNamesDefined', []),
            'customPropertyNamesReferenced': constructs.get('customPropertyNamesReferenced', []),
            'customPropertyDeclarations': constructs.get('customPropertyDeclarations', []),
            'registeredCustomProperties': constructs.get('registeredCustomProperties', []),
            'statePseudoClasses': constructs.get('statePseudoClasses', {}),
            'atRules': constructs.get('atRules', {}),
            'visualProperties': constructs.get('visualProperties', {}),
        })
    total_static = len(all_references)
    imported_stylesheet_paths = {
        item['path']
        for row in rows
        for item in row['styleImports']
        if item.get('path') is not None
    }
    extracted_stylesheet_paths = set(styles_by_path)
    class_attributes_with_exact_text = sum(
        1
        for row in rows
        for item in row['classNameAttributes']
        if item.get('text') or item.get('expression')
    )
    result = {
        'schema': 'dsh-ts2rust-style-token-map-v1',
        'files': rows,
        'stylesheets': stylesheet_summaries,
        'totals': {
            'sourceFilesWithStyleEvidence': len(rows),
            'stylesheetImports': sum(len(row['styleImports']) for row in rows),
            'stylesheetsExtracted': len(stylesheet_summaries),
            'staticClassReferences': total_static,
            'staticClassReferencesResolved': resolved,
            'staticClassReferencesMissingStylesheet': missing_stylesheet,
            'staticClassReferencesMissingClass': missing_class,
            'dynamicClassReferences': len(all_dynamic),
            'classNameAttributes': class_attribute_count,
            'classNameAttributesWithExactText': class_attributes_with_exact_text,
            'classNameAttributesWithStylesheetReference': class_attribute_with_reference_count,
            'styleAttributes': style_attribute_count,
            'measurementAttributes': measurement_attribute_count,
        },
        'coverage': {
            'staticClassResolutionRatio': (resolved / total_static) if total_static else 1.0,
            'stylesheetExtractionRatio': (
                len(imported_stylesheet_paths & extracted_stylesheet_paths) / len(imported_stylesheet_paths)
            ) if imported_stylesheet_paths else 1.0,
            'classNameAttributeEvidenceRatio': (class_attributes_with_exact_text / class_attribute_count) if class_attribute_count else 1.0,
            'classNameAttributeDirectStylesheetReferenceRatio': (class_attribute_with_reference_count / class_attribute_count) if class_attribute_count else 1.0,
        },
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(result, indent=2) + '\n')
    print(
        f"wrote {out}: {len(stylesheet_summaries)} stylesheets, "
        f"{resolved}/{total_static} static class references resolved, "
        f"{len(all_dynamic)} dynamic class references preserved"
    )


if __name__ == '__main__':
    main()
