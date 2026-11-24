//! Word documents laid out the way the document itself asks, without Word.
//!
//! A .docx is a ZIP of XML parts. This module reads the parts that decide what
//! the page looks like — `word/document.xml`, `word/styles.xml`,
//! `word/numbering.xml`, the relationship table and the pictures in
//! `word/media` — and lays the text out on a page of the chosen size: sizes,
//! bold and italic, underline, colour, alignment, indents, spacing before and
//! after a paragraph, line spacing, headings, numbered and bulleted lists,
//! tables with borders and shading, inline pictures and page breaks.
//!
//! What it is not: Word's own layout engine. Fonts the document asks for and
//! this machine does not have are replaced by Arial, Times New Roman or
//! Courier; footnotes, headers, footers and floating pictures are not drawn.
//! Those limits are reported in `DocInfo` and shown in the window.

use crate::print::{self, Page};
use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

// ---------- a very small XML reader ----------

#[derive(Debug, Clone, Default)]
struct El {
    name: String,
    attrs: Vec<(String, String)>,
    kids: Vec<Node>,
}

#[derive(Debug, Clone)]
enum Node {
    El(El),
    Text(String),
}

fn parse_tag(tag: &str) -> (String, Vec<(String, String)>) {
    let mut chars = tag.char_indices();
    let mut name_end = tag.len();
    for (i, c) in chars.by_ref() {
        if c.is_whitespace() {
            name_end = i;
            break;
        }
    }
    let name = tag[..name_end].to_string();
    let mut attrs = Vec::new();
    let rest = &tag[name_end..];
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] as char).is_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !(bytes[i] as char).is_whitespace() {
            i += 1;
        }
        if key_start == i {
            i += 1;
            continue;
        }
        let key = rest[key_start..i].to_string();
        while i < bytes.len() && (bytes[i] as char).is_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            attrs.push((key, String::new()));
            continue;
        }
        i += 1;
        while i < bytes.len() && (bytes[i] as char).is_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote == b'"' || quote == b'\'' {
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            attrs.push((key, decode_entities(&rest[val_start..i.min(rest.len())])));
            i += 1;
        } else {
            let val_start = i;
            while i < bytes.len() && !(bytes[i] as char).is_whitespace() {
                i += 1;
            }
            attrs.push((key, decode_entities(&rest[val_start..i])));
        }
    }
    (name, attrs)
}

/// Build a tree from XML text. Comments, processing instructions and CDATA are
/// handled; anything malformed simply stops the walk instead of panicking.
fn parse_xml(xml: &str) -> Option<El> {
    let bytes = xml.as_bytes();
    let mut i = 0usize;
    let mut stack: Vec<El> = Vec::new();
    let mut root: Option<El> = None;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            let end = xml[i..].find('<').map(|v| i + v).unwrap_or(bytes.len());
            let raw = &xml[i..end];
            if let Some(top) = stack.last_mut() {
                top.kids.push(Node::Text(decode_entities(raw)));
            }
            i = end;
            continue;
        }
        if xml[i..].starts_with("<?") {
            i = xml[i..].find("?>").map(|v| i + v + 2).unwrap_or(bytes.len());
            continue;
        }
        if xml[i..].starts_with("<!--") {
            i = xml[i..].find("-->").map(|v| i + v + 3).unwrap_or(bytes.len());
            continue;
        }
        if xml[i..].starts_with("<![CDATA[") {
            let end = xml[i..].find("]]>").map(|v| i + v).unwrap_or(bytes.len());
            if let Some(top) = stack.last_mut() {
                top.kids.push(Node::Text(xml[i + 9..end].to_string()));
            }
            i = (end + 3).min(bytes.len());
            continue;
        }
        let Some(close) = xml[i..].find('>').map(|v| i + v) else {
            break;
        };
        let tag = &xml[i + 1..close];
        i = close + 1;
        if tag.starts_with('/') {
            if let Some(done) = stack.pop() {
                match stack.last_mut() {
                    Some(top) => top.kids.push(Node::El(done)),
                    None => {
                        if root.is_none() {
                            root = Some(done);
                        }
                    }
                }
            }
            continue;
        }
        let self_closing = tag.ends_with('/');
        let inner = tag.trim_end_matches('/');
        let (name, attrs) = parse_tag(inner);
        let el = El {
            name,
            attrs,
            kids: Vec::new(),
        };
        if self_closing {
            match stack.last_mut() {
                Some(top) => top.kids.push(Node::El(el)),
                None => {
                    if root.is_none() {
                        root = Some(el);
                    }
                }
            }
        } else {
            stack.push(el);
        }
    }
    while let Some(done) = stack.pop() {
        match stack.last_mut() {
            Some(top) => top.kids.push(Node::El(done)),
            None => {
                if root.is_none() {
                    root = Some(done);
                }
            }
        }
    }
    root
}

impl El {
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn val(&self) -> Option<&str> {
        self.attr("w:val").or_else(|| self.attr("val"))
    }

    fn child(&self, name: &str) -> Option<&El> {
        self.kids.iter().find_map(|n| match n {
            Node::El(e) if e.name == name => Some(e),
            _ => None,
        })
    }

    fn els(&self) -> impl Iterator<Item = &El> {
        self.kids.iter().filter_map(|n| match n {
            Node::El(e) => Some(e),
            _ => None,
        })
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for node in &self.kids {
            match node {
                Node::Text(t) => out.push_str(t),
                Node::El(e) => out.push_str(&e.text()),
            }
        }
        out
    }

