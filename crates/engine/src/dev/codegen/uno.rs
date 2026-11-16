//! Uno Platform C# Markup: a layer and its subtree as a fluent C# expression tree of WinUI
//! elements (`Uno.Extensions.Markup`), inside a small `UserControl` class. Lengths are fixed and
//! children sit at their offsets in a `Canvas`, as in the Flutter target before its auto layout
//! code. Whatever has no counterpart is left as a `// not mapped: …` comment in the chain.

use std::collections::BTreeSet;

use figcraft_color::{BlendMode, Color, ImageScaleMode, PaintKind};
use figcraft_doc::{
    AutoLayout, CellAlign, CrossAlign, Document, EffectKind, HConstraint, LayoutMode, LetterSpacing, LineHeight, MainAlign, Node, NodeId, NodeKind,
    Sizing, StrokeAlign, TextAlignH, TextAlignV, TextAutoResize, TextCase, TextData, TextDecoration, TextStyle, VConstraint,
};

use super::swift::one_line;
use super::{Ctx, MAX_CHILDREN, first_fill, num, stroke_color};

/// Longest string literal written (characters); the rest is cut.
const MAX_LITERAL: usize = 10_000;
/// Longest layer name written into a comment (characters).
const MAX_COMMENT: usize = 80;
/// Longest identifier or asset name written (characters).
const MAX_IDENT: usize = 40;
/// Most style runs of one text written as `Run`s.
const MAX_RUNS: usize = 200;
/// Where the app keeps the images and vectors the code refers to.
const ASSETS: &str = "ms-appx:///Assets";

/// C# indents by four spaces.
pub(crate) fn uno_indent(depth: usize) -> String {
    "    ".repeat(depth)
}

/// A C# string literal: `"` and `\` escaped, control and line separator characters as escapes,
/// never an interpolated string. Cut at [`MAX_LITERAL`] characters.
pub(crate) fn cs_literal(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars().take(MAX_LITERAL) {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Other control characters and the line and paragraph separators end a C# line.
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// C# reserved words, which an identifier may not be (all lowercase, so only camelCase meets them).
const CS_KEYWORDS: &[&str] = &[
    "abstract",
    "as",
    "base",
    "bool",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "checked",
    "class",
    "const",
    "continue",
    "decimal",
    "default",
    "delegate",
    "do",
    "double",
    "else",
    "enum",
    "event",
    "explicit",
    "extern",
    "false",
    "finally",
    "fixed",
    "float",
    "for",
    "foreach",
    "goto",
    "if",
    "implicit",
    "in",
    "int",
    "interface",
    "internal",
    "is",
    "lock",
    "long",
    "namespace",
    "new",
    "null",
    "object",
    "operator",
    "out",
    "override",
    "params",
    "private",
    "protected",
    "public",
    "readonly",
    "ref",
    "return",
    "sbyte",
    "sealed",
    "short",
    "sizeof",
    "stackalloc",
    "static",
    "string",
    "struct",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "uint",
    "ulong",
    "unchecked",
    "unsafe",
    "ushort",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
];

/// The ASCII alphanumeric words of `name` after transliteration (so non-Latin names stay
/// readable), kept whole up to [`MAX_IDENT`] characters; the first word is kept even when it alone
/// is too long (the caller cuts it).
fn ascii_words(name: &str) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut len = 0;
    for w in deunicode::deunicode(name).split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        if !kept.is_empty() && len + w.len() > MAX_IDENT {
            break;
        }
        len += w.len();
        kept.push(w.to_string());
    }
    kept
}

/// A C# identifier from a layer name: words joined as PascalCase (`pascal`) or camelCase, cut at
/// [`MAX_IDENT`] characters on a word boundary. A name left with nothing takes `kind`; a leading
/// digit gets a `_` prefix and a reserved word a `_` suffix (never `@`).
pub(crate) fn cs_ident(name: &str, pascal: bool, kind: &str) -> String {
    let mut out = String::new();
    for (i, w) in ascii_words(name).iter().enumerate() {
        let mut cs = w.chars();
        let Some(first) = cs.next() else { continue };
        // The first letter of each word is upper-case (the first word of camelCase lower-case);
        // the rest keeps its case, so `mainCard` stays recognisable.
        if i == 0 && !pascal {
            out.extend(first.to_lowercase());
        } else {
            out.extend(first.to_uppercase());
        }
        out.push_str(cs.as_str());
    }
    let mut out: String = out.chars().take(MAX_IDENT).collect();
    if out.is_empty() {
        let k: String = kind.chars().filter(char::is_ascii_alphanumeric).collect();
        let mut cs = k.chars();
        out = match cs.next() {
            Some(f) if pascal => f.to_uppercase().chain(cs).collect(),
            Some(f) => f.to_lowercase().chain(cs).collect(),
            None => "Layer".into(),
        };
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    if CS_KEYWORDS.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

/// `base` made unique among `used` (C# names are case-sensitive): `Card`, `Card2`, `Card3`, ….
pub(crate) fn cs_unique(base: &str, used: &mut BTreeSet<String>) -> String {
    let name = (1usize..)
        .map(|k| if k == 1 { base.to_string() } else { format!("{base}{k}") })
        .find(|n| !used.contains(n))
        .unwrap_or_else(|| base.to_string());
    used.insert(name.clone());
    name
}

/// The file name (without extension) of the image or vector asset of a layer: lowercase
/// `[a-z0-9_]`, starting with a letter, at most [`MAX_IDENT`] characters, unique among `used`
/// (`logo`, `logo_2`, `logo_3`, …). A name left with nothing takes `kind`.
pub(crate) fn asset_name(name: &str, kind: &str, used: &mut BTreeSet<String>) -> String {
    let mut base = ascii_words(name).iter().map(|w| w.to_ascii_lowercase()).collect::<Vec<_>>().join("_");
    base = base.chars().take(MAX_IDENT).collect();
    let base = base.trim_end_matches('_').to_string();
    let base = if base.is_empty() {
        let k: String = kind.to_ascii_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
        if k.is_empty() { "image".into() } else { k }
    } else {
        base
    };
    let base = if base.starts_with(|c: char| c.is_ascii_digit()) { format!("img_{base}") } else { base };
    let name =
        (1usize..).map(|k| if k == 1 { base.clone() } else { format!("{base}_{k}") }).find(|n| !used.contains(n)).unwrap_or_else(|| base.clone());
    used.insert(name.clone());
    name
}

/// The theme resource of one variable: the C# member name that is also the resource key, and the
/// variable's type (a colour is a brush).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UnoKey {
    pub(crate) name: String,
    pub(crate) kind: figcraft_doc::VariableType,
}

/// Whether a string variable is a font family in the theme: scoped to font family and nothing else
/// (the theme file writes it as a `FontFamily`, any other string as a `string`).
pub(crate) fn uno_font_family(v: &figcraft_doc::Variable) -> bool {
    v.kind == figcraft_doc::VariableType::String && v.scopes.as_deref().is_some_and(|sc| sc.len() == 1 && sc.iter().all(|x| x == "FONT_FAMILY"))
}

/// Names the generated theme class has itself, which no variable may take.
const THEME_MEMBERS: &[&str] = &["AppTheme", "CreateDictionary"];
/// Most collections and variables given a key; the rest are left out.
const MAX_KEY_COLLECTIONS: usize = 64;
const MAX_KEY_VARIABLES: usize = 5_000;

/// The key of every variable of the file's local collections, by variable id. It always walks all of
/// them in document order, whatever subset an export is asked for, so a key never depends on the
/// subset, and the theme export and layer code (which reads the same keys) always agree.
/// The name is the variable's PascalCase [`cs_ident`] plus `Brush` for a colour (not doubled); a name
/// taken already gets the collection's identifier in front, and one still taken a number (`cs_unique`).
pub(crate) fn uno_resource_keys(doc: &Document) -> std::collections::BTreeMap<String, UnoKey> {
    use figcraft_doc::VariableType;
    let mut used: BTreeSet<String> = THEME_MEMBERS.iter().map(|m| (*m).to_string()).collect();
    let mut out = std::collections::BTreeMap::new();
    for c in crate::library::local_collections(doc).take(MAX_KEY_COLLECTIONS) {
        for v in doc.variables.variables.iter().filter(|v| v.collection == c.id) {
            if out.len() >= MAX_KEY_VARIABLES {
                return out;
            }
            let mut base = cs_ident(&v.name, true, "Variable");
            if v.kind == VariableType::Color && !base.ends_with("Brush") {
                base.push_str("Brush");
            }
            let candidate = if used.contains(&base) { format!("{}{base}", cs_ident(&c.name, true, "Collection")) } else { base };
            let name = cs_unique(&candidate, &mut used);
            out.insert(v.id.clone(), UnoKey { name, kind: v.kind });
        }
    }
    out
}

/// Whether a mode is called `word` (any case, around spaces): how the theme export finds Light and Dark.
pub(crate) fn uno_mode_named(m: &figcraft_doc::Mode, word: &str) -> bool {
    m.name.trim().eq_ignore_ascii_case(word)
}

/// The mode of each collection that is the Light theme and the one that is the Dark theme in the theme
/// export, in the order of `colls`. A mode named light or dark (any case) is that theme; only when no
/// collection has one, the first mode is Light and the second Dark. A collection with other mode names
/// next to those is exported in its default mode (both themes); one with a single named mode uses it for
/// both. Layer code reads the same pairs, so what it pins to a theme is what the export wrote.
pub(crate) fn uno_mode_pairs<'a>(colls: &[&'a figcraft_doc::Collection]) -> Vec<(Option<&'a figcraft_doc::Mode>, Option<&'a figcraft_doc::Mode>)> {
    let any_named = colls.iter().any(|c| c.modes.iter().any(|m| uno_mode_named(m, "light") || uno_mode_named(m, "dark")));
    colls
        .iter()
        .map(|c| {
            if !any_named {
                return (c.modes.first(), c.modes.get(1).or(c.modes.first()));
            }
            match (c.modes.iter().find(|m| uno_mode_named(m, "light")), c.modes.iter().find(|m| uno_mode_named(m, "dark"))) {
                (None, None) => (c.modes.first(), c.modes.first()),
                (Some(x), None) | (None, Some(x)) => (Some(x), Some(x)),
                (Some(a), Some(b)) => (Some(a), Some(b)),
            }
        })
        .collect()
}

