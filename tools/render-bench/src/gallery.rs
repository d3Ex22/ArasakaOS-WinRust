//! out/index.html: one static page over every render, filtered by group, family, element, side, glass, palette,
//! tone, state, scale and status, each render beside its baseline and its diff, with the mockup page of its element.
use crate::{
    Ran,
    checks::{Report, Status},
};
use std::{collections::BTreeMap, fmt::Write, path::Path};

/// The element a surface shows, as the theme names them.
fn element(s: &str) -> &'static str {
    let head = s.trim_start_matches("film-").split('-').next().unwrap_or(s);
    match head {
        "desk" => "desk",
        "dock" => "dock",
        "tray" => "status-bar",
        "start" => "start",
        "fly" => "flyouts",
        "menu" | "rail" => "menus",
        "switch" => "alt-tab",
        "peek" => "peek",
        "osd" => "osd",
        "toast" => "toasts",
        "rename" => "prompt",
        "hint" => "reveal-hint",
        _ => "other",
    }
}

fn state(s: &str) -> String {
    if let Some(f) = s.strip_prefix("film-") {
        return format!("film {}", f.split_once('-').map_or(f, |x| x.1));
    }
    match s.split_once('-') {
        Some((_, rest)) if rest.trim_start_matches('-').parse::<i64>().is_ok() => "other screen".into(),
        Some((_, rest)) => rest.into(),
        None => "rest".into(),
    }
}

fn mockup(e: &str) -> Option<&'static str> {
    Some(match e {
        "dock" | "peek" | "alt-tab" | "reveal-hint" => "dock.html",
        "status-bar" | "osd" | "toasts" => "bars.html",
        "desk" | "prompt" => "desktop.html",
        "start" | "flyouts" | "menus" => "start-flyouts.html",
        _ => return None,
    })
}