    fn find(&self, name: &str) -> Option<&El> {
        for e in self.els() {
            if e.name == name {
                return Some(e);
            }
            if let Some(found) = e.find(name) {
                return Some(found);
            }
        }
        None
    }
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => {
                if let Some(hex) = entity.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        match decoded {
            Some(c) => out.push(c),
            None => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

// ---------- document model ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Align {
    Left,
    Center,
    Right,
    Both,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Family {
    Sans,
    Serif,
    Mono,
}

#[derive(Clone, Default, Debug)]
struct RunFmt {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    /// Points.
    size: Option<f32>,
    /// Grey level of the ink, 0 = black.
    ink: Option<u8>,
    family: Option<Family>,
    /// 1 = superscript, -1 = subscript.
    shift: Option<i8>,
}

impl RunFmt {
    fn over(&self, other: &RunFmt) -> RunFmt {
        RunFmt {
            bold: other.bold.or(self.bold),
            italic: other.italic.or(self.italic),
            underline: other.underline.or(self.underline),
            strike: other.strike.or(self.strike),
            size: other.size.or(self.size),
            ink: other.ink.or(self.ink),
            family: other.family.or(self.family),
            shift: other.shift.or(self.shift),
        }
    }
}

#[derive(Clone, Default, Debug)]
struct ParaFmt {
    align: Option<Align>,
    /// Points.
    left: Option<f32>,
    right: Option<f32>,
    first: Option<f32>,
    /// Points, may be negative for a hanging indent.
    before: Option<f32>,
    after: Option<f32>,
    /// Multiple of a single line.
    line: Option<f32>,
    style: Option<String>,
    num: Option<(u32, u8)>,
    page_break: Option<bool>,
    keep_next: Option<bool>,
}

impl ParaFmt {
    fn over(&self, other: &ParaFmt) -> ParaFmt {
        ParaFmt {
            align: other.align.or(self.align),
            left: other.left.or(self.left),
            right: other.right.or(self.right),
            first: other.first.or(self.first),
            before: other.before.or(self.before),
            after: other.after.or(self.after),
            line: other.line.or(self.line),
            style: other.style.clone().or_else(|| self.style.clone()),
            num: other.num.or(self.num),
            page_break: other.page_break.or(self.page_break),
            keep_next: other.keep_next.or(self.keep_next),
        }
    }
}

#[derive(Clone, Debug)]
struct ImageRef {
    /// Name inside the package, for example `word/media/image1.png`.
    part: String,
    width_pt: f32,
    height_pt: f32,
}

#[derive(Clone, Debug)]
enum RunKind {
    Text(String),
    Break,
    Tab,
    Image(ImageRef),
}

#[derive(Clone, Debug)]
struct Run {
    fmt: RunFmt,
    kind: RunKind,
}

#[derive(Clone, Debug)]
struct Paragraph {
    fmt: ParaFmt,
    /// Run properties of the paragraph mark, which Word applies to the text.
    mark: RunFmt,
    runs: Vec<Run>,
}

#[derive(Clone, Debug, Default)]
struct Cell {
    blocks: Vec<Block>,
    span: u8,
    shading: Option<u8>,
}

#[derive(Clone, Debug, Default)]
struct Row {
    cells: Vec<Cell>,
    header: bool,
    min_height: f32,
}

#[derive(Clone, Debug, Default)]
struct Table {
    rows: Vec<Row>,
    /// Column widths in points; empty means equal columns.
    widths: Vec<f32>,
    bordered: bool,
    centered: bool,
}

#[derive(Clone, Debug)]
enum Block {
    Para(Paragraph),
    Table(Table),
}

#[derive(Clone, Copy, Debug)]
struct Margins {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

impl Default for Margins {
    fn default() -> Self {
        // Word's Russian-locale default: 2 cm on every side.
        let two_cm = 1134.0 / 20.0;
        Margins {
            left: two_cm,
            right: two_cm,
            top: two_cm,
            bottom: two_cm,
        }
    }
}

// ---------- styles ----------

#[derive(Clone, Default, Debug)]
struct StyleDef {
    based: Option<String>,
    run: RunFmt,
    para: ParaFmt,
}

#[derive(Default)]
struct Styles {
    defs: HashMap<String, StyleDef>,
    doc_run: RunFmt,
    doc_para: ParaFmt,
}

impl Styles {
    fn chain(&self, id: &str, out: &mut Vec<StyleDef>) {
        let Some(def) = self.defs.get(id) else { return };
        if out.len() > 12 {
            return;
        }
        if let Some(base) = &def.based {
            self.chain(base, out);
        }
        out.push(def.clone());
    }

    fn run_for(&self, style: Option<&str>, direct: &RunFmt) -> RunFmt {
        let mut fmt = self.doc_run.clone();
        if let Some(id) = style {
            let mut chain = Vec::new();
            self.chain(id, &mut chain);
            for def in chain {
                fmt = fmt.over(&def.run);
            }
        }
        fmt.over(direct)
    }

    fn para_for(&self, style: Option<&str>, direct: &ParaFmt) -> ParaFmt {
        let mut fmt = self.doc_para.clone();
        if let Some(id) = style {
            let mut chain = Vec::new();
            self.chain(id, &mut chain);
            for def in chain {
                fmt = fmt.over(&def.para);
            }
        }
        fmt.over(direct)
    }
}

fn twips_pt(v: f32) -> f32 {
    v / 20.0
}

fn on_off(el: &El) -> bool {
    match el.val() {
        None => true,
        Some(v) => !(v == "0" || v.eq_ignore_ascii_case("false") || v == "none"),
    }
}

fn family_of(name: &str) -> Family {
    let n = name.to_ascii_lowercase();
    if n.contains("times") || n.contains("cambria") || n.contains("georgia") || n.contains("garamond")
        || n.contains("minion") || n.contains("constantia")
    {
        Family::Serif
    } else if n.contains("courier") || n.contains("consolas") || n.contains("mono") {
        Family::Mono
    } else {
        Family::Sans
    }
}

fn grey_of(hex: &str) -> Option<u8> {
    let hex = hex.trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()? as u32;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()? as u32;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()? as u32;
    Some(((r * 30 + g * 59 + b * 11) / 100).min(255) as u8)
}

fn parse_run_fmt(rpr: &El) -> RunFmt {
    let mut f = RunFmt::default();
    for e in rpr.els() {
        match e.name.as_str() {
            "w:b" => f.bold = Some(on_off(e)),
            "w:i" => f.italic = Some(on_off(e)),
            "w:u" => f.underline = Some(on_off(e)),
            "w:strike" | "w:dstrike" => f.strike = Some(on_off(e)),
            "w:sz" => {
                if let Some(v) = e.val().and_then(|v| v.parse::<f32>().ok()) {
                    f.size = Some(v / 2.0);
                }
            }
            "w:color" => {
                if let Some(v) = e.val() {
                    if !v.eq_ignore_ascii_case("auto") {
                        f.ink = grey_of(v);
                    }
                }
            }
            "w:rFonts" => {
                if let Some(name) = e
                    .attr("w:ascii")
                    .or_else(|| e.attr("w:hAnsi"))
                    .or_else(|| e.attr("w:cs"))
                {
                    f.family = Some(family_of(name));
                }
            }
            "w:vertAlign" => match e.val() {
                Some("superscript") => f.shift = Some(1),
                Some("subscript") => f.shift = Some(-1),
                _ => {}
            },
            _ => {}
        }
    }
    f
}

fn parse_para_fmt(ppr: &El) -> ParaFmt {
    let mut f = ParaFmt::default();
    for e in ppr.els() {
        match e.name.as_str() {
            "w:jc" => {
                f.align = Some(match e.val().unwrap_or("left") {
                    "center" => Align::Center,
                    "right" | "end" => Align::Right,
                    "both" | "distribute" | "thaiDistribute" => Align::Both,
                    _ => Align::Left,
                })
            }
            "w:ind" => {
                if let Some(v) = e.attr("w:left").or_else(|| e.attr("w:start")) {
                    if let Ok(v) = v.parse::<f32>() {
                        f.left = Some(twips_pt(v));
                    }
                }
                if let Some(v) = e.attr("w:right").or_else(|| e.attr("w:end")) {
                    if let Ok(v) = v.parse::<f32>() {
                        f.right = Some(twips_pt(v));
                    }
                }
                if let Some(v) = e.attr("w:firstLine") {
                    if let Ok(v) = v.parse::<f32>() {
                        f.first = Some(twips_pt(v));
                    }
                }
                if let Some(v) = e.attr("w:hanging") {
                    if let Ok(v) = v.parse::<f32>() {
                        f.first = Some(-twips_pt(v));
                    }
                }
            }
            "w:spacing" => {
                if let Some(v) = e.attr("w:before") {
                    if let Ok(v) = v.parse::<f32>() {
                        f.before = Some(twips_pt(v));
                    }
                }
                if let Some(v) = e.attr("w:after") {
                    if let Ok(v) = v.parse::<f32>() {
                        f.after = Some(twips_pt(v));
                    }
                }
                if let Some(v) = e.attr("w:line") {
                    if let Ok(v) = v.parse::<f32>() {
                        let rule = e.attr("w:lineRule").unwrap_or("auto");
                        f.line = Some(if rule == "auto" { v / 240.0 } else { 0.0 });
                    }
                }
            }
            "w:pStyle" => f.style = e.val().map(|v| v.to_string()),
            "w:pageBreakBefore" => f.page_break = Some(on_off(e)),
            "w:keepNext" => f.keep_next = Some(on_off(e)),
            "w:numPr" => {
                let ilvl = ppr
                    .child("w:numPr")
                    .and_then(|n| n.child("w:ilvl"))
                    .and_then(|e| e.val())
                    .and_then(|v| v.parse::<u8>().ok())
                    .unwrap_or(0);
                let num = ppr
                    .child("w:numPr")
                    .and_then(|n| n.child("w:numId"))
                    .and_then(|e| e.val())
                    .and_then(|v| v.parse::<u32>().ok());
                if let Some(num) = num {
                    f.num = Some((num, ilvl));
                }
            }
            _ => {}
        }
    }
    f
}

fn parse_styles(xml: &str) -> Styles {
    let mut styles = Styles::default();
    let Some(root) = parse_xml(xml) else {
        return styles;
    };
    if let Some(defaults) = root.find("w:docDefaults") {
        if let Some(rpr) = defaults.find("w:rPrDefault").and_then(|d| d.child("w:rPr")) {
            styles.doc_run = parse_run_fmt(rpr);
        }
        if let Some(ppr) = defaults.find("w:pPrDefault").and_then(|d| d.child("w:pPr")) {
            styles.doc_para = parse_para_fmt(ppr);
        }
    }
    for e in root.els() {
        if e.name != "w:style" {
            continue;
        }
        let Some(id) = e.attr("w:styleId") else { continue };
        let based = e.child("w:basedOn").and_then(|b| b.val()).map(|v| v.to_string());
        let run = e.child("w:rPr").map(parse_run_fmt).unwrap_or_default();
        let para = e.child("w:pPr").map(parse_para_fmt).unwrap_or_default();
        styles.defs.insert(
            id.to_string(),
            StyleDef {
                based,
                run,
                para,
            },
        );
    }
    styles
}

// ---------- numbering ----------

#[derive(Clone, Debug)]
struct LevelDef {
    format: String,
    text: String,
    start: u32,
    left: f32,
    hanging: f32,
}

#[derive(Default)]
struct Numbering {
    /// numId → abstractNumId
    nums: HashMap<u32, u32>,
    levels: HashMap<(u32, u8), LevelDef>,
}

fn parse_numbering(xml: &str) -> Numbering {
    let mut out = Numbering::default();
    let Some(root) = parse_xml(xml) else {
        return out;
    };
    for e in root.els() {
        match e.name.as_str() {
            "w:abstractNum" => {
                let Some(id) = e.attr("w:abstractNumId").and_then(|v| v.parse::<u32>().ok()) else {
                    continue;
                };
                for lvl in e.els().filter(|l| l.name == "w:lvl") {
                    let Some(ilvl) = lvl.attr("w:ilvl").and_then(|v| v.parse::<u8>().ok()) else {
                        continue;
                    };
                    let format = lvl
                        .child("w:numFmt")
                        .and_then(|f| f.val())
                        .unwrap_or("decimal")
                        .to_string();
                    let text = lvl
                        .child("w:lvlText")
                        .and_then(|t| t.val())
                        .unwrap_or("")
                        .to_string();
                    let start = lvl
                        .child("w:start")
                        .and_then(|s| s.val())
                        .and_then(|v| v.parse::<u32>().ok())
                        .unwrap_or(1);
                    let ind = lvl.child("w:pPr").and_then(|p| p.child("w:ind"));
                    let left = ind
                        .and_then(|i| i.attr("w:left").or_else(|| i.attr("w:start")))
                        .and_then(|v| v.parse::<f32>().ok())
                        .map(twips_pt)
                        .unwrap_or(18.0 * (ilvl as f32 + 1.0));
                    let hanging = ind
                        .and_then(|i| i.attr("w:hanging"))
                        .and_then(|v| v.parse::<f32>().ok())
                        .map(twips_pt)
                        .unwrap_or(18.0);
                    out.levels.insert(
                        (id, ilvl),
                        LevelDef {
                            format,
                            text,
                            start,
                            left,
                            hanging,
                        },
                    );
                }
            }
            "w:num" => {
                let num = e.attr("w:numId").and_then(|v| v.parse::<u32>().ok());
                let abs = e
                    .child("w:abstractNumId")
                    .and_then(|a| a.val())
                    .and_then(|v| v.parse::<u32>().ok());
                if let (Some(num), Some(abs)) = (num, abs) {
                    out.nums.insert(num, abs);
                }
            }
            _ => {}
        }
    }
    out
}

fn roman(mut n: u32) -> String {
    const TABLE: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for (value, sym) in TABLE {
        while n >= value {
            out.push_str(sym);
            n -= value;
        }
    }
    out
}

fn letter(mut n: u32, upper: bool) -> String {
    if n == 0 {
        return String::new();
    }
    n -= 1;
    let c = (b'a' + (n % 26) as u8) as char;
    if upper {
        c.to_ascii_uppercase().to_string()
    } else {
        c.to_string()
    }
}

// ---------- reading the package ----------

struct Package {
    parts: HashMap<String, Vec<u8>>,
}

impl Package {
    fn open(path: &Path) -> Result<Package, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("Документ не открылся: {e}"))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| format!("Это не документ Word (.docx): {e}"))?;
        let mut parts = HashMap::new();
        for i in 0..archive.len() {
            let Ok(mut entry) = archive.by_index(i) else {
                continue;
            };
            let name = entry.name().to_string();
            if !(name.ends_with(".xml") || name.ends_with(".rels") || name.starts_with("word/media/"))
            {
                continue;
            }
            let mut data = Vec::new();
            if entry.read_to_end(&mut data).is_ok() {
                parts.insert(name, data);
            }
        }
        Ok(Package { parts })
    }

    fn text(&self, name: &str) -> Option<String> {
        self.parts
            .get(name)
            .map(|b| String::from_utf8_lossy(b).to_string())
    }

    fn rels(&self, part: &str) -> HashMap<String, String> {
        let mut out = HashMap::new();
        let rels_name = match part.rsplit_once('/') {
            Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
            None => format!("_rels/{part}.rels"),
        };
        let Some(xml) = self.text(&rels_name) else {
            return out;
        };
        let Some(root) = parse_xml(&xml) else {
            return out;
        };
        for e in root.els() {
            if e.name != "Relationship" {
                continue;
            }
            let (Some(id), Some(target)) = (e.attr("Id"), e.attr("Target")) else {
                continue;
            };
            // Targets are relative to the part's folder.
            let dir = part.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let path = if target.starts_with('/') {
                target.trim_start_matches('/').to_string()
            } else if target.starts_with("..") {
                target.trim_start_matches("../").to_string()
            } else if dir.is_empty() {
                target.to_string()
            } else {
                format!("{dir}/{target}")
            };
            out.insert(id.to_string(), path);
        }
        out
    }
}

// ---------- fonts ----------

struct Faces {
    sets: [ [Option<FontVec>; 4]; 3 ],
    missing: Vec<String>,
}

impl Faces {
    fn load() -> Result<Faces, String> {
        let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let wanted = [
            ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"],
            ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"],
            ["cour.ttf", "courbd.ttf", "couri.ttf", "courbi.ttf"],
        ];
        let mut missing = Vec::new();
        let sets: [[Option<FontVec>; 4]; 3] = std::array::from_fn(|set| {
            std::array::from_fn(|i| {
                let path = format!("{dir}\\Fonts\\{}", wanted[set][i]);
                match std::fs::read(&path) {
                    Ok(bytes) => match FontVec::try_from_vec(bytes) {
                        Ok(f) => Some(f),
                        Err(_) => {
                            missing.push(wanted[set][i].to_string());
                            None
                        }
                    },
                    Err(_) => {
                        if i == 0 {
                            missing.push(wanted[set][i].to_string());
                        }
                        None
                    }
                }
            })
        });
        if sets.iter().all(|s| s[0].is_none()) {
            return Err("Не нашёлся ни один системный шрифт для набора страницы".into());
        }
        Ok(Faces { sets, missing })
    }