/// What the theme export wrote for a variable that layer code can refer to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum UnoExport {
    /// A colour or string resource (looked up with `ThemeResource.Get<T>`).
    Resource,
    /// A number the same in both themes: `public const double`, which goes anywhere a number does.
    Constant(f64),
    /// A number that differs: a `ThemeResourceKey<double>` with its value in the Light and Dark themes.
    PerMode(f64, f64),
}

/// The variables the theme export writes (the export of every local collection) with what it wrote,
/// and the Light and Dark mode ids of each collection.
#[derive(Debug, Default)]
pub(crate) struct UnoExports {
    pub(crate) vars: std::collections::BTreeMap<String, UnoExport>,
    /// By collection id: the mode that is Light and the mode that is Dark.
    pub(crate) themes: std::collections::BTreeMap<String, (String, String)>,
}

/// Which variables the export of all local collections writes, and how. A variable that does not
/// resolve to its type's value, a number that is not finite and a boolean are not written, so layer
/// code keeps their literals.
pub(crate) fn uno_exports(doc: &Document) -> UnoExports {
    use figcraft_doc::{VariableType, VariableValue};
    let colls: Vec<&figcraft_doc::Collection> = crate::library::local_collections(doc).collect();
    let pairs = uno_mode_pairs(&colls);
    let mut out = UnoExports::default();
    for (c, (l, d)) in colls.iter().zip(pairs).take(MAX_KEY_COLLECTIONS) {
        let (Some(l), Some(d)) = (l, d) else { continue };
        out.themes.insert(c.id.clone(), (l.id.clone(), d.id.clone()));
        for v in doc.variables.variables.iter().filter(|v| v.collection == c.id) {
            let at = |m: &figcraft_doc::Mode| doc.variables.resolve(&v.id, &std::collections::BTreeMap::from([(c.id.clone(), m.id.clone())]));
            let (lv, dv) = (at(l), at(d));
            let (lv, dv) = (lv.clone().or_else(|| dv.clone()), dv.or(lv));
            let export = match (v.kind, lv, dv) {
                (VariableType::Color, Some(VariableValue::Color(_)), Some(VariableValue::Color(_))) => UnoExport::Resource,
                (VariableType::String, Some(VariableValue::String(_)), Some(VariableValue::String(_))) => UnoExport::Resource,
                (VariableType::Number, Some(VariableValue::Number(a)), Some(VariableValue::Number(b))) if a.is_finite() && b.is_finite() => {
                    if a == b { UnoExport::Constant(a) } else { UnoExport::PerMode(a, b) }
                }
                _ => continue,
            };
            out.vars.insert(v.id.clone(), export);
        }
    }
    out
}

/// `Color.FromArgb(0xAA, 0xRR, 0xGG, 0xBB)` (needs `using Windows.UI;`).
pub(crate) fn cs_color(c: Color) -> String {
    let [r, g, b, a] = c.to_rgba8();
    format!("Color.FromArgb(0x{a:02X}, 0x{r:02X}, 0x{g:02X}, 0x{b:02X})")
}

/// A layer name for a comment line: one line, cut.
fn comment_name(name: &str) -> String {
    let one = one_line(name);
    let cut: String = one.chars().take(MAX_COMMENT).collect();
    if cut.chars().count() < one.chars().count() { format!("{cut}…") } else { cut }
}

/// One element of the tree before it is written: comment lines above it, the local it is held
/// in, its constructor, the chain of property calls (a call starting with `//` is a comment
/// line) and its children. Children are added with `Children.Add(x)` or `Child = x`, never with
/// the fluent `.Children(…)` / `.Child(…)`, whose load time doubles with every level of nesting.
struct Element {
    lead: Vec<String>,
    var: String,
    ctor: String,
    calls: Vec<String>,
    /// `Child` (a single child, assigned) or `Children` (added one by one), and the children.
    adds: &'static str,
    kids: Vec<Element>,
}

impl Element {
    fn new(ctor: &str) -> Self {
        Element { lead: Vec::new(), var: String::new(), ctor: ctor.to_string(), calls: Vec::new(), adds: "Children", kids: Vec::new() }
    }

    fn call(&mut self, c: impl Into<String>) {
        self.calls.push(c.into());
    }

    fn note(&mut self, what: &str) {
        self.calls.push(format!("// not mapped: {what}"));
    }

    /// The constructor and the chain at `depth`, as an expression without a trailing newline.
    fn expr(&self, depth: usize) -> String {
        let (pad, inner) = (uno_indent(depth), uno_indent(depth + 1));
        let mut out = format!("{pad}{}", self.ctor);
        for c in &self.calls {
            // A call of several lines is indented relative to its first.
            out.push_str(&format!("\n{inner}{}", c.replace('\n', &format!("\n{inner}"))));
        }
        out
    }

    /// The statements for this element and its subtree at `depth`: its comment lines, the
    /// declaration of its local, then each child's statements followed by the line that adds it.
    fn write(&self, depth: usize, out: &mut String) {
        let (pad, inner) = (uno_indent(depth), uno_indent(depth + 1));
        for l in &self.lead {
            out.push_str(&format!("{pad}{l}\n"));
        }
        out.push_str(&format!("{pad}var {} = {}", self.var, self.ctor));
        // The semicolon ends the last call, not a `// not mapped` comment after it.
        let last = self.calls.iter().rposition(|c| !c.starts_with("//"));
        if last.is_none() {
            out.push(';');
        }
        for (i, c) in self.calls.iter().enumerate() {
            out.push_str(&format!("\n{inner}{}", c.replace('\n', &format!("\n{inner}"))));
            if last == Some(i) {
                out.push(';');
            }
        }
        out.push('\n');
        for k in &self.kids {
            k.write(depth, out);
            if self.adds == "Child" {
                out.push_str(&format!("{pad}{}.Child = {};\n", self.var, k.var));
            } else {
                out.push_str(&format!("{pad}{}.Children.Add({});\n", self.var, k.var));
            }
        }
    }
}

/// Where a child sits in its parent: nowhere in particular (the root), at an offset in a
/// `Canvas`, in the flow of an `AutoLayout` (`z` is its paint order when the parent paints the first
/// child on top), over an `AutoLayout` at an offset that ignores it, or in a cell of a `Grid`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Flow,
    /// The layer the code is generated for: placed like `Flow`, but an auto layout frame that hugs
    /// its content keeps hugging (its size then follows the content, as FigCraft's layout does).
    Root,
    At(f64, f64),
    Line {
        vertical: bool,
        z: Option<usize>,
    },
    Independent {
        x: f64,
        y: f64,
        z: Option<usize>,
    },
    /// In a cell of a `Grid`: row, column, spans and the alignment in the cell.
    Cell {
        row: usize,
        column: usize,
        row_span: usize,
        column_span: usize,
        align: (CellAlign, CellAlign),
    },
    /// Over a `Grid`, across all its cells, at an offset that ignores it.
    Overlay {
        x: f64,
        y: f64,
        rows: usize,
        columns: usize,
    },
}

/// Where the gap setter `call` goes in `e` when it is left out because the gap is zero: after the
/// orientation of an `AutoLayout` (unless its space distribution makes the gaps) or after the tracks of
/// a `Grid` (the row spacing after the column spacing). `None` for any other element or call.
fn gap_slot(e: &Element, n: &Node, call: &str) -> Option<usize> {
    let after = |prefixes: &[&str]| prefixes.iter().find_map(|p| e.calls.iter().position(|c| c.starts_with(p))).map(|i| i + 1);
    match call {
        "Spacing" if e.ctor == "new AutoLayout()" && n.layout.as_ref().is_some_and(|l| !l.main_align.is_auto_gap()) => after(&[".Orientation("]),
        "ColumnSpacing" if e.ctor == "new Grid()" => after(&[".RowDefinitions("]),
        "RowSpacing" if e.ctor == "new Grid()" => after(&[".ColumnSpacing(", ".RowDefinitions("]),
        _ => None,
    }
}

/// A single-number setter that a variable can be bound to.
struct Setter {
    call: &'static str,
    fields: &'static [&'static str],
    value: Option<f64>,
    lookup: bool,
    factor: f64,
}

/// What a tree walk keeps between layers.
struct Gen<'a> {
    ctx: &'a Ctx<'a>,
    /// Asset names given out, so no two layers share a file.
    assets: BTreeSet<String>,
    /// Frames written as a `Canvas` for lack of auto layout (one warning per view says how many).
    free_frames: usize,
    /// The names of the locals given out.
    names: BTreeSet<String>,
    /// The theme resource key of every variable of the file (what `variable.export {format: "uno"}`
    /// writes); a variable without one is written as the literal it stands for.
    keys: std::collections::BTreeMap<String, UnoKey>,
    /// What the theme export writes for each of them, and which modes are Light and Dark.
    exports: UnoExports,
    /// Whether any key was written, which the view's header says.
    theme_used: bool,
}

