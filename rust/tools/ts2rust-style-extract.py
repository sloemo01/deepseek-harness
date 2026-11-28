#!/usr/bin/env python3
"""Extract deterministic structured style evidence from oracle CSS files.

The extractor intentionally keeps each file's exact raw text next to a light
structured index. The index accelerates GPUI/Leptos conversion; it is not a
replacement for the byte-exact oracle stylesheet.
"""
import argparse
import hashlib
import json
import re
from pathlib import Path, PurePosixPath

STATE_PSEUDO_CLASSES = (
    'hover', 'focus', 'focus-visible', 'focus-within', 'active', 'disabled',
    'enabled', 'checked', 'selected', 'placeholder-shown', 'empty', 'first-child',
    'last-child', 'nth-child', 'nth-of-type', 'invalid', 'valid', 'required',
)
VISUAL_PROPERTIES = (
    'color', 'background', 'background-color', 'border', 'border-color', 'border-radius',
    'border-width', 'box-shadow', 'shadow', 'font', 'font-family', 'font-size',
    'font-weight', 'line-height', 'letter-spacing', 'padding', 'padding-top',
    'padding-right', 'padding-bottom', 'padding-left', 'margin', 'margin-top',
    'margin-right', 'margin-bottom', 'margin-left', 'gap', 'row-gap', 'column-gap',
    'width', 'height', 'min-width', 'min-height', 'max-width', 'max-height', 'top',
    'right', 'bottom', 'left', 'inset', 'z-index', 'overflow', 'overflow-x',
    'overflow-y', 'display', 'position', 'opacity', 'transform', 'transition',
    'animation', 'white-space', 'text-overflow', 'object-fit', 'flex', 'flex-direction',
    'align-items', 'justify-content', 'box-sizing', 'cursor', 'outline', 'visibility',
)
CSS_FUNCTIONS = ('var', 'calc', 'min', 'max', 'clamp', 'color-mix', 'anchor', 'rgb', 'rgba', 'hsl', 'hsla')
CLASS_RE = re.compile(r'\.(-?[_A-Za-z]+[-_A-Za-z0-9]*)')
CUSTOM_PROPERTY_DEF_RE = re.compile(r'(?<![-_A-Za-z0-9])(--[-_A-Za-z0-9]+)\s*:')
CUSTOM_PROPERTY_REF_RE = re.compile(r'var\(\s*(--[-_A-Za-z0-9]+)')


def line_at(text, index):
    return text.count('\n', 0, index) + 1


def strip_comments(value):
    return re.sub(r'/\*.*?\*/', '', value, flags=re.S)


def skip_trivia(text, pos):
    while pos < len(text):
        if text[pos].isspace():
            pos += 1
            continue
        if text.startswith('/*', pos):
            end = text.find('*/', pos + 2)
            pos = len(text) if end < 0 else end + 2
            continue
        break
    return pos


def leaf_node(header, start, end, text):
    clean = strip_comments(header).strip()
    node = {
        'kind': 'unknown',
        'startLine': line_at(text, start),
        'endLine': line_at(text, end),
    }
    if not clean:
        return None
    if clean.startswith('@'):
        name = clean[1:].split(None, 1)[0].split('(', 1)[0]
        node.update({'kind': 'at-rule', 'name': name, 'prelude': clean})
        return node
    colon = clean.find(':')
    if colon > 0:
        prop = clean[:colon].strip()
        value = clean[colon + 1:].strip()
        node.update({
            'kind': 'declaration',
            'property': prop,
            'value': value,
            'important': bool(re.search(r'!\s*important\s*$', value, flags=re.I)),
        })
        return node
    node['text'] = clean
    return node


