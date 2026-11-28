#!/usr/bin/env python3
"""Regenerate visual and locale assets from the React client oracle.

Sources: ui-theme design-platform.css (colour tokens), ui-primitives icon
artwork (SVG glyphs), and every client runtime locale dictionary. The GPUI icon
projection belongs to ui-prelude, while the platform-neutral token values and
locale catalog rows each have exactly one canonical output under
`client/ui-core` because that catalog cannot depend on this crate. The prelude
locale module is only a compatibility re-export, not a second catalog.
Extraction reads the oracle's compiler output; when the rewrite checkout does
not contain the TypeScript oracle or its installed workspace links, point
DSH_TS_ORACLE_ROOT at a read-only full oracle checkout. Run from any directory:
`python3 rust/crates/ui-prelude/tools/gen_assets.py`.
"""
import json, os, re, pathlib, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
CRATE = HERE.parent
REPO = CRATE.parents[2]
OUT = CRATE / "src" / "generated"
CORE_LOCALES = REPO / "rust" / "crates" / "client" / "ui-core" / "src" / "locale" / "generated.rs"
UI_CORE_THEME_OUT = REPO / "rust" / "crates" / "client" / "ui-core" / "src" / "theme"
ORACLE = pathlib.Path(os.environ.get("DSH_TS_ORACLE_ROOT", REPO)).resolve()
CLIENT = ORACLE / "packages" / "client"

# ---------------------------------------------------------------- colours
NAMED = {"white": (255, 255, 255, 1.0), "black": (0, 0, 0, 1.0), "transparent": (0, 0, 0, 0.0)}


def split_args(s):
    out, depth, cur = [], 0, ""
    for ch in s:
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        if ch == "," and depth == 0:
            out.append(cur.strip()); cur = ""
        else:
            cur += ch
    if cur.strip():
        out.append(cur.strip())
    return out


def parse_color(v, env):
    v = v.strip()
    m = re.fullmatch(r"var\(--([\w-]+)\)", v)
    if m:
        return resolve(m.group(1), env)
    if v in NAMED:
        return NAMED[v]
    if v.startswith("#"):
        h = v[1:]
        if len(h) == 3:
            h = "".join(c * 2 for c in h)
        a = int(h[6:8], 16) / 255 if len(h) == 8 else 1.0
        return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), a)
    m = re.fullmatch(r"rgba?\((.*)\)", v)
    if m:
        body = m.group(1)
        if "," in body:
            parts = [p.strip() for p in body.split(",")]
        else:
            main, _, alpha = body.partition("/")
            parts = main.split() + ([alpha.strip()] if alpha else [])
        a = 1.0
        if len(parts) == 4:
            p = parts[3]
            a = float(p[:-1]) / 100 if p.endswith("%") else float(p)
        return (float(parts[0]), float(parts[1]), float(parts[2]), a)
    m = re.fullmatch(r"color-mix\(in srgb,(.*)\)", v)
    if m:
        args = split_args(m.group(1))
        cols = []
        for a in args:
            mm = re.fullmatch(r"(.*?)\s+(\d+(?:\.\d+)?)%", a)
            if mm:
                cols.append([parse_color(mm.group(1), env), float(mm.group(2)) / 100])
            else:
                cols.append([parse_color(a, env), None])
        (c1, p1), (c2, p2) = cols
        if p1 is None and p2 is None:
            p1 = p2 = 0.5
        elif p1 is None:
            p1 = 1 - p2
        elif p2 is None:
            p2 = 1 - p1
        alpha = c1[3] * p1 + c2[3] * p2
        if alpha == 0:
            return (0, 0, 0, 0.0)
        rgb = tuple((c1[i] * c1[3] * p1 + c2[i] * c2[3] * p2) / alpha for i in range(3))
        return rgb + (alpha,)
    raise ValueError(f"unsupported colour {v!r}")


def resolve(name, env):
    return parse_color(env[name], env)


def css_blocks(text):
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    for sel, body in re.findall(r"([^{}]+)\{([^{}]*)\}", text):
        decls = dict(re.findall(r"--([\w-]+)\s*:\s*([^;]+);", body))
        yield " ".join(sel.split()), decls


def rust_ident(name):
    return re.sub(r"\W", "_", name.replace("-", "_"))


def token_outputs():
    # Validation harnesses rebind OUT to a scratch directory; ordinary regeneration
    # uses the single canonical ui-core token outputs.
    if OUT != CRATE / "src" / "generated":
        return OUT / "palette.rs", OUT / "palette_fields.rs"
    return UI_CORE_THEME_OUT / "palette.rs", UI_CORE_THEME_OUT / "palette_fields.rs"


