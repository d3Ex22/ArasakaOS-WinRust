//! Icon sets: free SVG sets that the settings' "Icônes" section downloads on request into `%LOCALAPPDATA%\ArasakaOS-Data\IconSets\<id>`
//! (one `<icon>.svg` per name of `NAMES`, and the set's LICENSE), and that arasaka-shell draws its app and system icons
//! from. The catalogue, `arasaka/icon-sets/catalog.json`, is built in.
use std::{path::PathBuf, sync::OnceLock};

/// The icons ArasakaOS asks a set for.
pub const NAMES: [&str; 29] = [
    "browser", "calculator", "calendar", "clock", "control-panel", "desktop", "documents", "downloads", "explorer", "lock", "mail", "music", "network", "notepad", "paint", "photos", "pictures", "recycle-empty", "recycle-full", "restart", "settings", "shutdown", "sleep", "snipping", "task-manager", "terminal", "this-pc", "videos", "wallpaper-next",
];

pub struct Set {
    pub id: String,
    pub name: String,
    pub license: String,
    /// Written as the LICENSE file, under the MIT text, when the archive carries none.
    pub copyright: Option<String>,
    pub url: String,
    pub version: String,
    /// The SVGs' folder inside the archive.
    pub dir: String,
    /// Line art, drawn again in the Arasaka stroke; else filled shapes, recoloured.
    pub stroke: bool,
    pub view_box: String,
    pub count: u32,
    pub look: String,
    pub look_fr: String,
    pub unpacked_mb: f32,
    /// npm's `dist.integrity`, `sha512-<base64>`: a set without one is not installed.
    pub integrity: String,
    /// Icon name -> file in `dir`.
    pub map: Vec<(String, String)>,
}

impl Set {
    /// The archive file an icon comes from; a full recycle bin takes the empty one where the set has no full one.
    pub fn source(&self, name: &str) -> Option<&str> {
        let find = |n: &str| self.map.iter().find(|(k, _)| k == n).map(|(_, f)| f.as_str());
        find(name).or_else(|| (name == "recycle-full").then(|| find("recycle-empty")).flatten())
    }

    pub fn folder(&self) -> PathBuf {
        root().join(&self.id)
    }

    /// Icon `name` as an SVG document drawn in `colour`, read from the installed set.
    pub fn svg(&self, name: &str, colour: &str, width: f32) -> Option<String> {
        restyle(&std::fs::read_to_string(self.folder().join(format!("{name}.svg"))).ok()?, &self.view_box, self.stroke, colour, width)
    }

    /// Installed: the installer renames the folder into place only once every file is written.
    pub fn installed(&self) -> bool {
        self.folder().join("LICENSE").is_file()
    }
}

pub fn root() -> PathBuf {
    crate::arasaka::dir().join("IconSets")
}

pub fn catalog() -> &'static [Set] {
    static SETS: OnceLock<Vec<Set>> = OnceLock::new();
    SETS.get_or_init(|| parse_catalog(include_str!("../../arasaka/icon-sets/catalog.json")))
}

fn parse_catalog(text: &str) -> Vec<Set> {
    let Some(Json::Arr(list)) = Json::parse(text) else { return Vec::new() };
    list.iter()
        .filter_map(|e| {
            let s = |k: &str| e.get(k).and_then(Json::str).map(str::to_string);
            let Some(Json::Obj(map)) = e.get("map") else { return None };
            Some(Set {
                id: s("id").filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))?,
                name: s("name")?,
                license: s("license")?,
                copyright: s("copyright"),
                url: s("url")?,
                version: s("version")?,
                dir: s("dir")?,
                stroke: s("format")? == "stroke",
                view_box: s("viewBox")?,
                count: e.get("count").and_then(Json::num).unwrap_or(0.0) as u32,
                look: s("look").unwrap_or_default(),
                look_fr: s("lookFr").unwrap_or_default(),
                unpacked_mb: e.get("unpackedMB").and_then(Json::num).unwrap_or(0.0) as f32,
                integrity: s("integrity").unwrap_or_default(),
                map: map.iter().filter(|(k, _)| NAMES.contains(&k.as_str())).filter_map(|(k, v)| Some((k.clone(), v.str()?.to_string()))).collect(),
            })
        })
        .collect()
}

/// The set chosen in theme.json (`"icons": { "set": "tabler" }`), when it is installed.
pub fn active(theme_json: &str) -> Option<&'static Set> {
    let id = crate::arasaka::theme_value(theme_json, Some("icons"), "set")?;
    catalog().iter().find(|s| s.id == id.trim_matches('"')).filter(|s| s.installed())
}

