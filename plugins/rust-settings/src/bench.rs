//! The settings app on the render bench (tools/render-bench), with `ARASAKA_BENCH` set:
//!   rust-settings --snapshot <dir>
//! opens hidden on fixed pages, one per kind of page (displays, sound, network, apps, personalization, about), with every
//! kind of row, and the overview, and writes each page without touching the machine's settings. Not drawing code.
use super::*;

/// Two screens side by side, the main one on the left.
pub fn layout() -> Vec<display::Mon> {
    vec![display::Mon { x: 0, y: 0, w: 2560, h: 1440, primary: true }, display::Mon { x: 2560, y: 180, w: 1920, h: 1080, primary: false }]
}

/// A switch's state on the bench.
pub fn on() -> Option<bool> {
    Some(true)
}

fn off() -> Option<bool> {
    Some(false)
}

/// The real pages, the ones the bench writes with fixed rows.
pub fn pages() -> Vec<Page> {
    let head = |s: &str| Row::Header(s.into());
    let mut pages = super::pages();
    let adapter = net::Adapter {
        name: "Ethernet".into(),
        desc: "Arasaka 2.5GbE Controller".into(),
        guid: String::new(),
        if_index: 0,
        ipv6_if_index: 0,
        wifi: false,
        up: true,
        speed: 2_500_000_000,
        ipv4: vec![("192.168.1.24".parse().unwrap(), 24)],
        ipv6: vec![],
        gateway: vec!["192.168.1.1".into()],
        dns: vec!["192.168.1.1".into()],
        static_dns: vec![],
        mac: "00-1A-2B-3C-4D-5E".into(),
        traffic: (4_831_838_208, 1_073_741_824),
        dhcp: true,
        internet: Some(true),
    };
    let wifi = |ssid: &str, quality, connected| Row::Wifi(wifi::Net { ssid: ssid.into(), raw: ssid.as_bytes().to_vec(), quality, connected, profile: connected.then(|| ssid.into()), sec: None, eap: None, iface: Default::default() }, if connected { t!("Подключено", "Connected", fr: "Connecté", ja: "接続済み", pt: "Conectado", zh: "已连接") } else { "" }.into());
    pages[0].rows = vec![
        head(t!("Дисплеи", "Displays", fr: "Écrans", ja: "ディスプレイ", pt: "Telas", zh: "显示器")),
        Row::Arrange(0),
        Row::Arrange(1),
        Row::Arrange(2),
        Row::Arrange(3),
        Row::Cycle(t!("Разрешение", "Resolution", fr: "Résolution", ja: "解像度", pt: "Resolução", zh: "分辨率").into(), || "2560 × 1440".into(), Op::Nop),
        Row::Cycle(t!("Частота обновления", "Refresh rate", fr: "Fréquence d'actualisation", ja: "リフレッシュ レート", pt: "Taxa de atualização", zh: "刷新率").into(), || "144 Hz".into(), Op::Nop),
        Row::Switch("HDR".into(), off, Op::Nop),
    ];
    pages[1].rows = vec![
        head(t!("Вывод", "Output", fr: "Sortie", ja: "出力", pt: "Saída", zh: "输出")),
        Row::Cycle(t!("Устройство вывода", "Output device", fr: "Périphérique de sortie", ja: "出力デバイス", pt: "Dispositivo de saída", zh: "输出设备").into(), || "Kiroshi Audio Pro (USB)".into(), Op::Nop),
        Row::Slider(t!("Громкость", "Volume", fr: "Volume", ja: "音量", pt: "Volume", zh: "音量").into(), Dial::Sound(audio::Src::Out)),
        Row::Switch(t!("Без звука", "Mute", fr: "Muet", ja: "ミュート", pt: "Silenciar", zh: "静音").into(), off, Op::Nop),
        head(t!("Громкость приложений", "Volume per app", fr: "Volume par application", ja: "アプリごとの音量", pt: "Volume por app", zh: "应用音量")),
        Row::Slider("Arasaka Media Player - lecture d'une très longue liste".into(), Dial::Sound(audio::Src::Mic)),
    ];
    pages[NET_PAGE].rows = vec![
        head("Ethernet"),
        Row::Adapter(adapter, false),
        head("Wi-Fi"),
        Row::Switch("Wi-Fi".into(), on, Op::Nop),
        wifi("Arasaka-5G", 92, true),
        wifi("Night City Free Wi-Fi", 48, false),
        wifi("Kang Tao", 12, false),
    ];
    let app = |name: &str, version: &str, kb: u32, date: &str| crate::ext::App { name: name.into(), search_name: name.to_lowercase(), version: version.into(), uninstall: String::new(), date: date.into(), kb, location: String::new(), icon: None };
    pages[APPS_PAGE].rows = [app("Arasaka Sync", "4.2.1", 131_482, "20261002"), app("Kiroshi Optics Calibration Suite for Night City Mercenaries", "1.0", 2_150, ""), app("Militech Arsenal", "12.0", 3_565_158, "20260618")]
        .iter()
        .map(|a| Row::Item(a.name.clone(), app_info(a), Cmd::Uninstall(String::new(), None)))
        .collect();
    pages[PERSONAL_PAGE].rows = vec![
        head(t!("Оформление", "Appearance", fr: "Apparence", ja: "外観", pt: "Aparência", zh: "外观")),
        Row::Switch(t!("Тёмная тема для приложений", "Dark theme for apps", fr: "Thème sombre pour les applications", ja: "アプリのダーク テーマ", pt: "Tema escuro para apps", zh: "应用深色主题").into(), on, Op::Nop),
        Row::Switch(t!("Эффекты прозрачности", "Transparency effects", fr: "Effets de transparence", ja: "透明効果", pt: "Efeitos de transparência", zh: "透明效果").into(), off, Op::Nop),
        Row::Menu(menu::Entry { name: "Arasaka Shell Extension".into(), subtitle: "ArasakaOS".into(), clsid: String::new(), on: true, details: vec![] }),
    ];
    pages[ABOUT_PAGE].rows = vec![
        head(t!("Устройство", "Device", fr: "Appareil", ja: "デバイス", pt: "Dispositivo", zh: "设备")),
        Row::Info(t!("Имя компьютера", "Computer name", fr: "Nom de l'ordinateur", ja: "コンピューター名", pt: "Nome do computador", zh: "计算机名").into(), "ARASAKA-TOWER".into()),
        Row::Info(t!("Оперативная память", "Memory", fr: "Mémoire", ja: "メモリ", pt: "Memória", zh: "内存").into(), "32,0 GB".into()),
    ];
    pages
}

/// Each page of `pages()`, hidden, written to `out`.
pub unsafe fn shoot(hwnd: HWND, out: &str) {
    unsafe {
        winrust_common::bench::lay_out(hwnd);
        let settle = || winrust_common::bench::settle(std::time::Duration::from_millis(200), std::time::Duration::from_secs(4));
        settle();
        winrust_common::bench::shoot(hwnd, out, "settings-app-overview");
        for (i, name) in [(0, "display"), (1, "sound"), (NET_PAGE, "network"), (APPS_PAGE, "apps"), (PERSONAL_PAGE, "personalization"), (ABOUT_PAGE, "about")] {
            APP.with_borrow_mut(|a| (a.home, a.page, a.scroll, a.hover) = (false, i, 0, None));
            settle();
            winrust_common::bench::shoot(hwnd, out, &format!("settings-app-{name}"));
        }
    }
}