/// Uno C# Markup for layer `id` and its subtree: a `UserControl` class whose content is the tree.
pub(crate) fn uno(doc: &Document, id: NodeId) -> String {
    let Some(root) = doc.node(id) else { return String::new() };
    let ctx = Ctx::new(doc, id);
    let mut g = Gen {
        ctx: &ctx,
        assets: BTreeSet::new(),
        free_frames: 0,
        names: BTreeSet::new(),
        keys: uno_resource_keys(doc),
        exports: uno_exports(doc),
        theme_used: false,
    };
    let mut top = match g.layer(root, 0, Place::Root) {
        Some(e) => e,
        None => {
            let mut e = Element::new("new Border()");
            e.var = "root".into();
            e
        }
    };
    if g.free_frames > 0 {
        // One warning per view, above everything else written for the root layer.
        let (count, verb) = if g.free_frames == 1 {
            ("1 frame has".to_string(), "its children are")
        } else {
            (format!("{} frames have", g.free_frames), "children are")
        };
        top.lead.insert(0, format!("// warning: {count} no auto layout: {verb} positioned absolutely and do not adapt to size."));
    }
    // The statements sit two levels in: namespace member, constructor body.
    let mut body = String::new();
    top.write(2, &mut body);
    body.push_str(&format!("{}Content = {};\n", uno_indent(2), top.var));
    let mut out = String::new();
    let usings: Vec<&str> = [
        ("using Microsoft.UI.Text;", "FontWeights."),
        ("using Windows.Foundation;", "new Rect("),
        ("using Windows.UI;", "Color.FromArgb("),
        ("using Windows.UI.Text;", "FontStyle."),
        ("using Uno.Toolkit.UI;", "new AutoLayout("),
    ]
    .into_iter()
    .filter(|(_, marker)| body.contains(marker))
    .map(|(u, _)| u)
    .collect();
    for u in &usings {
        out.push_str(u);
        out.push('\n');
    }
    if !usings.is_empty() {
        out.push('\n');
    }
    // A view named like a WinUI type (`Button`, `Border`) would hide it in the tree below.
    let mut name = cs_ident(&root.name, true, "Layer");
    if !name.ends_with("View") {
        name.push_str("View");
    }
    out.push_str(&format!("// {}\n", comment_name(&root.name)));
    if g.theme_used {
        out.push_str("// theme: AppTheme comes from variable.export {format: \"uno\"}\n");
    }
    out.push_str("namespace MyApp;\n\n");
    out.push_str(&format!("internal sealed partial class {name} : UserControl\n{{\n"));
    out.push_str(&format!("    public {name}()\n    {{\n{body}    }}\n}}\n"));
    out
}