def parse_nodes(text, pos=0):
    nodes = []
    closed = True
    while pos < len(text):
        pos = skip_trivia(text, pos)
        if pos >= len(text):
            break
        if text[pos] == '}':
            return nodes, pos + 1, True
        start = pos
        i = pos
        quote = None
        escape = False
        paren = 0
        bracket = 0
        delimiter = ''
        while i < len(text):
            ch = text[i]
            if quote is not None:
                if escape:
                    escape = False
                elif ch == '\\':
                    escape = True
                elif ch == quote:
                    quote = None
                i += 1
                continue
            if text.startswith('/*', i):
                end = text.find('*/', i + 2)
                i = len(text) if end < 0 else end + 2
                continue
            if ch in ('\'', '"'):
                quote = ch
                i += 1
                continue
            if ch == '(':
                paren += 1
            elif ch == ')':
                paren = max(0, paren - 1)
            elif ch == '[':
                bracket += 1
            elif ch == ']':
                bracket = max(0, bracket - 1)
            elif paren == 0 and bracket == 0 and ch in ';{}':
                delimiter = ch
                break
            i += 1
        header = text[start:i]
        clean = strip_comments(header).strip()
        if delimiter == ';':
            node = leaf_node(header, start, i + 1, text)
            if node is not None:
                nodes.append(node)
            pos = i + 1
            continue
        if delimiter == '{':
            children, end, child_closed = parse_nodes(text, i + 1)
            kind = 'at-rule-block' if clean.startswith('@') else 'rule'
            node = {
                'kind': kind,
                'startLine': line_at(text, start),
                'endLine': line_at(text, max(i, end - 1)),
                'children': children,
                'closed': child_closed,
            }
            if kind == 'at-rule-block':
                name = clean[1:].split(None, 1)[0].split('(', 1)[0] if clean else ''
                node['name'] = name
                node['prelude'] = clean
            else:
                node['selector'] = ' '.join(clean.split())
            nodes.append(node)
            closed = closed and child_closed
            pos = end
            continue
        if delimiter == '}':
            node = leaf_node(header, start, i, text)
            if node is not None:
                nodes.append(node)
            return nodes, i + 1, True
        node = leaf_node(header, start, i, text)
        if node is not None:
            nodes.append(node)
        pos = i
        closed = False
        break
    return nodes, pos, closed


def declaration_rows(children):
    return [
        {
            'property': child['property'],
            'value': child['value'],
            'important': child['important'],
            'line': child['startLine'],
        }
        for child in children
        if child.get('kind') == 'declaration'
    ]


def states_in(selector):
    return sorted({match.group(1) for match in re.finditer(r'::?([A-Za-z-]+)(?:\([^)]*\))?', selector) if match.group(1) in STATE_PSEUDO_CLASSES})


def flatten(nodes, at_rules=None, parent_selectors=None):
    at_rules = at_rules or []
    parent_selectors = parent_selectors or []
    rules = []
    at_rule_blocks = []
    for node in nodes:
        if node.get('kind') == 'rule':
            selector = node.get('selector', '')
            declarations = declaration_rows(node.get('children', []))
            classes = sorted(set(CLASS_RE.findall(selector)))
            row = {
                'selector': selector,
                'line': node['startLine'],
                'atRules': at_rules,
                'parentSelectors': parent_selectors,
                'classes': classes,
                'states': states_in(selector),
                'declarations': declarations,
            }
            rules.append(row)
            child_rules, child_at_blocks = flatten(
                [child for child in node.get('children', []) if child.get('kind') in ('rule', 'at-rule-block')],
                at_rules,
                parent_selectors + [selector],
            )
            rules.extend(child_rules)
            at_rule_blocks.extend(child_at_blocks)
        elif node.get('kind') == 'at-rule-block':
            label = node.get('prelude', '')
            declarations = declaration_rows(node.get('children', []))
            at_rule_blocks.append({
                'prelude': label,
                'name': node.get('name', ''),
                'line': node['startLine'],
                'atRules': at_rules,
                'declarations': declarations,
            })
            child_rules, child_at_blocks = flatten(
                node.get('children', []),
                at_rules + [label],
                parent_selectors,
            )
            rules.extend(child_rules)
            at_rule_blocks.extend(child_at_blocks)
    return rules, at_rule_blocks