def gen_tokens():
    css = (CLIENT / "ui-theme/src/styles/design-platform.css").read_text()
    blocks = {}
    for sel, decls in css_blocks(css):
        blocks.setdefault(sel, {}).update(decls)
    light = dict(blocks["body"])
    dark = {**light, **blocks["body[data-ds-dark-theme]"]}
    dl = {**light, **blocks["html[data-platform='darwin'] body"]}
    dd = {
        **dark,
        **blocks["html[data-platform='darwin'] body"],
        **blocks["html[data-platform='darwin'] body[data-ds-dark-theme]"],
    }
    names = sorted(set(light) | set(dl))

    def field_name(token):
        return rust_ident(token.removeprefix("dsw-"))

    def fmt(c):
        r, g, b, a = c
        return f"rgba({r / 255:.6f}, {g / 255:.6f}, {b / 255:.6f}, {a:.6f})"

    fields = [
        "//! Canonical design-token field list shared by neutral and rendering palettes.",
        "",
        "#[macro_export]",
        "macro_rules! dsh_palette_tokens {",
        "    ($callback:ident) => {",
        "        $callback! {",
    ]
    for index, token in enumerate(names):
        comma = "," if index + 1 < len(names) else ""
        fields.append(f'            ("{token}", {field_name(token)}){comma}')
    fields.extend(["        }", "    };", "}", ""])

    palette = [
        "//! Platform-neutral design-token values generated from the design-platform token sheet.",
        "//!",
        "//! Rendering adapters project these normalized colors into GPUI, CSS, or another",
        "//! toolkit representation; this module owns the canonical values and lookup semantics.",
        "",
        "use super::ColorRgba;",
        "",
        "const fn rgba(r: f32, g: f32, b: f32, a: f32) -> ColorRgba {",
        "    ColorRgba { r, g, b, a }",
        "}",
        "",
        "macro_rules! define_neutral_palette {",
        "    ($(($name:literal, $field:ident)),* $(,)?) => {",
        "        /// Every `--dsw-*` custom property of the design-platform token sheet,",
        "        /// resolved for one appearance (and, for the darwin variants, the macOS vibrancy overrides).",
        "        #[derive(Clone, Copy, Debug, PartialEq)]",
        "        pub struct Palette {",
        "            $(pub $field: ColorRgba,)*",
        "        }",
        "",
        "        impl Palette {",
        "            /// Look a token up by its CSS custom-property name (with or without `--`).",
        "            pub fn token(&self, name: &str) -> Option<ColorRgba> {",
        "                match name.trim_start_matches(\"--\") {",
        "                    $($name => Some(self.$field),)*",
        "                    _ => None,",
        "                }",
        "            }",
        "        }",
        "    };",
        "}",
        "",
        "crate::dsh_palette_tokens!(define_neutral_palette);",
        "",
    ]

    def ctor(fn, env, doc=None):
        if doc is not None:
            palette.append(f"/// {doc}")
        palette.append(f"pub const {fn}: Palette = Palette {{")
        for token in names:
            # Light sheets do not declare the darwin glass tokens; non-darwin reads them as transparent.
            color = resolve(token, env) if token in env else (0, 0, 0, 0.0)
            palette.append(f"    {field_name(token)}: {fmt(color)},")
        palette.extend(["};", ""])

    ctor("LIGHT", light)
    ctor("DARK", dark, "`body[data-ds-dark-theme]` palette.")
    ctor("DARWIN_LIGHT", dl, "macOS `html[data-platform='darwin'] body` palette.")
    ctor("DARWIN_DARK", dd, "macOS dark palette.")

    palette_out, fields_out = token_outputs()
    palette_out.write_text("\n".join(palette))
    fields_out.write_text("\n".join(fields))
    return len(names)