    fn face(&self, family: Family, bold: bool, italic: bool) -> &FontVec {
        let order = match family {
            Family::Sans => [0usize, 1, 2],
            Family::Serif => [1, 0, 2],
            Family::Mono => [2, 0, 1],
        };
        let idx = (bold as usize) | ((italic as usize) << 1);
        for set in order {
            if let Some(f) = &self.sets[set][idx] {
                return f;
            }
            if let Some(f) = &self.sets[set][0] {
                return f;
            }
        }
        &self.sets[0][0].as_ref().expect("at least one font")
    }
}

// ---------- layout ----------

#[derive(Clone, Debug)]
struct LineItem {
    x: f32,
    text: String,
    fmt: RunFmt,
    image: Option<ImageRef>,
}

#[derive(Clone, Debug, Default)]
struct LineData {
    items: Vec<LineItem>,
    width: f32,
    height: f32,
    ascent: f32,
}

/// What the caller learns about a document after it has been laid out.
#[derive(Clone, Debug, Default)]
pub struct DocInfo {
    pub pages: usize,
    pub tables: usize,
    pub images: usize,
    /// True when the document's own page size differs from the sheet used.
    pub resized: bool,
    /// Font families asked for by the document, for the report.
    pub families: Vec<&'static str>,
}

struct Sheet<'a> {
    dpi: f32,
    width: f32,
    height: f32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    page: Page,
    y: f32,
    dirty: bool,
    faces: &'a Faces,
    media: &'a HashMap<String, Vec<u8>>,
    sink: &'a mut dyn FnMut(&Page) -> Result<(), String>,
    pages: usize,
    images_drawn: usize,
}

