//! The configurability standard's checks over the source tree: design values come from the token table, and every
//! token is read somewhere.
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}};
use winrust_common::theme::TOKS;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn rs_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).flat_map(|p| if p.is_dir() { rs_files(&p) } else if p.extension().is_some_and(|x| x == "rs") { vec![p] } else { vec![] }).collect();
    v.sort();
    v
}

/// The modules that draw nothing: binary formats (zip, `$I`, SMBIOS, DXGI, ETW), system queries and units. Their
/// numbers are offsets, sizes and API values, not design. Each is a file or a folder of that name.
const NOT_DRAWING: [&str; 31] = [
    "arasaka/shell/src/cpu_temp",
    "arasaka/shell/src/nvidia",
    "arasaka/shell/src/park",
    "arasaka/shell/src/winmenu",
    "plugins/rust-explorer/src/zipx",
    "plugins/rust-explorer/src/mount",
    "plugins/rust-explorer/src/ns",
    "plugins/rust-explorer/src/jobs",
    "plugins/rust-explorer/src/power",
    "plugins/rust-explorer/src/watch",
    "plugins/rtaskmgr-win32/src/boost",
    "plugins/rtaskmgr-win32/src/data",
    "plugins/rtaskmgr-win32/src/gpu",
    "plugins/rtaskmgr-win32/src/hw",
    "plugins/rtaskmgr-win32/src/net",
    "plugins/rtaskmgr-win32/src/perf",
    "plugins/rtaskmgr-win32/src/res",
    "plugins/rtaskmgr-win32/src/startup",
    "plugins/rtaskmgr-win32/src/suspect",
    "plugins/rtaskmgr-win32/src/sys",
    "plugins/rust-settings/src/audio",
    "plugins/rust-settings/src/bt",
    "plugins/rust-settings/src/display",
    "plugins/rust-settings/src/ext",
    "plugins/rust-settings/src/hotspot",
    "plugins/rust-settings/src/menu",
    "plugins/rust-settings/src/net",
    "plugins/rust-settings/src/power",
    "plugins/rust-settings/src/sys",
    "plugins/rust-settings/src/wifi",
    "plugins/rust-settings/src/wu",
];

fn draws_nothing(file: &str) -> bool {
    NOT_DRAWING.iter().any(|m| file.strip_prefix(m).is_some_and(|r| r == ".rs" || r.starts_with('/')))
}

fn rel(p: &Path) -> String {
    p.strip_prefix(root()).unwrap().to_string_lossy().replace('\\', "/")
}

/// The drawing code the ratchet watches. A `bench.rs` holds the render bench's fixed data, `film.rs` what it records
/// and `*tests.rs` tests, not drawing code.
fn drawing_files() -> Vec<PathBuf> {
    let r = root();
    let mut v = Vec::new();
    for d in ["arasaka/shell/src", "arasaka/ui/src", "plugins/rust-explorer/src", "plugins/rtaskmgr-win32/src", "plugins/rust-settings/src"] {
        v.extend(rs_files(&r.join(d)).into_iter().filter(|p| !p.ends_with("bench.rs") && !p.ends_with("film.rs") && !p.file_stem().is_some_and(|s| s.to_string_lossy().ends_with("tests")) && !draws_nothing(&rel(p))));
    }
    for f in ["common/src/caption.rs", "common/src/look.rs", "plugins/topbar/src/settings.rs", "plugins/topbar/src/studio.rs"] {
        v.push(r.join(f));
    }
    v
}