def construct_index(text, rules, at_rule_blocks):
    scan_text = strip_comments(text)
    lower = scan_text.lower()
    properties = {}
    custom_property_declarations = []
    for row in rules:
        for declaration in row['declarations']:
            prop = declaration['property'].lower()
            if prop in VISUAL_PROPERTIES or prop.startswith('--'):
                properties[prop] = properties.get(prop, 0) + 1
            if declaration['property'].startswith('--'):
                custom_property_declarations.append({
                    'name': declaration['property'],
                    'value': declaration['value'],
                    'line': declaration['line'],
                    'selector': row['selector'],
                    'atRules': row['atRules'],
                })
    for block in at_rule_blocks:
        for declaration in block['declarations']:
            prop = declaration['property'].lower()
            if prop in VISUAL_PROPERTIES or prop.startswith('--'):
                properties[prop] = properties.get(prop, 0) + 1
            if declaration['property'].startswith('--'):
                custom_property_declarations.append({
                    'name': declaration['property'],
                    'value': declaration['value'],
                    'line': declaration['line'],
                    'selector': block['prelude'],
                    'atRules': block['atRules'],
                })
    at_rule_counts = {}
    for match in re.finditer(r'@([-_A-Za-z]+)', scan_text):
        name = match.group(1).lower()
        at_rule_counts[name] = at_rule_counts.get(name, 0) + 1
    state_counts = {}
    for state in STATE_PSEUDO_CLASSES:
        count = len(re.findall(r'::?' + re.escape(state) + r'(?:\b|\()', lower))
        if count:
            state_counts[state] = count
    functions = {}
    for name in CSS_FUNCTIONS:
        count = len(re.findall(r'(?<![-_A-Za-z0-9])' + re.escape(name) + r'\s*\(', lower))
        if count:
            functions[name] = count
    declared_names = CUSTOM_PROPERTY_DEF_RE.findall(scan_text)
    registered_names = re.findall(r'@property\s+(--[-_A-Za-z0-9]+)', scan_text)
    defined_names = sorted(set(declared_names) | set(registered_names))
    return {
        'customPropertyDefinitions': len(defined_names),
        'customPropertyDefinitionOccurrences': len(declared_names),
        'customPropertyReferences': len(CUSTOM_PROPERTY_REF_RE.findall(scan_text)),
        'customPropertyNamesDefined': defined_names,
        'customPropertyNamesReferenced': sorted(set(CUSTOM_PROPERTY_REF_RE.findall(scan_text))),
        'customPropertyDeclarations': custom_property_declarations,
        'registeredCustomProperties': sorted(set(registered_names)),
        'statePseudoClasses': state_counts,
        'atRules': at_rule_counts,
        'visualProperties': dict(sorted(properties.items())),
        'functions': functions,
        'themeSelectors': {
            'darkDataAttribute': lower.count('data-ds-dark-theme'),
            'lightDataAttribute': lower.count('data-ds-light-theme'),
            'prefersColorScheme': lower.count('prefers-color-scheme'),
        },
    }


def extract_file(root, relative):
    path = Path(root) / relative
    if not path.is_file():
        raise FileNotFoundError(f'assigned stylesheet not found: {relative}')
    raw_bytes = path.read_bytes()
    text = raw_bytes.decode('utf-8')
    nodes, end, closed = parse_nodes(text)
    rules, at_rule_blocks = flatten(nodes)
    classes = {}
    for row in rules:
        for class_name in row['classes']:
            classes.setdefault(class_name, {'line': row['line'], 'selectors': []})
            selector = row['selector']
            if selector not in classes[class_name]['selectors']:
                classes[class_name]['selectors'].append(selector)
    trailing = skip_trivia(text, end)
    diagnostics = []
    if not closed:
        diagnostics.append({'code': 'unclosed-block', 'message': 'CSS parser did not find a closing brace for at least one block'})
    if trailing < len(text):
        diagnostics.append({'code': 'trailing-input', 'message': 'CSS parser stopped before end of file', 'offset': trailing})
    return {
        'path': relative,
        'bytes': len(raw_bytes),
        'lines': text.count('\n') + 1,
        'sha256': hashlib.sha256(raw_bytes).hexdigest(),
        'module': PurePosixPath(relative).name.endswith('.module.css'),
        'raw': text,
        'parse': {
            'closed': closed,
            'diagnostics': diagnostics,
        },
        'classes': dict(sorted(classes.items())),
        'rules': rules,
        'atRuleBlocks': at_rule_blocks,
        'constructs': construct_index(text, rules, at_rule_blocks),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--root', required=True)
    parser.add_argument('--out', required=True)
    parser.add_argument('files', nargs='*')
    args = parser.parse_args()
    files = sorted(dict.fromkeys(args.files))
    extracted = [extract_file(Path(args.root).resolve(), relative) for relative in files]
    result = {
        'schema': 'dsh-ts2rust-styles-v1',
        'root': str(Path(args.root).resolve()),
        'fileCount': len(extracted),
        'files': extracted,
        'totals': {
            'files': len(extracted),
            'moduleFiles': sum(1 for item in extracted if item['module']),
            'rules': sum(len(item['rules']) for item in extracted),
            'classes': sum(len(item['classes']) for item in extracted),
            'customPropertyDefinitions': sum(item['constructs']['customPropertyDefinitions'] for item in extracted),
            'customPropertyReferences': sum(item['constructs']['customPropertyReferences'] for item in extracted),
            'statePseudoClasses': sum(sum(item['constructs']['statePseudoClasses'].values()) for item in extracted),
            'atRules': sum(sum(item['constructs']['atRules'].values()) for item in extracted),
            'parseDiagnostics': sum(len(item['parse']['diagnostics']) for item in extracted),
        },
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(result, indent=2) + '\n')
    print(f"wrote {out}: {len(extracted)} stylesheets, {result['totals']['rules']} rules, {result['totals']['customPropertyDefinitions']} custom properties")


if __name__ == '__main__':
    main()
