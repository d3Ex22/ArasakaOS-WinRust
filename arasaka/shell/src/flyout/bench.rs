//! The render bench's fixed panel rows. Not drawing code.
use super::{Foot, Kind, Row, Sheet, lang, t};
use winrust_common::calendar;

/// A panel on the render bench: the live sheet's frame with fixed rows, so that no network, device or notification of
/// the machine shows in its pictures.
pub fn sheet(kind: Kind, live: Sheet) -> Sheet {
    let row = |name: &str, tag: &str, current: bool| Row { name: name.into(), tag: tag.into(), current, ..Row::default() };
    let s = Sheet { switch: Some(true), note: None, ..live };
    match kind {
        Kind::Net => Sheet {
            status: "NC-NET-5G · WPA3 · 802.11ax · 1201 Mb/s".into(),
            rows: [("NC-NET-5G", 92, true), ("Afterlife Guest", 64, false), ("Militech Secure Uplink Relay", 40, false), ("Open Plaza", 22, false)]
                .map(|(n, q, on)| Row { signal: Some(q), tag: if on { t(lang::CONNECTED) } else if q < 30 { t(lang::OPEN_NETWORK) } else { String::new() }, ..row(n, "", on) })
                .into(),
            ..s
        },
        Kind::Sound => Sheet { status: "Haut-parleurs (Bench Audio)".into(), level: Some((64, false)), rows: vec![row("Haut-parleurs (Bench Audio)", "", true), row("Casque sans fil", "", false), row("Écran HDMI 2", "", false)], ..s },
        Kind::Bt => Sheet { status: t(lang::ONE_DEVICE), rows: vec![row("Casque sans fil", &t(lang::CONNECTED), true), row("Manette", "", false)], ..s },
        Kind::Cal => Sheet {
            switch: None,
            rows: vec![row("Compilation terminée en 2 min 14 s", "Terminal", false), row("Nouveau message de l'équipe de nuit, trois pièces jointes", "Messagerie", false)],
            feet: vec![(lang::CLEAR_ALL, Foot::Clear), (lang::SETTINGS, Foot::Open("ms-settings:notifications"))],
            ..s
        },
        Kind::Lang => Sheet {
            switch: None,
            rows: vec![Row { code: Some("FRA".into()), ..row("Français (France)", "AZERTY", true) }, Row { code: Some("ENG".into()), ..row("English (United States)", "US", false) }],
            ..s
        },
        Kind::Power => Sheet { switch: None, status: lang::fill(lang::UPTIME, calendar::hours(11_520_000)), ..s },
    }
}