impl Sheet<'_> {
    fn blank(&self) -> Page {
        Page {
            width: self.width.round().max(1.0) as u32,
            height: self.height.round().max(1.0) as u32,
            pixels: vec![255u8; (self.width.round() as usize).max(1) * (self.height.round() as usize).max(1)],
        }
    }

    fn flush(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        let blank = self.blank();
        let page = std::mem::replace(&mut self.page, blank);
        self.pages += 1;
        self.dirty = false;
        self.y = self.top;
        (self.sink)(&page)
    }

    fn ensure(&mut self, height: f32) -> Result<(), String> {
        if self.y + height > self.bottom && self.dirty {
            self.flush()?;
        }
        Ok(())
    }

    fn px(&self, points: f32) -> f32 {
        points * self.dpi / 72.0
    }

    fn set(&mut self, x: i32, y: i32, value: u8) {
        if x < 0 || y < 0 || x >= self.page.width as i32 || y >= self.page.height as i32 {
            return;
        }
        let idx = (y as u32 * self.page.width + x as u32) as usize;
        let old = self.page.pixels[idx] as i32;
        self.page.pixels[idx] = old.min(value as i32).max(0) as u8;
    }

    fn ink(&mut self, x: i32, y: i32, coverage: f32, ink: u8) {
        if coverage <= 0.0 {
            return;
        }
        if x < 0 || y < 0 || x >= self.page.width as i32 || y >= self.page.height as i32 {
            return;
        }
        let idx = (y as u32 * self.page.width + x as u32) as usize;
        let dark = (coverage * (255.0 - ink as f32)) as i32;
        let v = self.page.pixels[idx] as i32 - dark;
        self.page.pixels[idx] = v.max(0) as u8;
    }

    fn fill(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, grey: u8) {
        let xa = x0.max(0.0) as i32;
        let ya = y0.max(0.0) as i32;
        let xb = x1.min(self.page.width as f32) as i32;
        let yb = y1.min(self.page.height as f32) as i32;
        for y in ya..yb {
            for x in xa..xb {
                let idx = (y as u32 * self.page.width + x as u32) as usize;
                if self.page.pixels[idx] > grey {
                    self.page.pixels[idx] = grey;
                }
            }
        }
        self.dirty = true;
    }

    fn rule(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thick: f32) {
        let t = thick.max(1.0);
        if (y1 - y0).abs() < 0.5 {
            self.fill(x0, y0, x1, y0 + t, 0);
        } else {
            self.fill(x0, y0, x0 + t, y1, 0);
        }
    }

    fn draw_text(&mut self, x: f32, baseline: f32, text: &str, fmt: &RunFmt) {
        let size_pt = fmt.size.unwrap_or(11.0);
        let size_px = self.px(size_pt);
        if size_px < 1.0 {
            return;
        }
        let face = self.faces.face(
            fmt.family.unwrap_or(Family::Sans),
            fmt.bold.unwrap_or(false),
            fmt.italic.unwrap_or(false),
        );
        let scale = PxScale::from(size_px);
        let scaled = face.as_scaled(scale);
        let ink = fmt.ink.unwrap_or(0);
        let shift = match fmt.shift.unwrap_or(0) {
            1 => -size_px * 0.35,
            -1 => size_px * 0.18,
            _ => 0.0,
        };
        let mut pen = x;
        let base = baseline + shift;
        for ch in text.chars() {
            let gid = face.glyph_id(ch);
            if gid.0 != 0 {
                let glyph = gid.with_scale_and_position(scale, ab_glyph::point(pen, base));
                if let Some(outlined) = face.outline_glyph(glyph) {
                    let bounds = outlined.px_bounds();
                    outlined.draw(|gx, gy, coverage| {
                        self.ink(
                            bounds.min.x as i32 + gx as i32,
                            bounds.min.y as i32 + gy as i32,
                            coverage,
                            ink,
                        );
                    });
                }
            }
            pen += scaled.h_advance(gid);
        }
        let width = pen - x;
        if fmt.underline.unwrap_or(false) {
            let y = baseline + size_px * 0.12;
            let t = (size_px * 0.06).max(1.0);
            self.fill(x, y, x + width, y + t, ink);
        }
        if fmt.strike.unwrap_or(false) {
            let y = baseline - size_px * 0.28;
            let t = (size_px * 0.06).max(1.0);
            self.fill(x, y, x + width, y + t, ink);
        }
        self.dirty = true;
    }

    fn measure(&self, text: &str, fmt: &RunFmt) -> f32 {
        let size_px = self.px(fmt.size.unwrap_or(11.0));
        let face = self.faces.face(
            fmt.family.unwrap_or(Family::Sans),
            fmt.bold.unwrap_or(false),
            fmt.italic.unwrap_or(false),
        );
        let scaled = face.as_scaled(PxScale::from(size_px));
        text.chars()
            .map(|c| scaled.h_advance(face.glyph_id(c)))
            .sum()
    }

    fn line_metrics(&self, fmt: &RunFmt, mult: f32) -> (f32, f32) {
        let size_px = self.px(fmt.size.unwrap_or(11.0));
        let face = self.faces.face(
            fmt.family.unwrap_or(Family::Sans),
            fmt.bold.unwrap_or(false),
            fmt.italic.unwrap_or(false),
        );
        let scaled = face.as_scaled(PxScale::from(size_px));
        let ascent = scaled.ascent();
        let height = (ascent - scaled.descent()) * if mult > 0.0 { mult } else { 1.0 };
        (height, ascent)
    }

    /// Draw a picture inside the given box, keeping its proportions.
    fn draw_image(&mut self, img: &ImageRef, x: f32, y: f32, max_w: f32) -> Result<f32, String> {
        let Some(bytes) = self.media.get(&img.part) else {
            return Ok(0.0);
        };
        let Ok(decoded) = image::load_from_memory(bytes) else {
            return Ok(0.0);
        };
        let mut w = self.px(img.width_pt);
        let mut h = self.px(img.height_pt);
        if w <= 0.0 || h <= 0.0 {
            w = self.px(120.0);
            h = self.px(90.0);
        }
        if w > max_w && max_w > 0.0 {
            h *= max_w / w;
            w = max_w;
        }
        let tw = w.round().max(1.0) as u32;
        let th = h.round().max(1.0) as u32;
        let gray = decoded.to_luma8();
        let fitted = image::imageops::resize(&gray, tw, th, image::imageops::FilterType::Lanczos3);
        let src = fitted.as_raw();
        let x0 = x.round() as i32;
        let y0 = y.round() as i32;
        // Mid-tones (a photograph) are dithered; line art keeps a plain
        // threshold so thin strokes survive at 600 dots per inch.
        let mut mid = 0usize;
        let mut seen = 0usize;
        for yy in (0..th).step_by(5) {
            for xx in (0..tw).step_by(5) {
                let v = src[(yy * tw + xx) as usize];
                if (40..215).contains(&v) {
                    mid += 1;
                }
                seen += 1;
            }
        }
        let dither = seen > 0 && mid * 100 > seen * 15;
        const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        for yy in 0..th {
            for xx in 0..tw {
                let v = src[(yy * tw + xx) as usize];
                let black = if dither {
                    v < BAYER[(yy % 4) as usize][(xx % 4) as usize].saturating_mul(16)
                } else {
                    v < 170
                };
                if black {
                    self.set(x0 + xx as i32, y0 + yy as i32, 0);
                }
            }
        }
        self.dirty = true;
        self.images_drawn += 1;
        Ok(h)
    }
}

/// One word (or a space) ready to be placed on a line.
struct Token {
    text: String,
    fmt: RunFmt,
    width: f32,
    space: bool,
    tab: bool,
    image: Option<ImageRef>,
    height: f32,
    ascent: f32,
}

fn split_words(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch == ' ' || ch == '\u{a0}' || ch == '\u{2009}' || ch == '\u{200a}' {
            if !cur.is_empty() {
                out.push((std::mem::take(&mut cur), false));
            }
            out.push((ch.to_string(), true));
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        out.push((cur, false));
    }
    out
}

/// Break a paragraph into lines that fit `width` device pixels.
fn break_para(
    sheet: &Sheet<'_>,
    para: &Paragraph,
    width: f32,
    prefix: Option<(String, RunFmt)>,
) -> Vec<LineData> {
    let mult = para.fmt.line.unwrap_or(1.0);
    let mut tokens: Vec<Token> = Vec::new();
    if let Some((text, fmt)) = prefix {
        let (h, a) = sheet.line_metrics(&fmt, mult);
        tokens.push(Token {
            width: sheet.measure(&text, &fmt),
            text,
            fmt,
            space: false,
            tab: false,
            image: None,
            height: h,
            ascent: a,
        });
    }
    for run in &para.runs {
        let fmt = para.mark.over(&run.fmt);
        match &run.kind {
            RunKind::Text(text) => {
                for (word, space) in split_words(text) {
                    let (h, a) = sheet.line_metrics(&fmt, mult);
                    tokens.push(Token {
                        width: sheet.measure(&word, &fmt),
                        text: word,
                        fmt: fmt.clone(),
                        space,
                        tab: false,
                        image: None,
                        height: h,
                        ascent: a,
                    });
                }
            }
            RunKind::Tab => {
                let (h, a) = sheet.line_metrics(&fmt, mult);
                tokens.push(Token {
                    width: 0.0,
                    text: String::new(),
                    fmt,
                    space: false,
                    tab: true,
                    image: None,
                    height: h,
                    ascent: a,
                });
            }
            RunKind::Break => {
                let (h, a) = sheet.line_metrics(&fmt, mult);
                tokens.push(Token {
                    width: 0.0,
                    text: "\n".into(),
                    fmt,
                    space: false,
                    tab: false,
                    image: None,
                    height: h,
                    ascent: a,
                });
            }
            RunKind::Image(img) => {
                let w = sheet.px(img.width_pt).min(width.max(1.0));
                let h = if img.width_pt > 0.0 {
                    sheet.px(img.height_pt) * (w / sheet.px(img.width_pt))
                } else {
                    sheet.px(90.0)
                };
                let (lh, la) = sheet.line_metrics(&fmt, mult);
                tokens.push(Token {
                    width: w,
                    text: String::new(),
                    fmt,
                    space: false,
                    tab: false,
                    image: Some(img.clone()),
                    height: h.max(lh),
                    ascent: (h + lh * 0.2).max(la),
                });
            }
        }
    }
    if tokens.is_empty() {
        let (h, a) = sheet.line_metrics(&para.mark, mult);
        return vec![LineData {
            items: Vec::new(),
            width: 0.0,
            height: h,
            ascent: a,
        }];
    }

    let tab_w = sheet.px(36.0);
    let mut lines: Vec<LineData> = Vec::new();
    let mut items: Vec<LineItem> = Vec::new();
    let mut x = 0.0f32;
    let mut height = 0.0f32;
    let mut ascent = 0.0f32;

    // One finished line. Alignment is applied by the caller, which knows how
    // wide the column is; here only the ink positions inside the line matter.
    let finish = |items: &mut Vec<LineItem>, x: f32, height: f32, ascent: f32| -> LineData {
        let height = height.max(1.0);
        LineData {
            items: std::mem::take(items),
            width: x.max(0.0),
            height,
            ascent: if ascent > 0.0 { ascent } else { height * 0.8 },
        }
    };

    for token in tokens {
        if token.tab {
            let next = ((x / tab_w).floor() + 1.0) * tab_w;
            items.push(LineItem {
                x,
                text: String::new(),
                fmt: token.fmt.clone(),
                image: None,
            });
            x = next;
            continue;
        }
        if token.text == "\n" {
            lines.push(finish(&mut items, x, height, ascent));
            x = 0.0;
            height = 0.0;
            ascent = 0.0;
            continue;
        }
        let mut width_left = token.width;
        let mut text = token.text.clone();
        // A word that does not fit on an empty line is cut by characters.
        while width_left > width && width > 1.0 && !text.is_empty() {
            if x > 0.0 {
                lines.push(finish(&mut items, x, height, ascent));
                x = 0.0;
                height = 0.0;
                ascent = 0.0;
            }
            let mut cut = String::new();
            let mut cut_w = 0.0f32;
            for ch in text.chars() {
                let w = sheet.measure(&ch.to_string(), &token.fmt);
                if cut_w + w > width && !cut.is_empty() {
                    break;
                }
                cut.push(ch);
                cut_w += w;
            }
            if cut.is_empty() {
                break;
            }
            text = text[cut.len()..].to_string();
            width_left = sheet.measure(&text, &token.fmt);
            lines.push(LineData {
                items: vec![LineItem {
                    x: 0.0,
                    text: cut,
                    fmt: token.fmt.clone(),
                    image: None,
                }],
                width: cut_w,
                height: token.height,
                ascent: token.ascent,
            });
        }
        if x + width_left > width && x > 0.0 {
            lines.push(finish(&mut items, x, height, ascent));
            x = 0.0;
            height = 0.0;
            ascent = 0.0;
            if token.space {
                continue;
            }
        }
        items.push(LineItem {
            x,
            text: text.clone(),
            fmt: token.fmt.clone(),
            image: token.image.clone(),
        });
        x += width_left;
        height = height.max(token.height);
        ascent = ascent.max(token.ascent);
    }
    if !items.is_empty() || lines.is_empty() {
        lines.push(finish(&mut items, x, height, ascent));
    }
    // Alignment and justification need the usable width, which only the caller
    // has; they are applied there.
    lines
}