impl Gen<'_> {
    /// The variable bound to the first of `fields` of `n` that has a theme resource key.
    fn key_of(&self, n: &Node, fields: &[&str]) -> Option<(&figcraft_doc::Variable, &UnoKey)> {
        let v = fields.iter().find_map(|f| crate::devinspect::bound_variable(self.ctx.doc, n, f))?;
        // A variable the export leaves out (no value, a boolean) has no member to refer to.
        self.exports.vars.contains_key(&v.id).then_some(())?;
        // A layer on a mode the export does not write (a third mode) shows values the theme does not hold.
        if self.mode_not_exported(n.id).iter().any(|(c, _)| *c == v.collection) {
            return None;
        }
        self.keys.get(&v.id).map(|k| (v, k))
    }

    /// The collections whose mode on layer `id` (its own pin, or its ancestors') is neither the Light nor
    /// the Dark mode of the export, with that mode's id.
    fn mode_not_exported(&self, id: NodeId) -> Vec<(String, String)> {
        let modes = self.ctx.doc.modes_for(id);
        self.exports.themes.iter().filter_map(|(c, (l, d))| modes.get(c).filter(|m| *m != l && *m != d).map(|m| (c.clone(), m.clone()))).collect()
    }

    /// The theme layer `id` is on because of the modes it is pinned to (its own, or its ancestors'): `Some(true)`
    /// for Dark and `Some(false)` for Light, in the first collection (by id) that the export maps to the two
    /// themes and that is pinned to one of them. `None` where the app's theme decides.
    fn pinned_theme(&self, id: NodeId) -> Option<bool> {
        let modes = self.ctx.doc.modes_for(id);
        self.exports.themes.iter().find_map(|(c, (l, d))| {
            let m = modes.get(c)?;
            if l == d {
                None
            } else if m == d {
                Some(true)
            } else if m == l {
                Some(false)
            } else {
                None
            }
        })
    }

    /// `.RequestedTheme(…)` on the outermost element of a layer that is pinned to a different theme than
    /// the one it sits in (the app's theme for the root), and a note when it is pinned to a mode the export
    /// does not write, whose variables are therefore literals.
    fn pin_theme(&mut self, e: &mut Element, n: &Node) {
        let parent = if n.id == self.ctx.root { None } else { self.ctx.doc.ancestors(n.id).first().and_then(|p| self.pinned_theme(*p)) };
        if let Some(dark) = self.pinned_theme(n.id).filter(|t| Some(*t) != parent) {
            e.call(format!(".RequestedTheme(ElementTheme.{})", if dark { "Dark" } else { "Light" }));
        }
        for (c, m) in &n.var_modes {
            if self.mode_not_exported(n.id).iter().any(|(oc, om)| oc == c && om == m) {
                let coll = self.ctx.doc.variables.collection(c);
                let name = coll.map_or("a collection", |c| c.name.as_str());
                let mode = coll.and_then(|c| c.modes.iter().find(|x| x.id == *m)).map_or("a mode", |x| x.name.as_str());
                e.note(&format!("{} on mode {} is not exported: its variables are written as literals", comment_name(name), comment_name(mode)));
            }
        }
    }

    /// How a number of `n` that may be bound to a variable (through the first of `fields` that is) is
    /// written, for a property whose literal is `value`: the literal when nothing is bound, the variable
    /// has no member, or its value is not what the layer shows (a stale binding, or a unit that is not
    /// pixels); `AppTheme.<Key>` for a constant; for a number that differs by mode a `ThemeResource`
    /// lookup where `lookup` (the property takes a plain number), else the literal with a note.
    fn number(&mut self, e: &mut Element, n: &Node, fields: &[&str], value: f64, lookup: bool) -> String {
        let literal = num(value);
        let Some((v, key)) = self.key_of(n, fields) else { return literal };
        let (id, name, key_name, kind) = (v.id.clone(), v.name.clone(), key.name.clone(), key.kind);
        let Some(export) = self.exports.vars.get(&id).copied() else { return literal };
        if kind != figcraft_doc::VariableType::Number || !value.is_finite() {
            return literal;
        }
        let shows = |x: f64| (x - value).abs() <= 1e-4;
        match export {
            UnoExport::Constant(a) if shows(a) => {
                self.theme_used = true;
                format!("AppTheme.{}", key_name)
            }
            UnoExport::PerMode(a, b) if shows(a) || shows(b) => {
                if lookup {
                    self.theme_used = true;
                    format!("ThemeResource.Get<double>(AppTheme.{})", key_name)
                } else {
                    e.note(&format!("variable {} differs by mode here", comment_name(&name)));
                    literal
                }
            }
            _ => literal,
        }
    }

    /// The single-number setters of `n`'s own element `e` (a wrapper of the layer, never a child
    /// layer) rewritten to the variables they are bound to: spacing, size, opacity, font size, stroke
    /// weight and a uniform corner radius.
    fn bind_numbers(&mut self, e: &mut Element, n: &Node, outermost: bool) {
        let font_size = n.kind.text().map(|t| t.style.font_size);
        let uniform = n.corners.uniform().filter(|r| *r > 0.0);
        let sided = n.stroke.sides.is_some();
        // The call, the fields it can be bound through, its value, whether it takes a plain number (a
        // lookup fits), and the factor a variable's value has (an opacity variable is a percentage).
        let setter = |call, fields, value, lookup, factor| Setter { call, fields, value, lookup, factor };
        let gap = n.layout.as_ref().map_or(0.0, |l| l.gap);
        let cross = n.layout.as_ref().map_or(0.0, |l| l.cross_gap);
        let table = [
            setter("Spacing", &["gap"][..], Some(gap), true, 1.0),
            setter("ColumnSpacing", &["gap"][..], Some(gap), true, 1.0),
            setter("RowSpacing", &["crossGap"][..], Some(cross), true, 1.0),
            setter("Width", &["width"][..], Some(n.width), true, 1.0),
            setter("Height", &["height"][..], Some(n.height), true, 1.0),
            setter("Opacity", &["opacity"][..], Some(f64::from(n.opacity)), true, 100.0),
            setter("FontSize", &["fontSize"][..], font_size, true, 1.0),
            setter("StrokeThickness", &["strokeWeight"][..], Some(n.stroke.weight), true, 1.0),
            setter("BorderThickness", &["strokeWeight"][..], (!sided).then_some(n.stroke.weight), false, 1.0),
            setter("CornerRadius", &["cornerRadius"][..], uniform, false, 1.0),
        ];
        for Setter { call, fields, value, lookup, factor } in table {
            let Some(value) = value else { continue };
            // A lookup cannot be divided (`ThemeResource.Get<double>(…) / 100` does not compile): a number
            // that differs by theme stays a literal where the variable has a factor.
            let lookup = lookup && factor == 1.0;
            let literal = format!(".{call}({})", num(value));
            let i = match e.calls.iter().position(|c| *c == literal) {
                Some(i) => i,
                // A gap of zero is not written, but it may be the value in one theme only.
                None => {
                    // An opacity of 100% is not written either, and a theme may have less: the layer's
                    // outermost element says why it does not follow the variable.
                    if call == "Opacity" && outermost && value == 1.0 {
                        let mut notes = Element::new("");
                        self.number(&mut notes, n, fields, 100.0, false);
                        e.calls.extend(notes.calls);
                    }
                    let Some(at) = gap_slot(e, n, call).filter(|_| lookup && value == 0.0) else { continue };
                    let bound = self.number(&mut Element::new(""), n, fields, 0.0, true);
                    if !bound.starts_with("ThemeResource.Get") {
                        continue;
                    }
                    e.calls.insert(at, literal);
                    at
                }
            };
            let mut notes = Element::new("");
            let shown = value * factor;
            let expr = self.number(&mut notes, n, fields, shown, lookup);
            if expr != num(shown)
                && let Some(c) = e.calls.get_mut(i)
            {
                *c = if factor == 1.0 { format!(".{call}({expr})") } else { format!(".{call}({expr} / {})", num(factor)) };
            }
            // The note comes above the call it is about.
            for (k, note) in notes.calls.into_iter().enumerate() {
                e.calls.insert(i + k, note);
            }
        }
    }

    /// The padding of `n`'s layout as written: `base` is top, right, bottom, left, `weights` the border
    /// each side is to give up (a border pushes content in by its thickness). A side bound to a
    /// constant is `AppTheme.<Key>`, less the weight (`AppTheme.<Key> - 2`, or `- AppTheme.<Stroke>` when
    /// that is a constant too); one bound to a number that differs by mode stays a literal with a note.
    fn padding(&mut self, n: &Node, base: [f64; 4], weights: [f64; 4]) -> Padding {
        let mut notes = Element::new("");
        let mut out = Padding { v: [0.0; 4], x: Default::default(), notes: Vec::new() };
        for i in 0..4 {
            let (Some(b), Some(w), Some(fields)) = (base.get(i), weights.get(i), super::PADDING.get(i)) else { continue };
            let pad = self.number(&mut notes, n, fields, *b, false);
            let value = b - w;
            let text = if *w == 0.0 {
                pad
            } else {
                let stroke = if n.stroke.sides.is_none() { self.number(&mut Element::new(""), n, &["strokeWeight"], *w, false) } else { num(*w) };
                if pad == num(*b) && stroke == num(*w) { num(value) } else { format!("{pad} - {stroke}") }
            };
            if let (Some(v), Some(x)) = (out.v.get_mut(i), out.x.get_mut(i)) {
                *v = value;
                *x = text;
            }
        }
        for note in notes.calls {
            if !out.notes.contains(&note) {
                out.notes.push(note);
            }
        }
        out
    }

    /// Every element `bind_numbers` applies to for `n`: `e` and the wrappers inside it that are not
    /// layers of their own (a layer's element starts with its name comment).
    fn bind_tree(&mut self, e: &mut Element, n: &Node, outermost: bool) {
        self.bind_numbers(e, n, outermost);
        for k in &mut e.kids {
            if k.lead.is_empty() {
                self.bind_tree(k, n, false);
            }
        }
    }

    /// The brush for a colour bound to a variable: `ThemeResource.Get<Brush>(AppTheme.<Key>)`. `None`
    /// when `field` is not bound to a colour with a key, or when the colour cannot be the brush as it
    /// is (a paint with its own opacity, or a paint that is not a plain colour): the literal stays, with
    /// a note in the first case.
    fn bound_colour(&mut self, e: &mut Element, n: &Node, field: &str, paints: &[figcraft_color::Paint]) -> Option<String> {
        let (v, key) = self.key_of(n, &[field])?;
        if key.kind != figcraft_doc::VariableType::Color {
            return None;
        }
        let first = paints.iter().find(|p| p.visible)?;
        let PaintKind::Solid { color } = &first.kind else { return None };
        if first.opacity < 1.0 || color.a < 1.0 {
            e.note(&format!("variable {} with paint opacity written as a literal", comment_name(&v.name)));
            return None;
        }
        let expr = format!("ThemeResource.Get<Brush>(AppTheme.{})", key.name);
        self.theme_used = true;
        Some(expr)
    }

    /// A local name from a layer name, unique in the view (`card`, `card2`, …).
    fn fresh(&mut self, name: &str, kind: &str) -> String {
        let base = cs_ident(name, false, kind);
        cs_unique(&base, &mut self.names)
    }

    /// A layer and its subtree at `depth` (levels of nesting), placed in its parent as `at` says.
    /// `None` for a layer that draws nothing.
    fn layer(&mut self, n: &Node, depth: usize, at: Place) -> Option<Element> {
        if matches!(n.kind, NodeKind::Slice) {
            return None;
        }
        // The parent's name comes before its children's.
        let var = self.fresh(&n.name, n.kind.label());
        if self.ctx.too_deep(depth) {
            let mut e = Element::new("new Border()");
            e.lead.push(format!("// {} …", comment_name(&n.name)));
            e.var = var;
            return Some(e);
        }
        let mut e = match &n.kind {
            NodeKind::Text(t) => self.text(n, t, at),
            NodeKind::Ellipse { start, sweep, inner } => self.ellipse(n, (*start, *sweep, *inner), at),
            NodeKind::Rectangle | NodeKind::Group | NodeKind::Section { .. } => self.boxed(n, depth, at),
            k if k.is_frame_like() => self.boxed(n, depth, at),
            _ => self.asset(n, at),
        };
        e.var = var;
        self.bind_tree(&mut e, n, true);
        self.pin_theme(&mut e, n);
        // The layer's name is the last comment line above the statement that creates its outermost
        // element, below any `// warning:` line: the plugin that post-processes the code pairs
        // elements with layers by it. `// not mapped:` lines sit in the chain, below the constructor.
        e.lead.push(format!("// {}", comment_name(&n.name)));
        Some(e)
    }

    /// A frame-like layer, group or rectangle. Auto layout is an `AutoLayout` (horizontal,
    /// vertical) or a `Grid` (grid mode); anything else is a `Border` holding a `Canvas` with the
    /// children at their offsets.
    fn boxed(&mut self, n: &Node, depth: usize, at: Place) -> Element {
        match n.layout.as_ref() {
            Some(l) if !matches!(n.kind, NodeKind::Rectangle) => self.auto_layout(n, l, depth, at),
            _ => self.canvas_box(n, depth, at),
        }
    }

    /// A frame with auto layout: an `AutoLayout` (or, in grid mode, a `Grid`) that takes the box
    /// (fill, border, corners) itself. A `Border` pushes its content in by its thickness, so
    /// the padding is written less the stroke weight, as FigCraft's layout ignores strokes (unless
    /// they are included). Where that would be negative the border sits behind the layout in a
    /// `Grid`, as for a frame without auto layout.
    fn auto_layout(&mut self, n: &Node, l: &AutoLayout, depth: usize, at: Place) -> Element {
        let [pt, pr, pb, pl] = l.padding;
        let weights = match (stroke_color(n), n.stroke.sides) {
            (None, _) => [0.0; 4],
            (Some(_), Some(s)) => s,
            (Some(_), None) => [n.stroke.weight; 4],
        };
        let weights = if l.strokes_included { [0.0; 4] } else { weights };
        let pad = [pt - weights[0], pr - weights[1], pb - weights[2], pl - weights[3]];
        let behind = pad.iter().any(|p| *p < 0.0);
        let grid = l.mode == LayoutMode::Grid;
        let mut line = Element::new(if grid { "new Grid()" } else { "new AutoLayout()" });
        let kids = self.ctx.kids(n);
        let vertical = l.mode == LayoutMode::Vertical;
        let mut absolute = false;
        // Grid mode: where FigCraft's own layout puts each child.
        let (cells, rows) =
            if grid { figcraft_layout::grid_place(self.ctx.doc, l, &figcraft_layout::flow_children(self.ctx.doc, n.id)) } else { (Vec::new(), 0) };
        let tracks = GridTracks::new(l, rows);
        let frame_align = (
            match l.main_align {
                MainAlign::Center => CellAlign::Center,
                MainAlign::Max => CellAlign::Max,
                _ => CellAlign::Min,
            },
            match l.cross_align {
                CrossAlign::Center => CellAlign::Center,
                CrossAlign::Max => CellAlign::Max,
                _ => CellAlign::Min,
            },
        );
        for (i, k) in kids.iter().enumerate().take(MAX_CHILDREN) {
            let Some(c) = self.ctx.doc.node(*k) else { continue };
            // "First on top": the paint order descends, the order of the children stays.
            let z = (l.reverse_z && !grid).then_some(kids.len() - i);
            let place = if c.child_layout.absolute {
                absolute = true;
                let [_, _, _, _, x, y] = c.transform.as_coeffs();
                if grid {
                    // Against the grid's padded box, the offsets are the frame's less the padding.
                    Place::Overlay {
                        x: x - if behind { pl } else { pad[3] },
                        y: y - if behind { pt } else { pad[0] },
                        rows: tracks.rows,
                        columns: tracks.columns,
                    }
                } else {
                    Place::Independent { x, y, z }
                }
            } else if grid {
                match cells.iter().find(|cell| cell.id == *k) {
                    Some(cell) => {
                        let (cl, cr) = (cell.column.min(tracks.columns - 1), cell.row.min(tracks.rows - 1));
                        Place::Cell {
                            row: cr,
                            column: cl,
                            row_span: cell.row_span.min(tracks.rows - cr),
                            column_span: cell.column_span.min(tracks.columns - cl),
                            align: (c.child_layout.grid_align_h.unwrap_or(frame_align.0), c.child_layout.grid_align_v.unwrap_or(frame_align.1)),
                        }
                    }
                    None => Place::Flow,
                }
            } else {
                Place::Line { vertical, z }
            };
            line.kids.extend(self.layer(c, depth + 1, place));
        }
        // The Toolkit grows a hugging layout to cover a child that ignores it; FigCraft's does not.
        let (aw, ah) = axes(n, at);
        let force = (absolute && aw == Sizing::Hug, absolute && ah == Sizing::Hug);
        let size = |e: &mut Element| {
            dims(e, n, if force.0 { Sizing::Fixed } else { aw }, if force.1 { Sizing::Fixed } else { ah });
            if force.0 || force.1 {
                e.note("hug size fixed: an absolute child would enlarge it");
            }
        };
        let mut outer;
        if behind {
            // The layout inside keeps the whole padding; the border is drawn behind it.
            let mut border = Element::new("new Border()");
            self.paint_box(&mut border, n, false, at);
            let whole = self.padding(n, [pt, pr, pb, pl], [0.0; 4]);
            if grid {
                grid_calls(&mut line, l, &tracks, &whole);
            } else {
                layout_calls(&mut line, l, &whole);
            }
            outer = Element::new("new Grid()");
            place(&mut outer, n, at);
            size(&mut outer);
            border.var = self.fresh(&format!("{} border", n.name), "border");
            line.var = self.fresh(&format!("{} layout", n.name), "layout");
            outer.kids = vec![border, line];
            common(&mut outer, n);
        } else {
            outer = line;
            place(&mut outer, n, at);
            size(&mut outer);
            self.paint_box(&mut outer, n, false, at);
            let less = self.padding(n, [pt, pr, pb, pl], weights);
            if grid {
                grid_calls(&mut outer, l, &tracks, &less);
            } else {
                layout_calls(&mut outer, l, &less);
            }
            common(&mut outer, n);
        }
        if n.clip && n.corners.radii.iter().all(|r| *r <= 0.0) && !n.children.is_empty() {
            clip(&mut outer, n, at);
        }
        outer
    }

    /// A frame-like layer, group or rectangle without a layout of its own to map: a `Border`
    /// with its fill, stroke and corners holding a `Canvas` with the children at their offsets.
    /// With a stroke and children the border sits behind the canvas in a `Grid`, since a `Border`
    /// pushes its content in by its thickness.
    fn canvas_box(&mut self, n: &Node, depth: usize, at: Place) -> Element {
        let mut border = Element::new("new Border()");
        let sized = !matches!(n.kind, NodeKind::Group | NodeKind::Section { .. });
        self.paint_box(&mut border, n, sized, at);
        let mut canvas = Element::new("new Canvas()");
        for k in self.ctx.kids(n).iter().take(MAX_CHILDREN) {
            let Some(c) = self.ctx.doc.node(*k) else { continue };
            let [_, _, _, _, x, y] = c.transform.as_coeffs();
            canvas.kids.extend(self.layer(c, depth + 1, Place::At(x, y)));
        }
        let has_kids = !canvas.kids.is_empty();
        if has_kids {
            canvas.var = self.fresh(&format!("{} canvas", n.name), "canvas");
            if n.layout.is_none() {
                self.free_frames += 1;
            }
        }
        let mut outer;
        if has_kids && stroke_color(n).is_some() {
            outer = Element::new("new Grid()");
            place(&mut outer, n, at);
            size(&mut outer, n, at);
            border.calls.retain(|c| !c.starts_with(".Width(") && !c.starts_with(".Height("));
            border.var = self.fresh(&format!("{} border", n.name), "border");
            outer.kids = vec![border, canvas];
            common(&mut outer, n);
        } else {
            outer = border;
            place(&mut outer, n, at);
            if has_kids {
                outer.adds = "Child";
                outer.kids = vec![canvas];
            }
            common(&mut outer, n);
        }
        if n.clip && has_kids && n.corners.radii.iter().all(|r| *r <= 0.0) {
            clip(&mut outer, n, at);
        }
        outer
    }

    /// The fill, stroke and corners of a `Border`.
    fn paint_box(&mut self, e: &mut Element, n: &Node, sized: bool, at: Place) {
        if sized {
            size(e, n, at);
        }
        let visible: Vec<_> = n.fills.iter().filter(|p| p.visible).collect();
        match visible.first().map(|p| &p.kind) {
            Some(PaintKind::Image(img)) => {
                let name = asset_name(&n.name, "image", &mut self.assets);
                let stretch = match img.scale_mode {
                    ImageScaleMode::Fit => "Uniform",
                    ImageScaleMode::Fill | ImageScaleMode::Crop | ImageScaleMode::Tile => "UniformToFill",
                };
                e.call(format!(".Background(new ImageBrush().ImageSource(\"{ASSETS}/{name}.png\").Stretch(Stretch.{stretch}))"));
                match img.scale_mode {
                    ImageScaleMode::Crop => e.note("image crop (drawn as fill)"),
                    ImageScaleMode::Tile => e.note("tiled image (drawn as fill)"),
                    ImageScaleMode::Fill | ImageScaleMode::Fit => {}
                }
            }
            Some(PaintKind::Gradient(_)) => {
                if let Some(c) = first_fill(n) {
                    e.call(format!(".Background({})", cs_color(c)));
                }
                e.note("gradient fill (its first stop colour is used)");
            }
            Some(PaintKind::Pattern(_)) => e.note("pattern fill"),
            Some(PaintKind::Solid { .. }) => {
                if let Some(c) = first_fill(n) {
                    let brush = self.bound_colour(e, n, "fill", &n.fills).unwrap_or_else(|| cs_color(c));
                    e.call(format!(".Background({brush})"));
                }
            }
            None => {}
        }
        if visible.len() > 1 {
            e.note(&format!("{} more fills (only the first is drawn)", visible.len() - 1));
        }
        if let Some(c) = stroke_color(n) {
            let brush = self.bound_colour(e, n, "stroke", &n.strokes).unwrap_or_else(|| cs_color(c));
            e.call(format!(".BorderBrush({brush})"));
            match n.stroke.sides {
                // Per-side weights are top, right, bottom, left; `Thickness` takes left first.
                Some([t, r, b, l]) => e.call(format!(".BorderThickness(new Thickness({}, {}, {}, {}))", num(l), num(t), num(r), num(b))),
                None => e.call(format!(".BorderThickness({})", num(n.stroke.weight))),
            }
            if n.stroke.align != StrokeAlign::Inside {
                e.note("stroke outside or centred (a border is drawn inside)");
            }
        }
        let [tl, tr, br, bl] = n.corners.radii;
        if n.corners.uniform().is_some() {
            if tl > 0.0 {
                e.call(format!(".CornerRadius({})", num(tl)));
            }
        } else {
            e.call(format!(".CornerRadius(new CornerRadius({}, {}, {}, {}))", num(tl), num(tr), num(br), num(bl)));
        }
        if n.corners.smoothing > 0.0 && n.corners.radii.iter().any(|r| *r > 0.0) {
            e.note("corner smoothing");
        }
    }

    /// An ellipse: `Ellipse` with `Fill` and a centred `Stroke`.
    fn ellipse(&mut self, n: &Node, (start, sweep, inner): (f64, f64, f64), at: Place) -> Element {
        let mut e = Element::new("new Ellipse()");
        place(&mut e, n, at);
        size(&mut e, n, at);
        if let Some(c) = first_fill(n) {
            let brush = self.bound_colour(&mut e, n, "fill", &n.fills).unwrap_or_else(|| cs_color(c));
            e.call(format!(".Fill({brush})"));
        }
        if let Some(c) = stroke_color(n) {
            let brush = self.bound_colour(&mut e, n, "stroke", &n.strokes).unwrap_or_else(|| cs_color(c));
            e.call(format!(".Stroke({brush})"));
            e.call(format!(".StrokeThickness({})", num(n.stroke.weight)));
            if n.stroke.align != StrokeAlign::Center {
                e.note("stroke inside or outside (an ellipse stroke is centred)");
            }
        }
        if start != 0.0 || (sweep - std::f64::consts::TAU).abs() > 1e-6 || inner > 0.0 {
            e.note("arc or ring (drawn as a full ellipse)");
        }
        common(&mut e, n);
        e
    }

    /// A vector, shape or other layer without a counterpart: a `Path` with the outline as path
    /// data, which takes the theme's colours; or, when the layer is more than one plain fill and
    /// one plain stroke, the image the app is to hold.
    fn asset(&mut self, n: &Node, at: Place) -> Element {
        if let Some(e) = self.path(n, at) {
            return e;
        }
        let name = asset_name(&n.name, n.kind.label(), &mut self.assets);
        let mut e = Element::new("new Image()");
        e.lead.push(format!("// {} \"{}\": export it as a PNG to Assets/{name}.png", n.kind.label(), comment_name(&n.name)));
        place(&mut e, n, at);
        e.call(format!(".Source(\"{ASSETS}/{name}.png\")"));
        size(&mut e, n, at);
        e.call(".Stretch(Stretch.Uniform)");
        common(&mut e, n);
        e
    }

    /// The layer's outline as a `Microsoft.UI.Xaml.Shapes.Path` (written in full: the implicit
    /// usings bring in `System.IO`, whose `Path` clashes), with at most one solid fill and one solid
    /// stroke. `None` when the layer needs the image: a gradient, image or pattern paint, several
    /// fills or strokes, effects, no outline, or an outline past [`MAX_PATH_ELEMENTS`].
    fn path(&mut self, n: &Node, at: Place) -> Option<Element> {
        let fills: Vec<_> = n.fills.iter().filter(|p| p.visible).collect();
        let strokes: Vec<_> = n.strokes.iter().filter(|p| p.visible).collect();
        let plain = |ps: &[&figcraft_color::Paint]| ps.iter().all(|p| matches!(p.kind, PaintKind::Solid { .. }));
        if fills.len() > 1 || strokes.len() > 1 || !plain(&fills) || !plain(&strokes) || n.effects.iter().any(|f| f.visible) {
            return None;
        }
        let (outline, rule) = figcraft_render::node_outline(self.ctx.doc, n)?;
        let data = path_data(&outline, rule)?;
        let mut e = Element::new("new Microsoft.UI.Xaml.Shapes.Path()");
        place(&mut e, n, at);
        e.call(format!(".Data({})", cs_literal(&data)));
        if let Some(c) = first_fill(n) {
            let brush = self.bound_colour(&mut e, n, "fill", &n.fills).unwrap_or_else(|| cs_color(c));
            e.call(format!(".Fill({brush})"));
        }
        if let Some(c) = stroke_color(n) {
            let brush = self.bound_colour(&mut e, n, "stroke", &n.strokes).unwrap_or_else(|| cs_color(c));
            e.call(format!(".Stroke({brush})"));
            e.call(format!(".StrokeThickness({})", num(n.stroke.weight)));
            if n.stroke.align != StrokeAlign::Center {
                // A `Path` stroke is centred on the outline.
                e.note("stroke inside or outside (drawn centred)");
            }
        }
        size(&mut e, n, at);
        common(&mut e, n);
        Some(e)
    }

    /// Text: a `TextBlock`, in a `Grid` of the box's height when it is aligned to the middle or
    /// bottom of a fixed box. An explicit line height puts half the leading above the first line in
    /// FigCraft and all of it below in Uno, so the text is moved down by the half-leading.
    fn text(&mut self, n: &Node, t: &TextData, at: Place) -> Element {
        let fixed = matches!(t.auto_resize, TextAutoResize::None | TextAutoResize::Truncate);
        let framed = fixed && t.align_v != TextAlignV::Top;
        let mut tb = text_block(n, t, !framed, line_axes(n, at));
        // The colour and family a variable is bound to, in place of the literals.
        if let Some(brush) = self.bound_colour(&mut tb, n, "fill", &n.fills)
            && let Some(i) = tb.calls.iter().position(|c| c.starts_with(".Foreground("))
            && let Some(c) = tb.calls.get_mut(i)
        {
            *c = format!(".Foreground({brush})");
        }
        let family = self
            .key_of(n, &["fontFamily"])
            .filter(|(v, _)| uno_font_family(v))
            .map(|(_, k)| format!("ThemeResource.Get<FontFamily>(AppTheme.{})", k.name));
        if let Some(expr) = family
            && let Some(c) = tb.calls.iter_mut().find(|c| c.starts_with(".FontFamily("))
        {
            *c = format!(".FontFamily({expr})");
            self.theme_used = true;
        }
        let leading = leading(&t.style);
        // In a `Canvas` the offset takes the shift; anywhere else the recipe below does.
        let at_text = match (leading, at) {
            (Leading::Shift(h), Place::At(x, y)) if !framed => Place::At(x, y + h),
            _ => at,
        };
        if !framed {
            place(&mut tb, n, at_text);
            leading_calls(&mut tb, leading, !matches!(at_text, Place::At(..)));
            common(&mut tb, n);
            return tb;
        }
        leading_calls(&mut tb, leading, true);
        tb.call(format!(".VerticalAlignment(VerticalAlignment.{})", if t.align_v == TextAlignV::Middle { "Center" } else { "Bottom" }));
        let mut g = Element::new("new Grid()");
        place(&mut g, n, at);
        size(&mut g, n, at);
        tb.var = self.fresh(&format!("{} text", n.name), "text");
        g.kids = vec![tb];
        common(&mut g, n);
        g
    }
}