# ---------------------------------------------------------------- icons
def gen_icons():
    src = (CLIENT / "ui-primitives/src/icons/artwork.ts").read_text()
    body = src[src.index("export const ICON_ARTWORK = {"):]
    pat = re.compile(r"^\s*'([\w-]+)':\s*\{\s*size:\s*(\d+),(?:\s*aspect:\s*\[(\d+),\s*(\d+)\],)?\s*svg:\s*(?:strokeWidth|\(\))\s*=>\s*(`[^`]*`|'[^']*')\s*\},?$", re.M)
    entries = []
    for m in pat.finditer(body):
        name, size, aw, ah, svg = m.groups()
        svg = svg[1:-1]
        reg = svg.replace("${strokeWidth}", "1")
        med = svg.replace("${strokeWidth}", "1.3")
        if "${" in reg:
            sys.exit(f"icon {name}: unsupported template expression")
        entries.append((name, int(size), (int(aw), int(ah)) if aw else None, reg, med))
    cond = re.compile(r"^\s*'([\w-]+)':\s*\{\s*size:\s*(\d+),\s*svg:\s*strokeWidth\s*=>\s*strokeWidth\s*===\s*ICON_MEDIUM_STROKE\s*\?\s*`([^`]*)`\s*:\s*`([^`]*)`\s*\},?$", re.M)
    for m in cond.finditer(body):
        name, size, med, reg = m.groups()
        entries.append((name, int(size), None, reg.replace("${strokeWidth}", "1"), med.replace("${strokeWidth}", "1.3")))
    order = {n: i for i, n in enumerate(re.findall(r"^\s*'([\w-]+)':\s*\{\s*size:", body, re.M))}
    entries.sort(key=lambda e: order[e[0]])
    count = len(re.findall(r"^\s*'[\w-]+':\s*\{\s*size:", body, re.M))
    if count != len(entries):
        sys.exit(f"parsed {len(entries)} of {count} icon entries")
    out = ["// @generated by tools/gen_assets.py from packages/client/ui-primitives/src/icons/artwork.ts; do not edit.", "",
           "use super::super::icons::IconArtwork;", "",
           "/// Default product icon artwork: glyph, default height, optional `[w, h]` box, Regular and Medium SVG.",
           "pub const ICON_ARTWORK: &[IconArtwork] = &["]
    for name, size, aspect, reg, med in entries:
        asp = f"Some(({aspect[0]}, {aspect[1]}))" if aspect else "None"
        out.append(f"    IconArtwork {{ glyph: {json.dumps(name)}, size: {size}, aspect: {asp}, regular: r##\"" + reg + '"##, medium: r##"' + med + '"## },')
    out.append("];")
    logo = (CLIENT / "ui-primitives/src/FishLogo.tsx").read_text()
    vb = re.search(r"FISH_LOGO_VIEWBOX = \{ width: ([\d.]+), height: ([\d.]+) \}", logo)
    path = re.search(r"FISH_LOGO_PATH = '([^']+)'", logo).group(1)
    out.append("")
    out.append("/// DeepSeek fish mark from `ui-primitives/src/FishLogo.tsx`, filled with `currentColor`.")
    out.append(f"pub const FISH_LOGO_VIEWBOX: (f32, f32) = ({vb.group(1)}, {vb.group(2)});")
    out.append(f'pub const FISH_LOGO_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {vb.group(1)} {vb.group(2)}" fill="none"><path d="{path}" fill="currentColor"/></svg>"##;')
    (OUT / "icons.rs").write_text("\n".join(out) + "\n")
    return len(entries)

# ---------------------------------------------------------------- locales
LANGS = ["en", "zh", "ja", "es", "fr", "de", "ru", "pt"]


def rust_string(value):
    return json.dumps(value, ensure_ascii=False)


def gen_locales():
    extractor = HERE / "extract-locales.mjs"
    try:
        raw = subprocess.check_output(
            ["node", str(extractor), "--root", str(ORACLE)],
            text=True,
            stderr=subprocess.PIPE,
        )
    except subprocess.CalledProcessError as error:
        sys.stderr.write(error.stderr)
        sys.exit(
            "locale extraction failed; set DSH_TS_ORACLE_ROOT to a full TypeScript "
            "oracle checkout with installed workspace links"
        )
    payload = json.loads(raw)
    rows = payload["rows"]
    namespaces = sorted(payload["namespaces"])
    out = ["// @generated by tools/gen_assets.py from the client runtime locale dictionaries; do not edit.", "",
           "/// Every registered client locale namespace, in sorted order.",
           "pub const NAMESPACES: &[&str] = &["]
    out.extend(f"    {rust_string(ns)}," for ns in namespaces)
    out.extend(["];", "",
           "/// `(namespace, language, key, message)` rows copied from the React locale dictionaries.",
           "pub const MESSAGES: &[(&str, &str, &str, &str)] = &["])
    for ns, lang, key, message in rows:
        out.append(
            f"    ({rust_string(ns)}, {rust_string(lang)}, {rust_string(key)}, {rust_string(message)}),"
        )
    out.append("];")
    CORE_LOCALES.write_text("\n".join(out) + "\n")
    compat = [
        "// @generated by tools/gen_assets.py; do not edit.",
        "",
        "//! Compatibility re-exports for the canonical UI-core locale tables.",
        "//! This module owns no rows; all lookup data remains canonical in ui-core.",
        "",
        "pub use dsh_client_ui_core::locale::{MESSAGES, NAMESPACES};",
    ]
    (OUT / "locales.rs").write_text("\n".join(compat) + "\n")
    return len(rows)


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    CORE_LOCALES.parent.mkdir(parents=True, exist_ok=True)
    UI_CORE_THEME_OUT.mkdir(parents=True, exist_ok=True)
    print("tokens", gen_tokens(), "icons", gen_icons(), "messages", gen_locales())