fn js(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '<' => o.push_str("\\u003c"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn write(bench: &Path, out: &Path, ran: &[Ran], report: &Report) {
    let maquettes = bench.join(r"..\..\..\ArasakaOS-maquettes");
    // absolute links: the gallery may be written outside the bench (`--out`)
    let file = |p: &Path| format!("file:///{}", p.to_string_lossy().replace('\\', "/"));
    let tags: BTreeMap<&str, &BTreeMap<&'static str, String>> = ran.iter().map(|r| (r.job.id.as_str(), &r.job.tags)).collect();
    let mut data = String::from("[");
    for r in &report.renders {
        let e = element(&r.surface);
        let mut t = tags.get(r.run.as_str()).map(|t| (*t).clone()).unwrap_or_default();
        t.insert("element", e.into());
        t.insert("state", state(&r.surface));
        t.insert(
            "status",
            match r.status {
                Status::Same => "same",
                Status::Changed(_) => "changed",
                Status::New => "new",
                Status::Measured => "measured",
            }
            .into(),
        );
        let t: Vec<String> = t.iter().map(|(k, v)| format!("{}:{}", js(k), js(v))).collect();
        let f: Vec<String> = r.findings.iter().map(|f| js(f)).collect();
        let m = mockup(e).filter(|m| maquettes.join(m).exists()).map_or("null".into(), |m| js(&file(&maquettes.join(m))));
        let diff = out.join("diff").join(&r.run).join(format!("{}.png", r.surface)).exists();
        let _ = write!(
            data,
            "{{r:{},s:{},t:{{{}}},f:[{}],b:{},d:{},m:{m}}},\n",
            js(&r.run),
            js(&r.surface),
            t.join(","),
            f.join(","),
            r.base.as_ref().map_or("null".into(), |b| js(&file(&bench.join(format!(r"baseline\blobs\{b}.png"))))),
            diff
        );
    }
    data.push(']');
    let mut kinds: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for f in &report.findings {
        kinds.entry(f.kind).or_default().push(format!("{} · {} · {}", f.run, f.surface, f.detail));
    }
    let mut summary = String::new();
    let failed = ran.iter().filter(|r| r.error.is_some()).count();
    let secs: f32 = ran.iter().map(|r| r.secs).sum();
    let _ = write!(summary, "<p>{} runs ({failed} failed, {:.1} s per run on average), {} renders.</p>", ran.len(), secs / ran.len().max(1) as f32, report.renders.len());
    for (k, v) in &kinds {
        let _ = write!(summary, "<details><summary>{k}: {}</summary><pre>{}</pre></details>", v.len(), esc(&v.iter().take(2000).cloned().collect::<Vec<_>>().join("\n")));
    }
    if !report.glass.is_empty() {
        let _ = write!(summary, "<details><summary>glass measures: {} settings</summary><pre>{}</pre></details>", report.glass.len(), esc(&report.glass.join("\n")));
    }
    let page = PAGE.replace("/*DATA*/", &data).replace("<!--SUMMARY-->", &summary);
    let _ = std::fs::write(out.join("index.html"), page);
}

const PAGE: &str = r##"<!DOCTYPE html>
<html lang="fr"><head><meta charset="utf-8"><title>ArasakaOS render bench</title>
<style>
:root{--bg:#0d0d10;--panel:#17171c;--line:#2c2c34;--text:#e9e5dc;--dim:#9a968f;--red:#e0142f;--cyan:#20d6f0;--ok:#30d158;--warn:#ffb020}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:14px/1.4 "Segoe UI",system-ui,sans-serif}
header{padding:16px 24px;border-bottom:1px solid var(--line)}h1{margin:0 0 8px;font-size:20px;letter-spacing:.08em;text-transform:uppercase}
details{margin:4px 0}summary{cursor:pointer;color:var(--cyan)}pre{max-height:320px;overflow:auto;background:var(--panel);padding:8px;font-size:12px;white-space:pre-wrap}
#filters{display:flex;flex-wrap:wrap;gap:8px;padding:12px 24px;position:sticky;top:0;background:var(--bg);border-bottom:1px solid var(--line);z-index:2}
#filters label{display:flex;flex-direction:column;font-size:11px;color:var(--dim);text-transform:uppercase;letter-spacing:.06em}
select,input{background:var(--panel);color:var(--text);border:1px solid var(--line);padding:4px 6px;font:inherit}
#grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(300px,1fr));gap:12px;padding:16px 24px}
.card{background:var(--panel);border:1px solid var(--line);cursor:pointer;display:flex;flex-direction:column}
.card:hover{border-color:var(--cyan)}.card .img{height:180px;display:flex;align-items:center;justify-content:center;background:#5c5c62 repeating-conic-gradient(#55555b 0 25%,#626268 0 50%) 0 0/16px 16px;overflow:hidden}
.card img{max-width:100%;max-height:180px}.card .cap{padding:6px 8px;font-size:12px}.cap b{display:block;overflow-wrap:anywhere}
.badge{display:inline-block;padding:0 6px;margin:2px 4px 0 0;font-size:11px;border:1px solid var(--line)}
.same{color:var(--ok)}.changed{color:var(--red);border-color:var(--red)}.new{color:var(--warn)}.measured{color:var(--dim)}.find{color:var(--warn);border-color:var(--warn)}
#pager{padding:0 24px 24px;color:var(--dim)}#pager button{background:var(--panel);color:var(--text);border:1px solid var(--line);padding:4px 10px;cursor:pointer}
#modal{display:none;position:fixed;inset:0;background:rgba(0,0,0,.88);z-index:5;overflow:auto;padding:24px}
#modal .cols{display:grid;grid-template-columns:repeat(3,1fr);gap:12px}#modal figure{margin:0}#modal figcaption{color:var(--dim);font-size:12px;margin-bottom:4px;text-transform:uppercase}
#modal .pic{background:#5c5c62 repeating-conic-gradient(#55555b 0 25%,#626268 0 50%) 0 0/16px 16px}#modal img{max-width:100%;display:block;image-rendering:pixelated}
#modal a{color:var(--cyan)}#close{float:right;font-size:20px;cursor:pointer}
</style></head><body>
<header><h1>ArasakaOS render bench</h1><!--SUMMARY--></header>
<div id="filters"></div><div id="grid"></div><div id="pager"></div>
<div id="modal"><span id="close">✕</span><div id="mbody"></div></div>
<script>
const R=/*DATA*/;
const KEYS=["group","element","state","family","side","glass","palette","tone","dpi","screens","status","option","value","wall","lang"];
const sel={};let page=0;const PER=60;
const f=document.getElementById("filters");
for(const k of KEYS){const vals=[...new Set(R.map(r=>r.t[k]).filter(v=>v!==undefined))].sort();if(vals.length<2)continue;
 const l=document.createElement("label");l.textContent=k;const s=document.createElement("select");s.innerHTML='<option value="">all</option>'+vals.map(v=>`<option>${v}</option>`).join("");
 s.onchange=()=>{sel[k]=s.value;page=0;draw()};l.appendChild(s);f.appendChild(l);}
const q=document.createElement("label");q.innerHTML='search<input id="q" placeholder="run or surface">';f.appendChild(q);
const fo=document.createElement("label");fo.innerHTML='findings<select id="fo"><option value="">all</option><option value="1">with findings</option></select>';f.appendChild(fo);
document.getElementById("q").oninput=()=>{page=0;draw()};document.getElementById("fo").onchange=()=>{page=0;draw()};
function shown(){const t=document.getElementById("q").value.toLowerCase(),only=document.getElementById("fo").value;
 return R.filter(r=>KEYS.every(k=>!sel[k]||r.t[k]===sel[k])&&(!t||(r.r+" "+r.s).toLowerCase().includes(t))&&(!only||r.f.length))}
function draw(){const v=shown(),g=document.getElementById("grid");g.innerHTML="";
 for(const r of v.slice(page*PER,(page+1)*PER)){const c=document.createElement("div");c.className="card";
  c.innerHTML=`<div class="img"><img loading="lazy" src="runs/${r.r}/${r.s}.png"></div><div class="cap"><b>${r.s}</b>${r.r}<br><span class="badge ${r.t.status}">${r.t.status}</span>${r.f.length?`<span class="badge find">${r.f.length} finding${r.f.length>1?"s":""}</span>`:""}</div>`;
  c.onclick=()=>open_(r);g.appendChild(c);}
 const n=Math.ceil(v.length/PER),p=document.getElementById("pager");
 p.innerHTML=`${v.length} renders · page ${n?page+1:0} / ${n} <button id="pv">◀</button> <button id="nx">▶</button>`;
 document.getElementById("pv").onclick=()=>{if(page>0){page--;draw();scrollTo(0,0)}};document.getElementById("nx").onclick=()=>{if(page<n-1){page++;draw();scrollTo(0,0)}};}
function fig(t,src){return src?`<figure><figcaption>${t}</figcaption><div class="pic"><a href="${src}" target="_blank"><img src="${src}"></a></div></figure>`:`<figure><figcaption>${t}</figcaption><p>none</p></figure>`}
function open_(r){const m=document.getElementById("mbody");
 m.innerHTML=`<h2>${r.s} · ${r.r}</h2><p>${Object.entries(r.t).map(([k,v])=>`<span class="badge">${k}: ${v}</span>`).join("")}</p>`+
 (r.f.length?`<pre>${r.f.map(x=>x.replace(/&/g,"&amp;").replace(/</g,"&lt;")).join("\n")}</pre>`:"")+
 (r.m?`<p>Maquette : <a href="${r.m}" target="_blank">${r.m.split("/").pop()}</a></p>`:"")+
 `<div class="cols">${fig("baseline",r.b)}${fig("current","runs/"+r.r+"/"+r.s+".png")}${fig("diff",r.d?"diff/"+r.r+"/"+r.s+".png":null)}</div>`;
 document.getElementById("modal").style.display="block";}
document.getElementById("close").onclick=()=>document.getElementById("modal").style.display="none";
document.addEventListener("keydown",e=>{if(e.key==="Escape")document.getElementById("modal").style.display="none"});
draw();
</script></body></html>
"##;