/// The calls that address a child in its parent, first in its chain: the `Canvas` offsets, or
/// the attached `AutoLayout` call (fill on an axis, or independent of the layout), the paint
/// order and the size limits.
fn place(e: &mut Element, n: &Node, at: Place) {
    let mut lead: Vec<String> = Vec::new();
    let z = |z: Option<usize>, lead: &mut Vec<String>| {
        if let Some(z) = z {
            lead.push(format!(".Canvas(zIndex: {z})"));
        }
    };
    match at {
        Place::Flow | Place::Root => {}
        // The offsets read as the element's address.
        Place::At(x, y) => lead.push(format!(".Canvas(left: {}, top: {})", num(x), num(y))),
        Place::Line { vertical, z: order } => {
            let cl = &n.child_layout;
            let (primary, counter) = if vertical { (cl.sizing_v, cl.sizing_h) } else { (cl.sizing_h, cl.sizing_v) };
            let mut args: Vec<&str> = Vec::new();
            if primary == Sizing::Fill {
                args.push("primaryAlignment: AutoLayoutPrimaryAlignment.Stretch");
            }
            if counter == Sizing::Fill {
                args.push("counterAlignment: AutoLayoutAlignment.Stretch");
            }
            if !args.is_empty() {
                lead.push(format!(".AutoLayout({})", args.join(", ")));
            }
            z(order, &mut lead);
            for (name, v) in [("MinWidth", cl.min_w), ("MaxWidth", cl.max_w), ("MinHeight", cl.min_h), ("MaxHeight", cl.max_h)] {
                if let Some(v) = v.filter(|v| v.is_finite()) {
                    lead.push(format!(".{name}({})", num(v)));
                }
            }
        }
        Place::Cell { row, column, row_span, column_span, align } => {
            let mut args = format!("row: {row}, column: {column}");
            if row_span > 1 {
                args.push_str(&format!(", rowSpan: {row_span}"));
            }
            if column_span > 1 {
                args.push_str(&format!(", columnSpan: {column_span}"));
            }
            lead.push(format!(".Grid({args})"));
            cell_alignment(n, align, &mut lead);
            let cl = &n.child_layout;
            for (name, v) in [("MinWidth", cl.min_w), ("MaxWidth", cl.max_w), ("MinHeight", cl.min_h), ("MaxHeight", cl.max_h)] {
                if let Some(v) = v.filter(|v| v.is_finite()) {
                    lead.push(format!(".{name}({})", num(v)));
                }
            }
        }
        Place::Overlay { x, y, rows, columns } => {
            lead.push(format!(".Grid(row: 0, column: 0, rowSpan: {rows}, columnSpan: {columns})"));
            lead.push(".HorizontalAlignment(HorizontalAlignment.Left)".into());
            lead.push(".VerticalAlignment(VerticalAlignment.Top)".into());
            lead.push(format!(".Margin({}, {}, 0, 0)", num(x), num(y)));
            if n.constraints.horizontal != HConstraint::Left || n.constraints.vertical != VConstraint::Top {
                e.note("constraints (the child stays at its top-left offset)");
            }
        }
        Place::Independent { x, y, z: order } => {
            lead.push(".AutoLayout(isIndependentLayout: true)".into());
            z(order, &mut lead);
            lead.push(".HorizontalAlignment(HorizontalAlignment.Left)".into());
            lead.push(".VerticalAlignment(VerticalAlignment.Top)".into());
            lead.push(format!(".Margin({}, {}, 0, 0)", num(x), num(y)));
            if n.constraints.horizontal != HConstraint::Left || n.constraints.vertical != VConstraint::Top {
                e.note("constraints (the child stays at its top-left offset)");
            }
        }
    }
    e.calls.splice(0..0, lead);
}