/// The code alone: comments, strings and chars blanked, `#[cfg(test)]` items dropped.
fn code(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        let rest = &src[i..];
        if rest.starts_with("//") {
            i += rest.find('\n').unwrap_or(rest.len());
        } else if rest.starts_with("/*") {
            i += rest.find("*/").map_or(rest.len(), |k| k + 2);
        } else if rest.starts_with("#[cfg(test)]") {
            // the item it marks: up to its closing brace, or its semicolon
            let mut depth = 0;
            let mut k = "#[cfg(test)]".len();
            while i + k < b.len() {
                match b[i + k] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            k += 1;
                            break;
                        }
                    }
                    b';' if depth == 0 => {
                        k += 1;
                        break;
                    }
                    _ => {}
                }
                k += 1;
            }
            i += k;
        } else if rest.starts_with("r#\"") || rest.starts_with("r\"") {
            let hashes = rest[1..].find('"').unwrap();
            let close = format!("\"{}", "#".repeat(hashes));
            i += 2 + hashes + rest[2 + hashes..].find(&close).map_or(rest.len(), |k| k + close.len());
            out.push_str("\"\"");
        } else if b[i] == b'"' {
            let mut k = 1;
            while i + k < b.len() && b[i + k] != b'"' {
                k += if b[i + k] == b'\\' { 2 } else { 1 };
            }
            i += k + 1;
            out.push_str("\"\"");
        } else if b[i] == b'\'' && (rest[1..].starts_with('\\') || rest[1..].chars().nth(1) == Some('\'')) {
            // a char, not a lifetime
            i += rest[1..].find('\'').map_or(1, |k| k + 2);
            if rest[1..].starts_with("\\'") {
                i += 1;
            }
            out.push_str("' '");
        } else {
            let c = rest.chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

const ALLOWED: [f64; 7] = [0.0, 1.0, 2.0, -1.0, 0.5, 255.0, 1000.0];

/// The design literals in `src`: numbers off the allow-list, colours as `0xRRGGBB` and `rgb(...)`. Message, timer and
/// key constants are Win32's, and other hex numbers are its flags and masks.
fn literals(src: &str) -> usize {
    let mut n = 0;
    for line in code(src).lines() {
        let t = line.trim_start();
        if ["const WM_", "const T_", "const VK_", "pub const WM_", "pub const T_", "pub(crate) const T_"].iter().any(|p| t.starts_with(p)) {
            continue;
        }
        let b = line.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
            if b[i..].starts_with(b"rgb(") && (i == 0 || !word(b[i - 1])) {
                n += 1;
                i += line[i..].find(')').unwrap_or(line.len() - i);
                continue;
            }
            if !b[i].is_ascii_digit() || (i > 0 && (word(b[i - 1]) || b[i - 1] == b'.')) {
                i += 1;
                continue;
            }
            let start = i;
            if b[i..].starts_with(b"0x") {
                i += 2;
                while i < b.len() && (b[i].is_ascii_hexdigit() || b[i] == b'_') {
                    i += 1;
                }
                let digits = line[start + 2..i].replace('_', "");
                n += (digits.len() == 6) as usize;
            } else {
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'_' || (b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) || ((b[i] == b'e' || b[i] == b'E') && b.get(i + 1).is_some_and(|c| c.is_ascii_digit() || *c == b'-'))) {
                    i += 1;
                }
                let v: f64 = line[start..i].replace('_', "").parse().unwrap_or(f64::NAN);
                let v = if start > 0 && line[..start].trim_end().ends_with('-') { -v } else { v };
                n += !ALLOWED.contains(&v) as usize;
            }
            while i < b.len() && word(b[i]) {
                i += 1; // a type suffix
            }
        }
    }
    n
}

fn baseline_path() -> PathBuf {
    root().join("tools/literal-baseline.txt")
}

fn read_baseline() -> BTreeMap<String, usize> {
    fs::read_to_string(baseline_path()).unwrap_or_default().lines().filter_map(|l| l.rsplit_once('\t')).filter_map(|(f, n)| Some((f.to_string(), n.parse().ok()?))).collect()
}

