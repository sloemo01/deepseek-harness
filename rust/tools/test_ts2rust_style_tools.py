#!/usr/bin/env python3
"""Cargo-independent regression tests for TS2RUST style extraction tooling."""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parent

CSS = """@property --registered-token {
  syntax: '<color>';
  inherits: false;
  initial-value: rgb(255 255 255);
}
.card {
  padding: calc(var(--test-space) + 2px);
  border: 0.5px solid var(--dsw-alias-border-l1);
  box-shadow: var(--dsw-shadow-lv2);
  overflow: hidden;
  z-index: 1100;
  --local-token: 8px;
}
@media (hover: hover) {
  .card:hover:not(:disabled) {
    color: color-mix(in srgb, var(--dsw-alias-label-primary) 80%, transparent);
  }
}
.icon.success {
  color: var(--dsw-alias-state-success-primary);
}
"""


def run_tool(*args):
    subprocess.run(args, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)


class StyleExtractTest(unittest.TestCase):
    def test_stylesheet_raw_and_visual_constructs_are_preserved(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / 'Component.module.css').write_text(CSS)
            out = root / 'styles.json'
            run_tool(
                sys.executable, str(TOOLS / 'ts2rust-style-extract.py'),
                '--root', str(root), '--out', str(out), 'Component.module.css',
            )
            data = json.loads(out.read_text())
            row = data['files'][0]
            self.assertEqual(row['raw'], CSS)
            self.assertIn('card', row['classes'])
            self.assertIn('success', row['classes'])
            constructs = row['constructs']
            self.assertIn('--local-token', constructs['customPropertyNamesDefined'])
            self.assertIn('--registered-token', constructs['registeredCustomProperties'])
            self.assertIn('--test-space', constructs['customPropertyNamesReferenced'])
            self.assertEqual(constructs['statePseudoClasses']['hover'], 1)
            self.assertEqual(constructs['atRules']['media'], 1)
            self.assertEqual(constructs['visualProperties']['z-index'], 1)
            self.assertEqual(constructs['visualProperties']['overflow'], 1)
            self.assertEqual(constructs['visualProperties']['box-shadow'], 1)
            self.assertEqual(row['parse']['diagnostics'], [])