/// Move the items of one line so it is centred, right-aligned or justified.
fn align_line(line: &mut LineData, usable: f32, align: Align, last: bool) {
    if line.items.is_empty() {
        return;
    }
    match align {
        Align::Left => {}
        Align::Right => {
            let shift = (usable - line.width).max(0.0);
            for item in &mut line.items {
                item.x += shift;
            }
        }
        Align::Center => {
            let shift = ((usable - line.width) / 2.0).max(0.0);
            for item in &mut line.items {
                item.x += shift;
            }
        }
        Align::Both => {
            let spaces = line.items.iter().filter(|i| i.text == " ").count();
            if last || spaces == 0 {
                return;
            }
            let extra = (usable - line.width).max(0.0) / spaces as f32;
            let mut shift = 0.0f32;
            for item in &mut line.items {
                item.x += shift;
                if item.text == " " {
                    shift += extra;
                }
            }
            line.width = usable;
        }
    }
}

// ---------- document parsing ----------

struct Doc {
    blocks: Vec<Block>,
    page_pt: (f32, f32),
    margins: Margins,
    has_section: bool,
}

fn parse_image(doc_el: &El, rels: &HashMap<String, String>) -> Option<ImageRef> {
    let extent = doc_el.find("wp:extent");
    let blip = doc_el.find("a:blip").or_else(|| doc_el.find("v:imagedata"));
    let embed = blip
        .and_then(|b| b.attr("r:embed").or_else(|| b.attr("r:id")))
        .map(|v| v.to_string())?;
    let part = rels.get(&embed)?.clone();
    let (mut w_pt, mut h_pt) = (180.0, 135.0);
    if let Some(ext) = extent {
        if let (Some(cx), Some(cy)) = (ext.attr("cx"), ext.attr("cy")) {
            if let (Ok(cx), Ok(cy)) = (cx.parse::<f32>(), cy.parse::<f32>()) {
                // English Metric Units: 914400 per inch, 12700 per point.
                w_pt = cx / 12700.0;
                h_pt = cy / 12700.0;
            }
        }
    }
    Some(ImageRef {
        part,
        width_pt: w_pt,
        height_pt: h_pt,
    })
}

fn parse_run(el: &El, base: &RunFmt, rels: &HashMap<String, String>) -> Vec<Run> {
    let direct = el.child("w:rPr").map(parse_run_fmt).unwrap_or_default();
    let fmt = base.over(&direct);
    let mut out = Vec::new();
    for node in el.els() {
        match node.name.as_str() {
            "w:t" => out.push(Run {
                fmt: fmt.clone(),
                kind: RunKind::Text(node.text()),
            }),
            "w:tab" | "w:ptab" => out.push(Run {
                fmt: fmt.clone(),
                kind: RunKind::Tab,
            }),
            "w:br" | "w:cr" => out.push(Run {
                fmt: fmt.clone(),
                kind: RunKind::Break,
            }),
            "w:noBreakHyphen" => out.push(Run {
                fmt: fmt.clone(),
                kind: RunKind::Text("-".into()),
            }),
            "w:sym" => {
                if let Some(code) = node.attr("w:char").and_then(|c| u32::from_str_radix(c, 16).ok())
                {
                    if let Some(ch) = char::from_u32(code) {
                        out.push(Run {
                            fmt: fmt.clone(),
                            kind: RunKind::Text(ch.to_string()),
                        });
                    }
                }
            }
            "w:drawing" | "w:pict" | "w:object" => {
                if let Some(img) = parse_image(node, rels) {
                    out.push(Run {
                        fmt: fmt.clone(),
                        kind: RunKind::Image(img),
                    });
                }
            }
            _ => {}
        }
    }
    out
}

fn collect_runs(
    el: &El,
    base: &RunFmt,
    rels: &HashMap<String, String>,
    out: &mut Vec<Run>,
) {
    for node in el.els() {
        match node.name.as_str() {
            "w:r" => out.extend(parse_run(node, base, rels)),
            "w:hyperlink" | "w:smartTag" | "w:ins" | "w:del" | "w:fldSimple" | "w:sdt"
            | "w:sdtContent" => collect_runs(node, base, rels, out),
            _ => {}
        }
    }
}

fn parse_paragraph(el: &El, styles: &Styles, rels: &HashMap<String, String>) -> Paragraph {
    let ppr = el.child("w:pPr");
    let direct = ppr.map(parse_para_fmt).unwrap_or_default();
    let fmt = styles.para_for(direct.style.as_deref(), &direct);
    let mark = styles.run_for(direct.style.as_deref(), &RunFmt::default());
    let mark = mark.over(
        &ppr
            .and_then(|p| p.child("w:rPr"))
            .map(parse_run_fmt)
            .unwrap_or_default(),
    );
    let mut runs = Vec::new();
    collect_runs(el, &mark, rels, &mut runs);
    Paragraph { fmt, mark, runs }
}

fn parse_table(el: &El, styles: &Styles, rels: &HashMap<String, String>) -> Table {
    let mut table = Table::default();
    if let Some(pr) = el.child("w:tblPr") {
        if let Some(borders) = pr.child("w:tblBorders") {
            table.bordered = borders
                .els()
                .any(|b| b.val().map(|v| v != "none" && v != "nil").unwrap_or(true));
        } else {
            table.bordered = true;
        }
        if let Some(jc) = pr.child("w:jc") {
            table.centered = jc.val() == Some("center");
        }
    }
    if let Some(grid) = el.child("w:tblGrid") {
        for col in grid.els().filter(|c| c.name == "w:gridCol") {
            if let Some(w) = col.attr("w:w").and_then(|v| v.parse::<f32>().ok()) {
                table.widths.push(twips_pt(w));
            }
        }
    }
    for tr in el.els().filter(|r| r.name == "w:tr") {
        let mut row = Row::default();
        if let Some(pr) = tr.child("w:trPr") {
            row.header = pr
                .child("w:tblHeader")
                .map(on_off)
                .unwrap_or(false);
            if let Some(h) = pr
                .child("w:trHeight")
                .and_then(|h| h.val())
                .and_then(|v| v.parse::<f32>().ok())
            {
                row.min_height = twips_pt(h);
            }
        }
        for tc in tr.els().filter(|c| c.name == "w:tc") {
            let mut cell = Cell {
                span: 1,
                ..Default::default()
            };
            if let Some(pr) = tc.child("w:tcPr") {
                if let Some(span) = pr
                    .child("w:gridSpan")
                    .and_then(|g| g.val())
                    .and_then(|v| v.parse::<u8>().ok())
                {
                    cell.span = span.max(1);
                }
                if let Some(shd) = pr.child("w:shd").and_then(|s| s.attr("w:fill")) {
                    if !shd.eq_ignore_ascii_case("auto") {
                        cell.shading = grey_of(shd);
                    }
                }
            }
            cell.blocks = parse_blocks(tc, styles, rels);
            row.cells.push(cell);
        }
        table.rows.push(row);
    }
    table
}

fn parse_blocks(el: &El, styles: &Styles, rels: &HashMap<String, String>) -> Vec<Block> {
    let mut out = Vec::new();
    for node in el.els() {
        match node.name.as_str() {
            "w:p" => out.push(Block::Para(parse_paragraph(node, styles, rels))),
            "w:tbl" => {
                let table = parse_table(node, styles, rels);
                // A table inside a table is flattened: its text still prints.
                if out.is_empty() || true {
                    out.push(Block::Table(table));
                }
            }
            "w:sdt" => {
                if let Some(content) = node.child("w:sdtContent") {
                    out.extend(parse_blocks(content, styles, rels));
                }
            }
            _ => {}
        }
    }
    out
}