/// An icon of a set as an SVG document in `colour`: line art in the Arasaka stroke (`width` on a 24-unit grid, square
/// caps, mitred joins), filled shapes recoloured. The set's own colours and stroke settings are dropped, in attributes,
/// `style` attributes and `<style>` blocks alike.
pub fn restyle(svg: &str, set_box: &str, stroke: bool, colour: &str, width: f32) -> Option<String> {
    let body = &svg[svg.find("<svg")?..];
    let inner = &body[body.find('>')? + 1..body.rfind("</svg>")?];
    let mut out = if stroke {
        let unit = set_box.split_whitespace().nth(2).and_then(|w| w.parse::<f32>().ok()).unwrap_or(24.0) / 24.0;
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{set_box}" fill="none" stroke="{colour}" stroke-width="{}" stroke-linecap="square" stroke-linejoin="miter">"#, width * unit)
    } else {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{set_box}" fill="{colour}">"#)
    };
    let mut rest = inner;
    let mut css = false;
    while let Some(lt) = rest.find('<') {
        out.push_str(&if css { css_block(&rest[..lt], stroke, colour) } else { rest[..lt].to_string() });
        rest = &rest[lt..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = &after[after.find("-->")? + 3..];
            continue;
        }
        let gt = rest.find('>')?;
        css = rest.starts_with("<style") && !rest[..gt].ends_with('/');
        out.push_str(&tag(&rest[..=gt], stroke, colour));
        rest = &rest[gt + 1..];
    }
    out.push_str(rest);
    out.push_str("</svg>");
    Some(out)
}