class StyleMapTest(unittest.TestCase):
    def test_static_dynamic_inline_style_and_measurement_evidence(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / 'Component.module.css').write_text(CSS)
            styles_out = root / 'styles.json'
            run_tool(
                sys.executable, str(TOOLS / 'ts2rust-style-extract.py'),
                '--root', str(root), '--out', str(styles_out), 'Component.module.css',
            )
            ir = {
                'schema': 'dsh-ts2rust-ir-v2',
                'files': [{
                    'path': 'Component.tsx',
                    'imports': [{
                        'module': './Component.module.css',
                        'clause': {'default': 'css', 'namespace': None, 'named': []},
                        'typeOnly': False,
                    }],
                    'declarations': [{
                        'kind': 'FunctionDeclaration',
                        'name': 'Component',
                        'text': 'function Component() { return <div className={clsx(css.card, css[variant])} style={{ width: 12 }} width={40} /> }',
                    }],
                    'jsxRoots': [{
                        'type': 'element',
                        'tag': 'div',
                        'props': {},
                        'orderedProps': [
                            {
                                'type': 'attribute', 'name': 'className', 'text': '{clsx(css.card, css[variant])}',
                                'valueKind': 'JsxExpression',
                                'expression': {'kind': 'CallExpression', 'text': 'clsx(css.card, css[variant])', 'jsx': []},
                            },
                            {
                                'type': 'attribute', 'name': 'style', 'text': '{{ width: 12 }}',
                                'valueKind': 'JsxExpression',
                                'expression': {'kind': 'ObjectLiteralExpression', 'text': '{ width: 12 }', 'jsx': []},
                            },
                            {
                                'type': 'attribute', 'name': 'width', 'text': '{40}',
                                'valueKind': 'JsxExpression',
                                'expression': {'kind': 'NumericLiteral', 'text': '40', 'jsx': []},
                            },
                        ],
                        'children': [],
                    }],
                }],
            }
            ir_path = root / 'ir.json'
            map_out = root / 'style-map.json'
            ir_path.write_text(json.dumps(ir))
            run_tool(
                sys.executable, str(TOOLS / 'ts2rust-style-map.py'),
                '--ir', str(ir_path), '--styles', str(styles_out), '--out', str(map_out),
            )
            data = json.loads(map_out.read_text())
            totals = data['totals']
            self.assertEqual(totals['staticClassReferences'], 1)
            self.assertEqual(totals['staticClassReferencesResolved'], 1)
            self.assertEqual(totals['dynamicClassReferences'], 1)
            dynamic = data['files'][0]['dynamicStylesheetReferences'][0]
            self.assertIn('card', dynamic['candidateClasses'])
            self.assertEqual(totals['styleAttributes'], 1)
            self.assertEqual(totals['measurementAttributes'], 1)
            self.assertEqual(data['coverage']['stylesheetExtractionRatio'], 1.0)
            self.assertEqual(data['coverage']['classNameAttributeEvidenceRatio'], 1.0)
            stylesheet = data['stylesheets'][0]
            self.assertIn('--local-token', stylesheet['customPropertyNamesDefined'])
            self.assertTrue(stylesheet['customPropertyDeclarations'])

    def test_lowered_control_and_callable_jsx_branches_are_walked(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / 'Component.module.css').write_text(CSS)
            styles_out = root / 'styles.json'
            run_tool(
                sys.executable, str(TOOLS / 'ts2rust-style-extract.py'),
                '--root', str(root), '--out', str(styles_out), 'Component.module.css',
            )
            nested = {
                'type': 'element', 'tag': 'section', 'props': {}, 'children': [],
                'orderedProps': [{
                    'type': 'attribute', 'name': 'className', 'text': '{css.card}',
                    'valueKind': 'JsxExpression',
                    'expression': {'kind': 'PropertyAccessExpression', 'text': 'css.card', 'jsx': []},
                }],
            }
            ir = {
                'schema': 'dsh-ts2rust-ir-v3',
                'files': [{
                    'path': 'Component.tsx',
                    'imports': [{
                        'module': './Component.module.css',
                        'clause': {'default': 'css', 'namespace': None, 'named': []},
                        'typeOnly': False,
                    }],
                    'declarations': [],
                    'jsxRoots': [{
                        'type': 'element', 'tag': 'div', 'props': {}, 'orderedProps': [],
                        'children': [{
                            'type': 'expression', 'kind': 'ConditionalExpression',
                            'text': 'enabled ? items.map((item) => <section className={css.card} />) : null',
                            'jsx': [],
                            'control': {
                                'type': 'conditional',
                                'condition': {'kind': 'Identifier', 'text': 'enabled', 'jsx': []},
                                'whenTrue': {
                                    'kind': 'CallExpression', 'text': 'items.map((item) => <section className={css.card} />)', 'jsx': [],
                                    'control': {
                                        'type': 'map',
                                        'subject': {'kind': 'Identifier', 'text': 'items', 'jsx': []},
                                        'callback': {
                                            'kind': 'ArrowFunction', 'text': '(item) => <section className={css.card} />',
                                            'expression': {'kind': 'JsxElement', 'text': '<section className={css.card} />', 'jsx': [nested]},
                                        },
                                    },
                                },
                                'whenFalse': {'kind': 'NullKeyword', 'text': 'null', 'jsx': []},
                            },
                        }],
                    }],
                }],
            }
            ir_path = root / 'ir.json'
            map_out = root / 'style-map.json'
            ir_path.write_text(json.dumps(ir))
            run_tool(
                sys.executable, str(TOOLS / 'ts2rust-style-map.py'),
                '--ir', str(ir_path), '--styles', str(styles_out), '--out', str(map_out),
            )
            data = json.loads(map_out.read_text())
            attrs = data['files'][0]['classNameAttributes']
            card = next(item for item in attrs if any(ref.get('className') == 'card' for ref in item['references']))
            self.assertTrue(card['references'][0]['resolved'])


if __name__ == '__main__':
    unittest.main()