/// The sizes of a cell child's alignment: a filling axis stretches (the cell's default), any
/// other aligns in its cell.
fn cell_alignment(n: &Node, align: (CellAlign, CellAlign), lead: &mut Vec<String>) {
    let cl = &n.child_layout;
    if cl.sizing_h != Sizing::Fill {
        let a = match align.0 {
            CellAlign::Min => "Left",
            CellAlign::Center => "Center",
            CellAlign::Max => "Right",
        };
        lead.push(format!(".HorizontalAlignment(HorizontalAlignment.{a})"));
    }
    if cl.sizing_v != Sizing::Fill {
        let a = match align.1 {
            CellAlign::Min => "Top",
            CellAlign::Center => "Center",
            CellAlign::Max => "Bottom",
        };
        lead.push(format!(".VerticalAlignment(VerticalAlignment.{a})"));
    }
}

/// Clip content to the layer's box. The clip is a fixed rectangle, so it is written only for a
/// layer that is fixed on both axes; one that hugs or fills would cut its content at the size it has
/// in the design once it grows.
fn clip(e: &mut Element, n: &Node, at: Place) {
    if axes(n, at) == (Sizing::Fixed, Sizing::Fixed) {
        e.call(format!(".Clip(new RectangleGeometry().Rect(new Rect(0, 0, {}, {})))", num(n.width), num(n.height)));
    } else {
        e.note("clip content on a frame that hugs or fills");
    }
}

/// How a layer sizes on each axis: in an auto layout flow as its parent lays it out, as the root by its
/// own hug, and fixed everywhere else.
fn axes(n: &Node, at: Place) -> (Sizing, Sizing) {
    match at {
        Place::Line { .. } | Place::Cell { .. } => (n.child_layout.sizing_h, n.child_layout.sizing_v),
        // With no parent to fill, only a hug of the root's own auto layout is kept.
        Place::Root if n.layout.is_some() && n.kind.is_frame_like() => {
            let own = |s: Sizing| if s == Sizing::Hug { Sizing::Hug } else { Sizing::Fixed };
            (own(n.child_layout.sizing_h), own(n.child_layout.sizing_v))
        }
        _ => (Sizing::Fixed, Sizing::Fixed),
    }
}

/// [`axes`] for a text in a flow (outside one a text sizes itself from its resize mode).
fn line_axes(n: &Node, at: Place) -> Option<(Sizing, Sizing)> {
    matches!(at, Place::Line { .. } | Place::Cell { .. }).then(|| axes(n, at))
}

/// The tracks a grid frame is written with: how many of each, and what had to be cut or rounded.
struct GridTracks {
    columns: usize,
    rows: usize,
    cut: bool,
}

/// Most tracks written per axis.
const MAX_WRITTEN_TRACKS: usize = 64;

impl GridTracks {
    fn new(l: &AutoLayout, rows: usize) -> Self {
        let (columns, rows) = ((l.grid_columns as usize).max(1), rows.max(1));
        GridTracks {
            columns: columns.min(MAX_WRITTEN_TRACKS),
            rows: rows.min(MAX_WRITTEN_TRACKS),
            cut: columns > MAX_WRITTEN_TRACKS || rows > MAX_WRITTEN_TRACKS,
        }
    }
}