/// One tag with its colours set to `colour` (`none` stays) and, for line art, without its own stroke settings.
fn tag(t: &str, stroke: bool, colour: &str) -> String {
    if t.starts_with("</") {
        return t.to_string();
    }
    let close = if t.ends_with("/>") { "/>" } else { ">" };
    let body = &t[1..t.len() - close.len()];
    let name_end = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
    let mut out = format!("<{}", &body[..name_end]);
    let mut rest = &body[name_end..];
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else { break };
        let Some(end) = after[1..].find(q) else { break };
        let value = &after[1..end + 1];
        rest = &after[end + 2..];
        match key {
            "stroke-width" | "stroke-linecap" | "stroke-linejoin" if stroke => {}
            "fill" | "stroke" | "color" if value != "none" => out.push_str(&format!(r#" {key}="{colour}""#)),
            "style" => out.push_str(&format!(r#" style="{}""#, css_rules(value, stroke, colour))),
            _ => out.push_str(&format!(r#" {key}="{value}""#)),
        }
    }
    out.push_str(close);
    out
}

/// A stylesheet with every rule's declarations restyled as `css_rules` does.
fn css_block(text: &str, stroke: bool, colour: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let (Some(a), Some(b)) = (rest.find('{'), rest.find('}')) {
        if b < a {
            break;
        }
        out.push_str(&format!("{}{{{}}}", &rest[..a], css_rules(&rest[a + 1..b], stroke, colour)));
        rest = &rest[b + 1..];
    }
    out + rest
}

/// CSS declarations with their colours set to `colour` (`none` stays) and, for line art, without stroke settings.
fn css_rules(decls: &str, stroke: bool, colour: &str) -> String {
    let kept = decls.split(';').filter_map(|d| {
        let (k, v) = d.split_once(':')?;
        let (k, v) = (k.trim(), v.trim());
        match k {
            "stroke-width" | "stroke-linecap" | "stroke-linejoin" if stroke => None,
            "fill" | "stroke" | "color" if v != "none" => Some(format!("{k}:{colour}")),
            _ => Some(format!("{k}:{v}")),
        }
    });
    kept.collect::<Vec<_>>().join(";")
}

/// A JSON value, enough for the catalogue and a package.json.
#[derive(Debug, PartialEq)]
pub enum Json {
    Str(String),
    Num(f64),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
    /// true, false or null.
    Word,
}

impl Json {
    pub fn parse(text: &str) -> Option<Json> {
        let mut p = Parser { s: text.as_bytes(), i: 0 };
        let v = p.value()?;
        p.ws();
        (p.i == p.s.len()).then_some(v)
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(o) => o.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        if let Json::Str(s) = self { Some(s) } else { None }
    }

    pub fn num(&self) -> Option<f64> {
        if let Json::Num(n) = self { Some(*n) } else { None }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        self.ws();
        let hit = self.s.get(self.i) == Some(&b);
        self.i += hit as usize;
        hit
    }

    /// `[a, b]` or `{"k": v}`: the items after the opening bracket, up to `end`.
    fn items<T>(&mut self, end: u8, mut item: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let mut out = Vec::new();
        if self.eat(end) {
            return Some(out);
        }
        loop {
            out.push(item(self)?);
            if self.eat(end) {
                return Some(out);
            }
            if !self.eat(b',') {
                return None;
            }
        }
    }

    fn value(&mut self) -> Option<Json> {
        self.ws();
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                self.items(b'}', |p| {
                    let k = p.string()?;
                    p.eat(b':').then_some(())?;
                    Some((k, p.value()?))
                })
                .map(Json::Obj)
            }
            b'[' => {
                self.i += 1;
                self.items(b']', Self::value).map(Json::Arr)
            }
            b'"' => self.string().map(Json::Str),
            _ => {
                let start = self.i;
                while self.s.get(self.i).is_some_and(|b| b.is_ascii_alphanumeric() || b"+-.".contains(b)) {
                    self.i += 1;
                }
                let word = std::str::from_utf8(&self.s[start..self.i]).ok()?;
                match word {
                    "true" | "false" | "null" => Some(Json::Word),
                    _ => word.parse().ok().map(Json::Num),
                }
            }
        }
    }

    fn string(&mut self) -> Option<String> {
        self.ws();
        if self.s.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let b = *self.s.get(self.i)?;
            self.i += 1;
            match b {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    let c = match e {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'u' => {
                            let hex = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
                            self.i += 4;
                            char::from_u32(u32::from_str_radix(hex, 16).ok()?).unwrap_or('\u{fffd}')
                        }
                        other => other as char,
                    };
                    out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
                _ => out.push(b),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalogue_maps_every_set() {
        let sets = catalog();
        assert!(sets.len() >= 3);
        for s in sets {
            assert!(s.url.starts_with("https://"), "{}", s.id);
            assert!(s.integrity.starts_with("sha512-"), "{}", s.id);
            assert!(!s.look.is_empty() && !s.look_fr.is_empty(), "{}", s.id);
            assert!(s.source("recycle-empty").is_some(), "{}", s.id);
            assert!(s.source("recycle-full").is_some(), "{} has no bin at all", s.id);
            assert!(s.map.iter().all(|(_, f)| !f.contains("..") && !f.starts_with('/')), "{}", s.id);
        }
    }

    #[test]
    fn a_missing_full_bin_takes_the_empty_one() {
        let set = |map: &[(&str, &str)]| Set {
            map: map.iter().map(|&(k, v)| (k.into(), v.into())).collect(),
            ..parse_catalog(include_str!("../../arasaka/icon-sets/catalog.json")).remove(0)
        };
        let s = set(&[("recycle-empty", "trash.svg"), ("lock", "lock.svg")]);
        assert_eq!(s.source("recycle-full"), Some("trash.svg"));
        assert_eq!(s.source("lock"), Some("lock.svg"));
        assert_eq!(s.source("mail"), None);
        let s = set(&[("recycle-empty", "trash.svg"), ("recycle-full", "trash-x.svg")]);
        assert_eq!(s.source("recycle-full"), Some("trash-x.svg"));
    }

    #[test]
    fn json_reads_the_catalogue_shape() {
        let j = Json::parse(r#" { "a": "x\"yé", "n": -1.5e1, "l": [true, null, {}], "o": {"k": "v"} } "#).unwrap();
        assert_eq!(j.get("a").and_then(Json::str), Some("x\"yé"));
        assert_eq!(j.get("n").and_then(Json::num), Some(-15.0));
        assert_eq!(j.get("l"), Some(&Json::Arr(vec![Json::Word, Json::Word, Json::Obj(vec![])])));
        assert_eq!(j.get("o").and_then(|o| o.get("k")).and_then(Json::str), Some("v"));
        assert_eq!(Json::parse("{\"a\": 1,}"), None);
        assert_eq!(Json::parse("[1] x"), None);
    }

    #[test]
    fn line_art_is_stroked_the_arasaka_way() {
        let iconoir = r##"<?xml version="1.0"?><svg width="24px" viewBox="0 0 24 24" stroke-width="1.5" fill="none" xmlns="http://www.w3.org/2000/svg" color="#000"><!-- a <b> --><path d="M3 3h18" stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"></path><path stroke="none" d="M0 0h24v24H0z" fill="none"/></svg>"##;
        let out = restyle(iconoir, "0 0 24 24", true, "#e8e8e8", 1.6).unwrap();
        assert_eq!(
            out,
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#e8e8e8" stroke-width="1.6" stroke-linecap="square" stroke-linejoin="miter"><path d="M3 3h18" stroke="#e8e8e8"></path><path stroke="none" d="M0 0h24v24H0z" fill="none"/></svg>"##
        );
    }

    #[test]
    fn filled_shapes_are_recoloured_in_their_own_box() {
        let material = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 -960 960 960"><path d="M80-80v-680h60z" fill='#000'/></svg>"#;
        let out = restyle(material, "0 -960 960 960", false, "#e0142f", 1.6).unwrap();
        assert_eq!(out, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 -960 960 960" fill="#e0142f"><path d="M80-80v-680h60z" fill="#e0142f"/></svg>"##);
        assert_eq!(restyle("not an svg", "0 0 24 24", false, "#fff", 1.0), None);
        let styled = r#"<svg viewBox="0 0 16 16"><style>.a{fill:#000;opacity:.5}.b{fill: none}</style><path class="a" style="fill:#123; stroke-width:2"/></svg>"#;
        let out = restyle(styled, "0 0 16 16", false, "#fff", 1.6).unwrap();
        assert!(out.contains("<style>.a{fill:#fff;opacity:.5}.b{fill:none}</style>"), "{out}");
        assert!(out.contains(r#"style="fill:#fff;stroke-width:2""#), "{out}");
        let line = restyle(styled, "0 0 24 24", true, "#fff", 1.6).unwrap();
        assert!(line.contains(r#"style="fill:#fff""#), "{line}");
    }
}