fn parse_section(body: &El) -> (Option<(f32, f32)>, Option<Margins>) {
    let sect = body
        .els()
        .filter(|e| e.name == "w:sectPr")
        .last()
        .or_else(|| body.find("w:sectPr"));
    let Some(sect) = sect else {
        return (None, None);
    };
    let mut size = None;
    if let Some(pg) = sect.child("w:pgSz") {
        let w = pg.attr("w:w").and_then(|v| v.parse::<f32>().ok());
        let h = pg.attr("w:h").and_then(|v| v.parse::<f32>().ok());
        if let (Some(w), Some(h)) = (w, h) {
            size = Some((twips_pt(w), twips_pt(h)));
        }
    }
    let mut margins = None;
    if let Some(pg) = sect.child("w:pgMar") {
        let get = |name: &str| {
            pg.attr(name)
                .and_then(|v| v.parse::<f32>().ok())
                .map(twips_pt)
        };
        let d = Margins::default();
        margins = Some(Margins {
            left: get("w:left").unwrap_or(d.left),
            right: get("w:right").unwrap_or(d.right),
            top: get("w:top").unwrap_or(d.top),
            bottom: get("w:bottom").unwrap_or(d.bottom),
        });
    }
    (size, margins)
}

fn read_doc(pkg: &Package, styles: &Styles, rels: &HashMap<String, String>) -> Result<Doc, String> {
    let xml = pkg
        .text("word/document.xml")
        .ok_or_else(|| "Внутри нет текста Word (word/document.xml).".to_string())?;
    let root = parse_xml(&xml).ok_or_else(|| "Текст документа не разобрался.".to_string())?;
    let body = root
        .find("w:body")
        .ok_or_else(|| "В документе нет тела (w:body).".to_string())?;
    let (size, margins) = parse_section(body);
    let blocks = parse_blocks(body, styles, rels);
    Ok(Doc {
        blocks,
        page_pt: size.unwrap_or((595.3, 841.9)),
        margins: margins.unwrap_or_default(),
        has_section: size.is_some(),
    })
}

// ---------- the public layout entry ----------

/// The resolution the window previews a document at: the same layout code as
/// the printer, at a lower resolution so the preview stays quick.
pub const PREVIEW_DPI: u32 = 150;