/// A `ColumnDefinitions` / `RowDefinitions` string for `count` tracks: fixed ones in pixels, hugging
/// ones `Auto`, filling ones as stars. Uno ignores fractional stars, so the shares of an axis are
/// scaled by the smallest factor up to 100 that makes them whole; the flag says they could not be
/// and were rounded. A track missing from `specs` fills one share.
fn track_string(specs: &[figcraft_doc::GridTrack], count: usize) -> (String, bool) {
    let spec = |i: usize| specs.get(i).copied().unwrap_or_default();
    let share = |t: figcraft_doc::GridTrack| if t.value.is_finite() { t.value.clamp(0.0, 1e6) } else { 0.0 };
    let shares: Vec<f64> = (0..count).map(&spec).filter(|t| t.sizing == Sizing::Fill).map(share).collect();
    let whole = |k: f64| shares.iter().all(|f| (f * k - (f * k).round()).abs() < 1e-6);
    let factor = (1..=100).map(f64::from).find(|k| whole(*k));
    let k = factor.unwrap_or(1.0);
    let out: Vec<String> = (0..count)
        .map(|i| {
            let t = spec(i);
            match t.sizing {
                Sizing::Fixed => num(share(t)),
                Sizing::Hug => "Auto".to_string(),
                Sizing::Fill => format!("{}*", num((share(t) * k).round().max(if factor.is_some() { 0.0 } else { 1.0 }))),
            }
        })
        .collect();
    (out.join(","), factor.is_none())
}

/// The calls a `Grid` takes for its tracks, spacing and padding. In grid mode FigCraft's `gap` is
/// the space between columns and `cross_gap` between rows (`layout_grid` reads them as `gx`, `gy`),
/// and the main and cross alignment are the children's default alignment in their cell.
fn grid_calls(e: &mut Element, l: &AutoLayout, t: &GridTracks, pad: &Padding) {
    let (columns, rounded_c) = track_string(&l.column_tracks, t.columns);
    let (rows, rounded_r) = track_string(&l.row_tracks, t.rows);
    e.call(format!(".ColumnDefinitions({})", cs_literal(&columns)));
    e.call(format!(".RowDefinitions({})", cs_literal(&rows)));
    if l.gap > 0.0 {
        e.call(format!(".ColumnSpacing({})", num(l.gap)));
    }
    if l.cross_gap > 0.0 {
        e.call(format!(".RowSpacing({})", num(l.cross_gap)));
    }
    padding_call(e, pad);
    if rounded_c || rounded_r {
        e.note("fractional grid track sizes (rounded to whole stars)");
    }
    if t.cut {
        e.note(&format!("more than {MAX_WRITTEN_TRACKS} grid tracks (only {MAX_WRITTEN_TRACKS} per axis are written)"));
    }
    if l.reverse_z {
        e.note("first child on top (a grid paints its children in order)");
    }
}

/// The padding of a layout as it is written: the numbers (top, right, bottom, left), what is written
/// for each (a literal or an expression of theme keys) and the notes for sides bound to a number
/// that differs by mode.
struct Padding {
    v: [f64; 4],
    x: [String; 4],
    notes: Vec<String>,
}

/// `Padding` from top, right, bottom, left: one expression when all four are the same, nothing when
/// zero.
fn padding_call(e: &mut Element, pad: &Padding) {
    if pad.v.iter().any(|p| *p != 0.0) {
        e.calls.extend(pad.notes.iter().cloned());
        let [t, r, b, lf] = &pad.x;
        if t == r && r == b && b == lf {
            e.call(format!(".Padding({t})"));
        } else {
            e.call(format!(".Padding({lf}, {t}, {r}, {b})"));
        }
    }
}

/// What an explicit line height asks of a text.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Leading {
    /// An automatic line height, or one so close to the font's own that there is nothing to move.
    None,
    /// The text moves down by the half-leading (pixels).
    Shift(f64),
    /// The line height is below the font's natural height: block line stacking draws it as written.
    Tight,
    /// The font family is not installed where the code is written, so its metrics are unknown.
    NoFont,
}

/// The half-leading of a text style: `h = (L - (ascent + descent) / upem * size) / 2` for the
/// explicit line height `L`, from the face FigCraft itself draws with. The number depends on the
/// fonts installed where `inspect.code` runs. `find_face` falls back to the default face, so
/// `has_family` tells whether the family is really here.
fn leading(s: &TextStyle) -> Leading {
    let size = s.font_size;
    if !size.is_finite() || size <= 0.0 {
        return Leading::None;
    }
    let l = match s.line_height {
        LineHeight::Pixels(v) if v > 0.0 && v.is_finite() => v,
        LineHeight::Percent(p) if p > 0.0 && p.is_finite() => p / 100.0 * size,
        _ => return Leading::None,
    };
    if !figcraft_text::has_family(&s.font_family) {
        return Leading::NoFont;
    }
    let Some(face) = figcraft_text::find_face(&s.font_family, &s.font_style) else { return Leading::NoFont };
    if face.upem <= 0.0 || !face.upem.is_finite() {
        return Leading::NoFont;
    }
    let h = (l - (face.ascent + face.descent) / face.upem * size) / 2.0;
    if !h.is_finite() || h.abs() < 0.5 {
        Leading::None
    } else if h < 0.0 {
        // Uno's default stacking never draws a line closer than the font's natural height;
        // `BlockLineHeight` does (measured), so the lines keep `LineHeight` as written.
        Leading::Tight
    } else {
        Leading::Shift(h)
    }
}

/// The calls (or note) a [`Leading`] needs. A tight line height needs no shift, only the stacking
/// strategy (the `LineHeight` call itself comes with the text style). `flow`: the text sits in a panel, where the shift is a
/// top padding with a negative bottom margin that gives the room back (the box keeps its height
/// and the last line is not cut); an existing margin (an independent child's offsets) is merged.
fn leading_calls(e: &mut Element, leading: Leading, flow: bool) {
    match leading {
        Leading::None => {}
        Leading::Tight => e.call(".LineStackingStrategy(LineStackingStrategy.BlockLineHeight)"),
        Leading::NoFont => e.note("line height shift (the font is not installed here, so its metrics are unknown)"),
        Leading::Shift(h) if flow => {
            e.call(format!(".Padding(0, {}, 0, 0)", num(h)));
            match e.calls.iter().position(|c| c.starts_with(".Margin(") && c.ends_with(", 0, 0)")) {
                Some(i) => {
                    if let Some(c) = e.calls.get_mut(i) {
                        let head = c.trim_end_matches(", 0, 0)").to_string();
                        *c = format!("{head}, 0, {})", num(-h));
                    }
                }
                None => e.call(format!(".Margin(0, 0, 0, {})", num(-h))),
            }
        }
        Leading::Shift(_) => {}
    }
}

/// Most elements (moves, lines, curves, closes) of an outline written as path data.
const MAX_PATH_ELEMENTS: usize = 5_000;

/// An outline as the path mini-language of `Path.Data`: a fill rule (`F1` non-zero, `F0` even-odd)
/// then `M x y`, `L x y`, `Q cx cy x y`, `C c1x c1y c2x c2y x y` and `Z`, numbers through [`num`].
/// `None` for an empty outline, one with a coordinate that is not finite, one past
/// [`MAX_PATH_ELEMENTS`], or one whose text is longer than [`MAX_LITERAL`] (which [`cs_literal`]
/// would cut, leaving broken geometry): the layer is then exported as an image.
pub(crate) fn path_data(path: &figcraft_geom::BezPath, rule: figcraft_render::FillRule) -> Option<String> {
    use figcraft_geom::kurbo::PathEl;
    let els = path.elements();
    if els.is_empty() || els.len() > MAX_PATH_ELEMENTS {
        return None;
    }
    let pt = |p: figcraft_geom::Point| (p.x.is_finite() && p.y.is_finite()).then(|| format!("{} {}", num(p.x), num(p.y)));
    let mut out = String::from(if rule == figcraft_render::FillRule::EvenOdd { "F0" } else { "F1" });
    for el in els {
        let part = match *el {
            PathEl::MoveTo(p) => format!("M {}", pt(p)?),
            PathEl::LineTo(p) => format!("L {}", pt(p)?),
            PathEl::QuadTo(c, p) => format!("Q {} {}", pt(c)?, pt(p)?),
            PathEl::CurveTo(c1, c2, p) => format!("C {} {} {}", pt(c1)?, pt(c2)?, pt(p)?),
            PathEl::ClosePath => "Z".to_string(),
        };
        out.push(' ');
        out.push_str(&part);
        if out.len() > MAX_LITERAL {
            return None;
        }
    }
    Some(out)
}

/// The calls an `AutoLayout` takes for its orientation, gap, padding (`pad` is top, right,
/// bottom, left as written) and alignment.
fn layout_calls(e: &mut Element, l: &AutoLayout, pad: &Padding) {
    e.call(format!(".Orientation(Orientation.{})", if l.mode == LayoutMode::Vertical { "Vertical" } else { "Horizontal" }));
    // The space distributions make the gaps themselves.
    if l.gap != 0.0 && !l.main_align.is_auto_gap() {
        e.call(format!(".Spacing({})", num(l.gap)));
    }
    padding_call(e, pad);
    if l.wrap {
        e.note("wrap (FlexPanel needs Uno.Toolkit 10; one line written)");
    }
    match l.main_align {
        MainAlign::Min => {}
        MainAlign::Center => e.call(".PrimaryAxisAlignment(AutoLayoutAlignment.Center)"),
        MainAlign::Max => e.call(".PrimaryAxisAlignment(AutoLayoutAlignment.End)"),
        MainAlign::SpaceBetween => e.call(".Justify(AutoLayoutJustify.SpaceBetween)"),
        MainAlign::SpaceAround | MainAlign::SpaceEvenly => {
            e.call(".Justify(AutoLayoutJustify.SpaceBetween)");
            e.note("space around/evenly exported as space between");
        }
    }
    match l.cross_align {
        CrossAlign::Min => {}
        CrossAlign::Center => e.call(".CounterAxisAlignment(AutoLayoutAlignment.Center)"),
        CrossAlign::Max => e.call(".CounterAxisAlignment(AutoLayoutAlignment.End)"),
        CrossAlign::Baseline => e.note("baseline alignment (children are aligned to the start)"),
    }
}

/// The layer's width and height on the axes where it is fixed (a hugging axis takes its size
/// from the content, a filling one from the parent).
fn size(e: &mut Element, n: &Node, at: Place) {
    let (w, h) = axes(n, at);
    dims(e, n, w, h);
}