#[test]
fn no_design_literals() {
    let now: BTreeMap<String, usize> = drawing_files().iter().map(|p| (rel(p), literals(&fs::read_to_string(p).unwrap()))).collect();
    let base = read_baseline();
    println!("design literals: {} now, {} in the baseline", now.values().sum::<usize>(), base.values().sum::<usize>());
    let grown: Vec<String> = now.iter().filter(|(f, n)| base.get(*f).is_none_or(|b| *n > b)).map(|(f, n)| format!("{f}: {n} (was {})", base.get(f).map_or("none".into(), |b| b.to_string()))).collect();
    if std::env::var_os("UPDATE_BASELINE").is_some() {
        let lower: BTreeMap<&String, usize> = now.iter().map(|(f, n)| (f, base.get(f).map_or(*n, |b| (*b).min(*n)))).collect();
        let text: String = lower.iter().map(|(f, n)| format!("{f}\t{n}\n")).collect();
        let total: usize = lower.values().sum();
        fs::write(baseline_path(), format!("# design literals per drawing file, may only go down; total {total}\n{text}")).unwrap();
    }
    assert!(grown.is_empty(), "design literals grew, take them from the token table:\n{}", grown.join("\n"));
}

#[test]
fn no_text_is_encoded_twice() {
    // UTF-8 read as Windows-1252 and saved again: "é" turns into U+00C3 U+00A9, "·" into U+00C2 U+00B7
    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for p in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            let name = p.file_name().unwrap_or_default();
            if p.is_dir() && name != "target" && name != ".git" {
                sources(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut all = Vec::new();
    sources(&root(), &mut all);
    for d in ["arasaka/shell/src", "plugins/rust-explorer/src", "plugins/rust-settings/src", "common/src/theme"] {
        assert!(all.iter().any(|p| p.starts_with(root().join(d))), "{d} is searched");
    }
    let twice: Vec<String> = all.iter().filter(|p| fs::read_to_string(p).unwrap().contains(['\u{C3}', '\u{C2}'])).map(|p| rel(p)).collect();
    assert!(twice.is_empty(), "text encoded twice in {twice:?}");
}

#[test]
fn the_modules_left_out_draw_nothing() {
    const DRAWING: [&str; 10] = ["FillRect", "DrawText", "TextOut", "CreateFont", "BitBlt", "SetTextColor", "CreateSolidBrush", "look::", "pal()", "Gdip"];
    for f in NOT_DRAWING {
        let mut files = rs_files(&root().join(f));
        files.extend(Some(root().join(format!("{f}.rs"))).filter(|p| p.is_file()));
        assert!(!files.is_empty(), "{f} is gone");
        let src: String = files.iter().map(|p| code(&fs::read_to_string(p).unwrap())).collect();
        let drawn: Vec<&str> = DRAWING.into_iter().filter(|d| src.contains(d)).collect();
        assert!(drawn.is_empty(), "{f} draws ({drawn:?}): its design values belong to the ratchet");
    }
}

#[test]
fn every_token_has_a_reader() {
    let r = root();
    let mut src = String::new();
    for d in ["common/src", "arasaka/shell/src", "arasaka/ui/src"] {
        for p in rs_files(&r.join(d)) {
            let text = fs::read_to_string(&p).unwrap().replace("\r\n", "\n");
            // the table declares the tokens: a reader is anything else
            let text = match (text.find("tokens! {"), p.ends_with("theme.rs")) {
                (Some(a), true) => format!("{}{}", &text[..a], &text[a + text[a..].find("\n}\n").unwrap()..]),
                _ => text,
            };
            src.push_str(&code(&text));
        }
    }
    let unread: Vec<&str> = TOKS.iter().zip(winrust_common::theme::Tok::ALL).filter(|(_, t)| !src.contains(&format!("Tok::{t:?}"))).map(|(s, _)| s.key).collect();
    assert!(unread.is_empty(), "tokens nothing reads: {unread:?}");
}

#[test]
fn the_literal_scan_sees_what_it_should() {
    assert_eq!(literals("let a = 12.0 + x.3 + 1 + 0.5 + 255; // 99\nlet s = \"42\";"), 1);
    assert_eq!(literals("const WM_X: u32 = 0x8001;\nconst C: u32 = 0xE0142F;\nlet c = rgb(1, 2, 3);"), 2);
    assert_eq!(literals("#[cfg(test)]\nmod tests { fn f() { 77 } }\nlet b = -3i32 + 1e3;"), 1);
}