/// Lay a .docx out and hand every finished page to `sink`.
///
/// `dpi` is the resolution the page is rasterised at; `paper` is the sheet the
/// capsule prints on; `min_margin_mm` keeps the text inside the area the
/// printer can actually put dots on.
pub fn layout_docx(
    path: &Path,
    dpi: u32,
    paper: print::Paper,
    min_margin_mm: f32,
    sink: &mut dyn FnMut(&Page) -> Result<(), String>,
) -> Result<DocInfo, String> {
    let pkg = Package::open(path)?;
    let styles = parse_styles(&pkg.text("word/styles.xml").unwrap_or_default());
    let numbering = parse_numbering(&pkg.text("word/numbering.xml").unwrap_or_default());
    let rels = pkg.rels("word/document.xml");
    let doc = read_doc(&pkg, &styles, &rels)?;
    if doc.blocks.is_empty() {
        return Err("В документе нет ни текста, ни таблиц.".into());
    }
    let faces = Faces::load()?;
    let media: HashMap<String, Vec<u8>> = pkg
        .parts
        .iter()
        .filter(|(k, _)| k.starts_with("word/media/"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    let dpi_f = dpi as f32;
    let (w_mm, h_mm) = paper.mm();
    let width = (w_mm / 25.4 * dpi_f).round();
    let height = (h_mm / 25.4 * dpi_f).round();

    // The document's own margins win, but never inside the strip the printer
    // cannot reach: 112 dots at the sides and 120 at the top of an A4 sheet at
    // 600 dpi (capt::A4_LEFT_PX / A4_TOP_PX).
    let safe = min_margin_mm.max(5.3);
    let left_pt = doc.margins.left.max(safe * 72.0 / 25.4);
    let right_pt = doc.margins.right.max(safe * 72.0 / 25.4);
    let top_pt = doc.margins.top.max(safe * 72.0 / 25.4);
    let bottom_pt = doc.margins.bottom.max(safe * 72.0 / 25.4);

    let mut sheet = Sheet {
        dpi: dpi_f,
        width,
        height,
        left: left_pt * dpi_f / 72.0,
        right: width - right_pt * dpi_f / 72.0,
        top: top_pt * dpi_f / 72.0,
        bottom: height - bottom_pt * dpi_f / 72.0,
        page: Page {
            width: width as u32,
            height: height as u32,
            pixels: vec![255u8; width as usize * height as usize],
        },
        y: top_pt * dpi_f / 72.0,
        dirty: false,
        faces: &faces,
        media: &media,
        sink,
        pages: 0,
        images_drawn: 0,
    };

    let mut info = DocInfo::default();
    let mut counters: HashMap<(u32, u8), u32> = HashMap::new();
    let content_w = sheet.right - sheet.left;
    let mut families: Vec<&'static str> = Vec::new();

    for block in &doc.blocks {
        match block {
            Block::Para(para) => {
                if para.fmt.page_break.unwrap_or(false) {
                    sheet.flush()?;
                }
                let mut x = sheet.left + sheet.px(para.fmt.left.unwrap_or(0.0));
                let mut width = content_w
                    - sheet.px(para.fmt.left.unwrap_or(0.0))
                    - sheet.px(para.fmt.right.unwrap_or(0.0));
                let mut prefix = None;
                if let Some((num_id, ilvl)) = para.fmt.num {
                    if let Some((text, level)) =
                        numbering_prefix(&numbering, &mut counters, num_id, ilvl)
                    {
                        let fmt = para.mark.clone();
                        x = sheet.left + sheet.px(level.left - level.hanging);
                        width = content_w - sheet.px(level.left);
                        prefix = Some((text, fmt));
                    }
                }
                if let Some(f) = para
                    .runs
                    .iter()
                    .find_map(|r| r.fmt.family.or(para.mark.family))
                {
                    let name = match f {
                        Family::Sans => "Arial",
                        Family::Serif => "Times New Roman",
                        Family::Mono => "Courier New",
                    };
                    if !families.contains(&name) {
                        families.push(name);
                    }
                }
                let lines = break_para(&sheet, para, width.max(20.0), prefix);
                let align = para.fmt.align.unwrap_or(Align::Left);
                let before = sheet.px(para.fmt.before.unwrap_or(0.0));
                let after = sheet.px(para.fmt.after.unwrap_or(0.0));
                let count = lines.len();
                sheet.y += before;
                for (i, mut line) in lines.into_iter().enumerate() {
                    let last = i + 1 == count;
                    align_line(&mut line, width.max(20.0), align, last);
                    let first_line = para.fmt.first.unwrap_or(0.0);
                    let shift = if i == 0 { sheet.px(first_line) } else { 0.0 };
                    sheet.ensure(line.height)?;
                    let baseline = sheet.y + line.ascent;
                    for item in &line.items {
                        match &item.image {
                            Some(img) => {
                                let top = baseline - sheet.px(img.height_pt).min(line.ascent);
                                sheet.draw_image(img, x + item.x + shift, top, width)?;
                            }
                            None => {
                                sheet.draw_text(x + item.x + shift, baseline, &item.text, &item.fmt)
                            }
                        }
                    }
                    sheet.y += line.height;
                }
                sheet.y += after;
            }
            Block::Table(table) => {
                info.tables += 1;
                draw_table(&mut sheet, table, content_w, &mut info)?;
            }
        }
    }
    sheet.flush()?;
    info.pages = sheet.pages.max(1);
    info.images = sheet.images_drawn;
    info.resized = doc.has_section
        && ((doc.page_pt.0 - w_mm / 25.4 * 72.0).abs() > 8.0
            || (doc.page_pt.1 - h_mm / 25.4 * 72.0).abs() > 8.0);
    info.families = families;
    Ok(info)
}

struct Level {
    left: f32,
    hanging: f32,
}

fn numbering_prefix(
    numbering: &Numbering,
    counters: &mut HashMap<(u32, u8), u32>,
    num_id: u32,
    ilvl: u8,
) -> Option<(String, Level)> {
    let abs = *numbering.nums.get(&num_id)?;
    let level = numbering.levels.get(&(abs, ilvl))?;
    // Counting starts at the level's own `start` value; the first paragraph on
    // a level shows that value, every next one is one more.
    let first = !counters.contains_key(&(num_id, ilvl));
    let entry = counters.entry((num_id, ilvl)).or_insert(level.start);
    if !first {
        *entry += 1;
    }
    let value = *entry;
    // Deeper levels restart when a higher one moves.
    let deeper: Vec<(u32, u8)> = counters
        .keys()
        .filter(|(n, l)| *n == num_id && *l > ilvl)
        .copied()
        .collect();
    for key in deeper {
        counters.remove(&key);
    }
    let text = if level.format == "bullet" || level.format == "none" {
        if level.text.is_empty() {
            String::new()
        } else {
            "•".to_string()
        }
    } else {
        let mut out = String::new();
        let chars: Vec<char> = level.text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '%' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit() {
                let index = chars[i + 1].to_digit(10).unwrap_or(1) as u8;
                let lvl = index.saturating_sub(1);
                let fmt = numbering
                    .levels
                    .get(&(abs, lvl))
                    .map(|l| l.format.clone())
                    .unwrap_or_else(|| "decimal".into());
                let n = *counters.get(&(num_id, lvl)).unwrap_or(&1);
                out.push_str(&match fmt.as_str() {
                    "lowerLetter" => letter(n, false),
                    "upperLetter" => letter(n, true),
                    "lowerRoman" => roman(n),
                    "upperRoman" => roman(n).to_uppercase(),
                    _ => n.to_string(),
                });
                i += 2;
            } else {
                out.push(chars[i]);
                i += 1;
            }
        }
        out
    };
    if text.is_empty() {
        return None;
    }
    Some((
        format!("{text} "),
        Level {
            left: level.left,
            hanging: level.hanging,
        },
    ))
}

fn draw_table(
    sheet: &mut Sheet<'_>,
    table: &Table,
    content_w: f32,
    info: &mut DocInfo,
) -> Result<(), String> {
    if table.rows.is_empty() {
        return Ok(());
    }
    let columns = table
        .rows
        .iter()
        .map(|r| r.cells.iter().map(|c| c.span as usize).sum::<usize>())
        .max()
        .unwrap_or(1)
        .max(1);
    let mut widths: Vec<f32> = if table.widths.len() >= columns {
        table.widths.iter().take(columns).map(|w| sheet.px(*w)).collect()
    } else {
        vec![content_w / columns as f32; columns]
    };
    let total: f32 = widths.iter().sum();
    if total > content_w && total > 0.0 {
        let k = content_w / total;
        for w in &mut widths {
            *w *= k;
        }
    }
    let pad = sheet.px(5.4);
    let thick = (sheet.dpi / 300.0).max(1.0);
    let origin = if table.centered {
        sheet.left + (content_w - widths.iter().sum::<f32>()) / 2.0
    } else {
        sheet.left
    };

    let mut header_rows: Vec<(Row, RowLayout)> = Vec::new();
    let bordered = table.bordered;
    for row in &table.rows {
        let layout = layout_row(sheet, row, &widths, pad, &mut info.tables);
        if sheet.y + layout.height > sheet.bottom && sheet.y > sheet.top + 0.5 {
            sheet.flush()?;
            // A repeating header row is drawn again on the new page.
            for (header, header_layout) in &header_rows {
                paint_row(sheet, header, &widths, origin, pad, thick, header_layout, bordered)?;
                sheet.y += header_layout.height;
            }
        }
        paint_row(sheet, row, &widths, origin, pad, thick, &layout, bordered)?;
        if row.header && header_rows.len() < 3 {
            header_rows.push((row.clone(), layout.clone()));
        }
        sheet.y += layout.height;
    }
    Ok(())
}

#[derive(Clone, Default)]
struct RowLayout {
    /// Lines of each cell, laid out inside the cell's own width.
    cells: Vec<Vec<LineData>>,
    height: f32,
}

fn layout_row(
    sheet: &Sheet<'_>,
    row: &Row,
    widths: &[f32],
    pad: f32,
    tables: &mut usize,
) -> RowLayout {
    let mut cells = Vec::new();
    let mut col = 0usize;
    let mut tallest = 0.0f32;
    for cell in &row.cells {
        let span = cell.span.max(1) as usize;
        let cell_w: f32 = widths.iter().skip(col).take(span).sum();
        let inner = (cell_w - 2.0 * pad).max(10.0);
        let mut lines: Vec<LineData> = Vec::new();
        for block in &cell.blocks {
            match block {
                Block::Para(para) => {
                    let mut ls = break_para(sheet, para, inner, None);
                    let align = para.fmt.align.unwrap_or(Align::Left);
                    let n = ls.len();
                    for (i, line) in ls.iter_mut().enumerate() {
                        align_line(line, inner, align, i + 1 == n);
                    }
                    let before = sheet.px(para.fmt.before.unwrap_or(0.0)) * 0.5;
                    let after = sheet.px(para.fmt.after.unwrap_or(0.0)) * 0.5;
                    if before > 0.5 {
                        lines.push(LineData {
                            height: before,
                            ..Default::default()
                        });
                    }
                    lines.append(&mut ls);
                    if after > 0.5 {
                        lines.push(LineData {
                            height: after,
                            ..Default::default()
                        });
                    }
                }
                // A table inside a cell is flattened: its words still print.
                Block::Table(nested) => {
                    *tables += 1;
                    for r in &nested.rows {
                        for c in &r.cells {
                            for b in &c.blocks {
                                if let Block::Para(para) = b {
                                    lines.extend(break_para(sheet, para, inner, None));
                                }
                            }
                        }
                    }
                }
            }
        }
        let height: f32 = lines.iter().map(|l| l.height).sum();
        tallest = tallest.max(height);
        cells.push(lines);
        col += span;
    }
    RowLayout {
        cells,
        height: (tallest + 2.0 * pad).max(sheet.px(row.min_height)),
    }
}

fn paint_row(
    sheet: &mut Sheet<'_>,
    row: &Row,
    widths: &[f32],
    origin: f32,
    pad: f32,
    thick: f32,
    layout: &RowLayout,
    bordered: bool,
) -> Result<(), String> {
    let top = sheet.y;
    let row_h = layout.height;
    let mut col = 0usize;
    let mut x = origin;
    for (i, cell) in row.cells.iter().enumerate() {
        let span = cell.span.max(1) as usize;
        let cell_w: f32 = widths.iter().skip(col).take(span).sum();
        if let Some(grey) = cell.shading {
            sheet.fill(x, top, x + cell_w, top + row_h, grey);
        }
        if let Some(lines) = layout.cells.get(i) {
            let mut y = top + pad;
            for line in lines {
                let baseline = y + line.ascent;
                for item in &line.items {
                    match &item.image {
                        Some(img) => {
                            let h = sheet.px(img.height_pt);
                            sheet.draw_image(
                                img,
                                x + pad + item.x,
                                baseline - h,
                                cell_w - 2.0 * pad,
                            )?;
                        }
                        None => {
                            sheet.draw_text(x + pad + item.x, baseline, &item.text, &item.fmt)
                        }
                    }
                }
                y += line.height;
            }
        }
        // Vertical rules: every cell's left edge, plus the table's right edge.
        if bordered {
            sheet.rule(x, top, x + thick, top + row_h, thick);
        }
        x += cell_w;
        col += span;
    }
    if bordered {
        sheet.rule(x - thick, top, x, top + row_h, thick);
        sheet.rule(origin, top, x, top + thick, thick);
        sheet.rule(origin, top + row_h - thick, x, top + row_h, thick);
    }
    Ok(())
}

// ---------- helpers used by the rest of the program ----------

/// The text of a .docx, one paragraph per line. Kept for the diagnostics and
/// for a quick look when the layout engine is not needed.
pub fn read_docx_text(path: &Path) -> Result<String, String> {
    let pkg = Package::open(path)?;
    let xml = pkg
        .text("word/document.xml")
        .ok_or_else(|| "Внутри нет текста Word (word/document.xml).".to_string())?;
    let text = text_from_document_xml(&xml);
    if text.trim().is_empty() {
        return Err(
            "В документе нет текста: только картинки или пустые страницы. \
             Такой файл напечатайте из Word в PDF и откройте PDF в его программе."
                .into(),
        );
    }
    Ok(text)
}

fn text_from_document_xml(xml: &str) -> String {
    let bytes = xml.as_bytes();
    let mut out = String::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(lt) = xml[i..].find('<').map(|v| i + v) else {
            break;
        };
        let Some(gt) = xml[lt..].find('>').map(|v| lt + v) else {
            break;
        };
        let tag = &xml[lt + 1..gt];
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c == ' ' || c == '/' || c == '\t' || c == '\n')
            .next()
            .unwrap_or("");
        let closing = tag.starts_with('/');
        match name {
            "w:p" | "w:tbl" => {
                if !closing {
                    out.push('\n');
                }
                if closing && name == "w:tbl" {
                    out.push('\n');
                }
            }
            "w:t" if !closing => {
                let end = xml[gt + 1..]
                    .find('<')
                    .map(|v| gt + 1 + v)
                    .unwrap_or(bytes.len());
                out.push_str(&decode_entities(&xml[gt + 1..end]));
            }
            "w:tab" | "w:ptab" => out.push('\t'),
            "w:br" | "w:cr" => out.push('\n'),
            _ => {}
        }
        i = gt + 1;
    }
    let mut lines: Vec<String> = Vec::new();
    let mut blank = 0usize;
    for line in out.replace("\r\n", "\n").split('\n') {
        let line = line.trim_end().to_string();
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        lines.push(line);
    }
    lines.join("\n").trim().to_string()
}

/// Render one page of a .docx for the preview: `(pages, page)`.
pub fn preview_docx(
    path: &Path,
    dpi: u32,
    paper: print::Paper,
    margin_mm: f32,
    wanted: usize,
) -> Result<(usize, Page), String> {
    let mut keep: Option<Page> = None;
    let mut count = 0usize;
    let mut want = wanted;
    let info = layout_docx(path, dpi, paper, margin_mm, &mut |page| {
        count += 1;
        if want == count - 1 {
            keep = Some(page.clone());
        }
        Ok(())
    })?;
    let page = keep.unwrap_or_else(|| Page {
        width: 1,
        height: 1,
        pixels: vec![255],
    });
    Ok((info.pages.max(count), page))
}