fn dims(e: &mut Element, n: &Node, w: Sizing, h: Sizing) {
    if w == Sizing::Fixed {
        e.call(format!(".Width({})", num(n.width)));
    }
    if h == Sizing::Fixed {
        e.call(format!(".Height({})", num(n.height)));
    }
}

/// What every layer shares: opacity, rotation, and the notes for what has no counterpart.
fn common(e: &mut Element, n: &Node) {
    if n.opacity < 1.0 {
        e.call(format!(".Opacity({})", num(f64::from(n.opacity))));
    }
    // Rotation turns counter-clockwise about the top-left corner (the offsets given); a WinUI
    // `RotateTransform` turns clockwise about the element's own origin.
    let rot = figcraft_geom::rotation_degrees(n.transform);
    if rot.abs() > 0.01 && rot.is_finite() {
        e.call(format!(".RenderTransform(new RotateTransform().Angle({}))", num(-rot)));
    }
    if !matches!(n.blend, BlendMode::Normal | BlendMode::PassThrough) {
        e.note(&format!("blend mode {}", n.blend.css()));
    }
    for fx in n.effects.iter().filter(|f| f.visible) {
        e.note(match fx.kind {
            EffectKind::DropShadow(_) => "drop shadow (needs Uno.Toolkit ShadowContainer)",
            EffectKind::InnerShadow(_) => "inner shadow (needs Uno.Toolkit ShadowContainer)",
            EffectKind::LayerBlur(_) => "layer blur",
            EffectKind::BackgroundBlur(_) => "background blur",
            EffectKind::Noise(_) => "noise",
            EffectKind::Texture(_) => "texture",
            EffectKind::Glass(_) => "glass",
        });
    }
    if n.is_mask {
        e.note("mask");
    }
}

/// `FontWeights.SemiBold` for a weight in hundreds (the nearest).
fn cs_weight(w: u16) -> &'static str {
    match w {
        0..=150 => "Thin",
        151..=250 => "ExtraLight",
        251..=350 => "Light",
        351..=450 => "Normal",
        451..=550 => "Medium",
        551..=650 => "SemiBold",
        651..=750 => "Bold",
        751..=850 => "ExtraBold",
        851..=950 => "Black",
        _ => "ExtraBlack",
    }
}

/// The colour of the first visible solid or gradient paint (a gradient's first stop).
fn paints_color(paints: &[figcraft_color::Paint]) -> Option<Color> {
    paints.iter().filter(|p| p.visible).find_map(|p| match &p.kind {
        PaintKind::Solid { color } => Some(color.with_alpha(color.a * p.opacity)),
        PaintKind::Gradient(g) => g.sorted_stops().first().map(|s| s.color),
        PaintKind::Image(_) | PaintKind::Pattern(_) => None,
    })
}

/// `characters` as a string expression in `case`: the case is applied when the code runs, so the
/// string keeps the original text (and the app can translate it).
fn text_expr(characters: &str, case: TextCase) -> String {
    let lit = cs_literal(characters);
    match case {
        TextCase::Original | TextCase::SmallCaps => lit,
        TextCase::Upper => format!("{lit}.ToUpperInvariant()"),
        TextCase::Lower => format!("{lit}.ToLowerInvariant()"),
        TextCase::Title => format!("System.Globalization.CultureInfo.CurrentCulture.TextInfo.ToTitleCase({lit})"),
    }
}

/// The calls a `TextBlock` or `Run` takes for the parts of `s` that differ from `base` (all of
/// them without a base). `fill` is the colour the text is drawn in.
fn style_calls(e: &mut Element, s: &TextStyle, fill: Option<Color>, base: Option<(&TextStyle, Option<Color>)>) {
    if !s.font_family.is_empty() && base.is_none_or(|(b, _)| b.font_family != s.font_family) {
        e.call(format!(".FontFamily({})", cs_literal(&s.font_family)));
    }
    if base.is_none_or(|(b, _)| b.font_size != s.font_size) {
        e.call(format!(".FontSize({})", num(s.font_size)));
    }
    if (base.is_none() && s.weight() != 400) || base.is_some_and(|(b, _)| b.weight() != s.weight()) {
        e.call(format!(".FontWeight(FontWeights.{})", cs_weight(s.weight())));
    }
    if (base.is_none() && s.italic()) || base.is_some_and(|(b, _)| b.italic() != s.italic()) {
        e.call(format!(".FontStyle(FontStyle.{})", if s.italic() { "Italic" } else { "Normal" }));
    }
    if let Some(c) = fill
        && base.is_none_or(|(_, f)| f != fill)
    {
        e.call(format!(".Foreground({})", cs_color(c)));
    }
    if base.is_none() {
        match s.line_height {
            LineHeight::Pixels(v) if v > 0.0 && v.is_finite() => e.call(format!(".LineHeight({})", num(v))),
            LineHeight::Percent(p) if p > 0.0 && p.is_finite() && s.font_size > 0.0 => {
                e.call(format!(".LineHeight({})", num(p / 100.0 * s.font_size)))
            }
            _ => {}
        }
    }
    // `CharacterSpacing` is in thousandths of an em.
    let spacing = |x: &TextStyle| match x.letter_spacing {
        LetterSpacing::Pixels(v) if v.is_finite() && x.font_size > 0.0 => (v / x.font_size * 1000.0).round(),
        LetterSpacing::Percent(p) if p.is_finite() => (p * 10.0).round(),
        _ => 0.0,
    };
    if base.is_none_or(|(b, _)| spacing(b) != spacing(s)) && (base.is_some() || spacing(s) != 0.0) {
        e.call(format!(".CharacterSpacing({})", num(spacing(s))));
    }
    if base.is_none_or(|(b, _)| b.decoration != s.decoration) {
        match s.decoration {
            TextDecoration::None if base.is_some() => e.call(".TextDecorations(Windows.UI.Text.TextDecorations.None)"),
            TextDecoration::None => {}
            TextDecoration::Underline => e.call(".TextDecorations(Windows.UI.Text.TextDecorations.Underline)"),
            TextDecoration::Strikethrough => e.call(".TextDecorations(Windows.UI.Text.TextDecorations.Strikethrough)"),
        }
    }
}

/// A `TextBlock` for a text layer. `with_height` sets the box's height when the text has a fixed
/// box (a text in a `Grid` of that height leaves it to the grid).
fn text_block(n: &Node, t: &TextData, with_height: bool, axes: Option<(Sizing, Sizing)>) -> Element {
    let mut e = Element::new("new TextBlock()");
    let s = &t.style;
    let fill = first_fill(n);
    // Text in one style is a `Text`; style runs make `Inlines` of `Run`s.
    let runs: Vec<_> = t.runs.iter().filter(|r| r.start < r.end).collect();
    let chars: Vec<char> = t.characters.chars().take(MAX_LITERAL * 10).collect();
    if runs.is_empty() || runs.len() > MAX_RUNS {
        e.call(format!(".Text({})", text_expr(&t.characters, s.case)));
        if !runs.is_empty() {
            e.note("style runs (too many)");
        }
    } else {
        let mut pieces: Vec<String> = Vec::new();
        let mut at = 0;
        let mut run = |from: usize, to: usize, style: &TextStyle, fills: Option<Color>, plain: bool| {
            let part: String = chars.get(from..to.min(chars.len())).unwrap_or_default().iter().collect();
            if part.is_empty() {
                return;
            }
            let mut r = Element::new("new Run()");
            r.call(format!(".Text({})", text_expr(&part, style.case)));
            if !plain {
                style_calls(&mut r, style, fills, Some((s, fill)));
            }
            pieces.push(r.expr(1));
        };
        for r in &runs {
            let (start, end) = (r.start.max(at), r.end.min(chars.len()));
            if start >= end {
                continue;
            }
            run(at, start, s, fill, true);
            let run_fill = r.style.fills.as_deref().and_then(paints_color).or(fill);
            run(start, end, &r.style, run_fill, false);
            at = end;
        }
        run(at, chars.len(), s, fill, true);
        e.call(format!(".Inlines(\n{})", pieces.join(",\n")));
    }
    style_calls(&mut e, s, fill, None);
    match t.align_h {
        TextAlignH::Left => {}
        TextAlignH::Center => e.call(".TextAlignment(TextAlignment.Center)"),
        TextAlignH::Right => e.call(".TextAlignment(TextAlignment.Right)"),
        TextAlignH::Justified => e.call(".TextAlignment(TextAlignment.Justify)"),
    }
    // In a flow the text takes its width from the sizing: hugging is one line, filling wraps at
    // the parent's width, fixed is the box's width.
    let one_line = t.auto_resize == TextAutoResize::WidthAndHeight;
    // Outside a flow the resize mode says it.
    let (width, tall) = axes.unwrap_or((if one_line { Sizing::Hug } else { Sizing::Fixed }, Sizing::Fixed));
    match width {
        Sizing::Hug => e.call(".TextWrapping(TextWrapping.NoWrap)"),
        Sizing::Fill => e.call(".TextWrapping(TextWrapping.Wrap)"),
        Sizing::Fixed => {
            e.call(format!(".Width({})", num(n.width)));
            e.call(format!(".TextWrapping(TextWrapping.{})", if one_line { "NoWrap" } else { "Wrap" }));
        }
    }
    if tall == Sizing::Fixed && with_height && matches!(t.auto_resize, TextAutoResize::None | TextAutoResize::Truncate) {
        e.call(format!(".Height({})", num(n.height)));
    }
    if t.auto_resize == TextAutoResize::Truncate || (t.max_lines > 0 && t.auto_resize != TextAutoResize::WidthAndHeight) {
        e.call(".TextTrimming(TextTrimming.CharacterEllipsis)");
        if t.max_lines > 0 {
            e.call(format!(".MaxLines({})", t.max_lines));
        }
    }
    if s.case == TextCase::SmallCaps {
        e.note("small caps");
    }
    e
}