// ---------- writing a .docx (tests and the built-in sample) ----------

/// Write a .docx with the given paragraphs; used by the tests and by
/// `--make-docx` for a quick end-to-end check on a machine without Word.
pub fn write_docx(path: &Path, paragraphs: &[&str]) -> Result<(), String> {
    let mut body = String::new();
    for text in paragraphs {
        body.push_str("<w:p><w:r><w:t>");
        body.push_str(&text.replace('&', "&amp;").replace('<', "&lt;"));
        body.push_str("</w:t></w:r></w:p>");
    }
    write_package(path, &body, None, &[])
}

/// A document that exercises the layout: a heading, a centred line, a list, a
/// table and (when `png` is given) an inline picture.
pub fn write_docx_rich(path: &Path, png: Option<&[u8]>) -> Result<(), String> {
    let mut body = String::new();
    body.push_str(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Отчёт по сезону</w:t></w:r></w:p>"#,
    );
    body.push_str(
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:i/><w:sz w:val="20"/></w:rPr><w:t>сводка за сентябрь</w:t></w:r></w:p>"#,
    );
    body.push_str(
        r#"<w:p><w:pPr><w:spacing w:before="120" w:after="120"/></w:pPr><w:r><w:t>Обычный абзац: часть слов </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>жирным</w:t></w:r><w:r><w:t>, часть </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>курсивом</w:t></w:r><w:r><w:t> и часть </w:t></w:r><w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>с подчёркиванием</w:t></w:r><w:r><w:t>.</w:t></w:r></w:p>"#,
    );
    body.push_str(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Первая строка списка</w:t></w:r></w:p>"#,
    );
    body.push_str(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Вторая строка списка</w:t></w:r></w:p>"#,
    );
    body.push_str(
        r#"<w:tbl><w:tblPr><w:tblBorders><w:top w:val="single"/><w:left w:val="single"/><w:bottom w:val="single"/><w:right w:val="single"/><w:insideH w:val="single"/><w:insideV w:val="single"/></w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:shd w:fill="DDDDDD"/></w:tcPr><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Культура</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Гектары</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>Пшеница</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>120</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    if png.is_some() {
        body.push_str(
            r#"<w:p><w:r><w:drawing><wp:extent cx="1143000" cy="857250"/><a:blip r:embed="rIdImg"/></w:drawing></w:r></w:p>"#,
        );
    }
    write_package(path, &body, png, &[("rIdImg", "media/image1.png")])
}

fn write_package(
    path: &Path,
    body: &str,
    png: Option<&[u8]>,
    extra_rels: &[(&str, &str)],
) -> Result<(), String> {
    use std::io::Write;
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::FileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134"/></w:sectPr></w:body></w:document>"#
    );
    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:rPr><w:b/><w:sz w:val="36"/></w:rPr></w:style></w:styles>"#;
    let numbering = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#;
    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let mut doc_rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (id, target) in extra_rels {
        doc_rels.push_str(&format!(
            r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="{target}"/>"#
        ));
    }
    doc_rels.push_str("</Relationships>");

    for (name, text) in [
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", root_rels),
        ("word/document.xml", &document),
        ("word/styles.xml", styles),
        ("word/numbering.xml", numbering),
        ("word/_rels/document.xml.rels", &doc_rels),
    ] {
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        zip.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    if let Some(png) = png {
        zip.start_file("word/media/image1.png", options)
            .map_err(|e| e.to_string())?;
        zip.write_all(png).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(name)
    }

    fn render(path: &Path, dpi: u32) -> (DocInfo, Vec<Page>) {
        let mut pages = Vec::new();
        let info = layout_docx(path, dpi, print::Paper::A4, 12.0, &mut |page| {
            pages.push(page.clone());
            Ok(())
        })
        .unwrap();
        (info, pages)
    }

    fn dark_pixels(page: &Page) -> usize {
        page.pixels.iter().filter(|v| **v < 128).count()
    }

    #[test]
    fn paragraphs_become_lines_and_entities_are_decoded() {
        let xml = r#"<w:body><w:p><w:r><w:t>Привет,</w:t></w:r><w:r><w:t xml:space="preserve"> мир &amp; поле</w:t></w:r></w:p><w:p/><w:p><w:pPr><w:tabs/></w:pPr><w:r><w:t>Второй</w:t><w:tab/><w:t>абзац</w:t></w:r></w:p></w:body>"#;
        let text = text_from_document_xml(xml);
        assert_eq!(text, "Привет, мир & поле\n\nВторой\tабзац");
    }

    #[test]
    fn a_docx_written_here_reads_back() {
        let path = temp("necromant-doc.docx");
        write_docx(&path, &["Первый абзац", "Второй &amp; последний"]).unwrap();
        let text = read_docx_text(&path).unwrap();
        assert!(text.contains("Первый абзац"), "{text}");
        assert!(text.contains("Второй &amp; последний"), "{text}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn bold_italic_size_and_colour_come_from_the_run_properties() {
        let xml = r#"<w:rPr><w:b/><w:i/><w:u w:val="single"/><w:sz w:val="28"/><w:color w:val="808080"/><w:rFonts w:ascii="Times New Roman"/></w:rPr>"#;
        let root = parse_xml(&format!("<root>{xml}</root>")).unwrap();
        let f = parse_run_fmt(root.child("w:rPr").unwrap());
        assert_eq!(f.bold, Some(true));
        assert_eq!(f.italic, Some(true));
        assert_eq!(f.underline, Some(true));
        assert_eq!(f.size, Some(14.0));
        assert_eq!(f.ink, Some(128));
        assert_eq!(f.family, Some(Family::Serif));
        // `w:b w:val="0"` means "not bold", not "bold".
        let off = parse_xml(r#"<root><w:rPr><w:b w:val="0"/></w:rPr></root>"#).unwrap();
        assert_eq!(
            parse_run_fmt(off.child("w:rPr").unwrap()).bold,
            Some(false)
        );
    }

    #[test]
    fn a_rich_document_has_a_heading_a_table_and_a_picture() {
        let path = temp("necromant-rich.docx");
        // A 40 × 30 black square, so the picture is unmistakable on the page.
        let mut png = Vec::new();
        {
            let img = image::GrayImage::from_pixel(40, 30, image::Luma([0u8]));
            img.write_to(
                &mut std::io::Cursor::new(&mut png),
                image::ImageOutputFormat::Png,
            )
            .unwrap();
        }
        write_docx_rich(&path, Some(&png)).unwrap();
        let (info, pages) = render(&path, 150);
        assert_eq!(pages.len(), 1, "документ должен уложиться в одну страницу");
        assert_eq!(info.tables, 1, "таблица должна быть найдена");
        assert_eq!(info.images, 1, "картинка должна быть нарисована");
        assert!(info.pages >= 1);
        let page = &pages[0];
        // The heading is at the top and much darker than a blank sheet.
        assert!(dark_pixels(page) > 4000, "на странице почти нет краски");
        let top_strip = &page.pixels[0..(page.width as usize) * 300];
        assert!(
            top_strip.iter().filter(|v| **v < 128).count() > 500,
            "заголовок не попал в верхнюю часть страницы"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_long_document_continues_on_a_second_page() {
        let path = temp("necromant-long.docx");
        let paragraphs: Vec<String> = (0..90)
            .map(|i| format!("Строка {i}: проверка переноса длинного документа на вторую страницу."))
            .collect();
        let refs: Vec<&str> = paragraphs.iter().map(|s| s.as_str()).collect();
        write_docx(&path, &refs).unwrap();
        let (info, pages) = render(&path, 120);
        assert!(pages.len() >= 2, "длинный текст должен разойтись на страницы");
        assert_eq!(info.pages, pages.len());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_page_never_breaks_inside_the_strip_the_printer_cannot_reach() {
        let path = temp("necromant-margins.docx");
        write_docx(&path, &["Проверка полей"]).unwrap();
        let (_, pages) = render(&path, 600);
        let page = &pages[0];
        // 112 dots at the sides and 120 at the top of an A4 sheet at 600 dpi.
        let mut left_ink = 0usize;
        for y in 0..page.height as usize {
            for x in 0..100 {
                if page.pixels[y * page.width as usize + x] < 200 {
                    left_ink += 1;
                }
            }
        }
        assert_eq!(left_ink, 0, "текст залез в поле, которое принтер не печатает");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn numbering_counts_up_and_restarts() {
        let numbering = parse_numbering(
            r#"<w:numbering><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#,
        );
        let mut counters = HashMap::new();
        let (first, level) = numbering_prefix(&numbering, &mut counters, 1, 0).unwrap();
        assert_eq!(first.trim(), "1.");
        assert!((level.left - 36.0).abs() < 0.01, "left {}", level.left);
        assert!((level.hanging - 18.0).abs() < 0.01);
        let (second, _) = numbering_prefix(&numbering, &mut counters, 1, 0).unwrap();
        assert_eq!(second.trim(), "2.");
    }
}
