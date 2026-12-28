use crate::{app::*, data::*, ui::*};
use super::{SettingId, on_accent, setting_on, setting_text};

impl App {
    pub fn draw_insights(&self, g: &G, ui: &Ui, d: &Data, lay: &Lay) {
        let th = g.th;
        let mut y = lay.body.t + g.sp(&[S6]) - ui.scroll as i32;
        let w = (lay.body.w() - g.sp(&[S7, S4, S6])).min(g.px(900.0));
        g.clip(lay.body);
        for h in d.hints() {
            let th_h = g.wrap_h(&h, Font::Ui, w - g.sp(&[S7, S4])) + g.sp(&[S7]);
            let r = R::new(lay.body.l + g.sp(&[S7]), y, lay.body.l + g.sp(&[S7]) + w, y + th_h);
            g.round(r, Some(th.panel), Some(th.border));
            g.text_wrapped(R::new(r.l + g.sp(&[S6]), r.t + g.sp(&[S5]), r.r - g.sp(&[S6]), r.b - g.sp(&[S5])), &h, Font::Ui, th.text);
            y += th_h + g.sp(&[S4, S1]);
        }
        g.unclip();
    }

    // ---------------- «Параметры» ----------------
    pub fn draw_settings(&self, g: &G, ui: &Ui, d: &Data, lay: &Lay) {
        let th = g.th;
        g.clip(lay.body);
        for (r, id) in &lay.setting_cards {
            g.round(*r, Some(th.panel), Some(th.border));
            let (title, desc) = setting_text(*id);
            let ctl = R::new(r.r - g.px(200.0), r.t, r.r - g.sp(&[S6]), r.b);
            let text_r = ctl.l - g.sp(&[S6, S2]);
            g.text(R::new(r.l + g.sp(&[S6]), r.t + g.sp(&[S4]), text_r, r.t + g.sp(&[S7, S3])), title, Font::Semibold, th.text);
            g.text(R::new(r.l + g.sp(&[S6]), r.t + g.sp(&[S7, S3]), text_r, r.b - g.sp(&[S3])), &desc, Font::Small, th.dim);
            match id {
                SettingId::Theme => {
                    let seg = [t!("Светлая", "Light", ar: "فاتح", ja: "ライト", pt: "Claro", zh: "浅色", es: "Claro", de: "Hell", fr: "Clair", tr: "Açık", tw: "淺色", uk: "Світла"), t!("Тёмная", "Dark", ar: "داكن", ja: "ダーク", pt: "Escuro", zh: "深色", es: "Oscuro", de: "Dunkel", fr: "Sombre", tr: "Koyu", tw: "深色", uk: "Темна"), t!("Системная", "System", ar: "النظام", ja: "システム", pt: "Sistema", zh: "系统", es: "Sistema", fr: "Système", tr: "Sistem", tw: "系統", uk: "Системна")];
                    let sw = ctl.w() / 3;
                    for (i, s) in seg.iter().enumerate() {
                        let sr = R::new(ctl.l + i as i32 * sw, r.t + g.sp(&[S5, S1]), ctl.l + (i as i32 + 1) * sw, r.b - g.sp(&[S5, S1]));
                        let on = d.cfg.theme as usize == i;
                        g.round(sr, Some(if on { th.accent } else { th.bg }), Some(th.border));
                        g.text_center(sr, s, Font::Small, if on { on_accent() } else { th.text });
                    }
                }
                _ => {
                    let on = setting_on(*id, d);
                    let enabled = !(*id == SettingId::Etw && !d.is_admin);
                    let t = R::new(ctl.r - g.px(44.0), r.t + r.h() / 2 - g.px(10.0), ctl.r, r.t + r.h() / 2 + g.px(10.0));
                    g.round(t, Some(if on { th.accent } else { th.bg }), Some(if on { th.accent } else { th.dim }));
                    let kn = g.px(7.0);
                    let cx = if on { t.r - g.px(11.0) } else { t.l + g.px(11.0) };
                    g.round(R::new(cx - kn, t.t + g.px(10.0) - kn, cx + kn, t.t + g.px(10.0) + kn), Some(if on { on_accent() } else { th.dim }), None);
                    if !enabled {
                        g.text_right(R::new(ctl.l, r.t, t.l - g.sp(&[S4, S1]), r.b), t!("нужен администратор", "administrator needed", ar: "يلزم المسؤول", ja: "管理者権限が必要です", pt: "requer administrador", zh: "需要管理员权限", es: "se necesita administrador", de: "Administrator erforderlich", fr: "droits d’administrateur requis", tr: "yönetici izni gerekiyor", tw: "需要系統管理員權限", uk: "потрібен адміністратор"), Font::Small, th.dim);
                    }
                }
            }
        }
        g.unclip();
        let _ = ui;
    }

    // ---------------- «Производительность» ----------------

    pub fn draw_run_dialog(&self, g: &G, ui: &Ui, lay: &Lay) {
        if !ui.run {
            return;
        }
        let th = g.th;
        let p = lay.run_panel;
        // затемняем рабочую область: окно читается как модальное
        g.fill(lay.body, th.bg.lerp(th.nav, 0.5));
        g.round(p, Some(th.panel), Some(th.dim.lerp(th.bg, 0.25)));
        g.text(R::new(p.l + g.px(24.0), p.t + g.px(16.0), p.r - g.px(24.0), p.t + g.px(42.0)), t!("Запустить новую задачу", "Run new task", ar: "تشغيل مهمة جديدة", ja: "新しいタスクの実行", pt: "Executar nova tarefa", zh: "运行新任务", es: "Ejecutar nueva tarea", de: "Neuen Task ausführen", fr: "Exécuter une nouvelle tâche", tr: "Yeni görev çalıştır", tw: "執行新工作", uk: "Запустити нове завдання"), Font::Semibold, th.text);
        g.text_right(lay.run_label, t!("Открыть:", "Open:", ar: "فتح:", ja: "開く:", pt: "Abrir:", zh: "打开:", es: "Abrir:", tw: "開啟：", uk: "Відкрити:", fr: "Ouvrir :", de: "Öffnen:", tr: "Aç:"), Font::Ui, th.text);
        // рамка поля ввода: сам контрол лежит поверх неё (place_run_input)
        g.round(lay.run_input, Some(th.bg), Some(th.edge));
        let hint = R::new(lay.run_input.l, lay.run_input.b + g.px(6.0), p.r - g.px(24.0), lay.run_input.b + g.px(28.0));
        g.text(hint, t!("Имя программы, папки, документа или веб-адреса", "A program, folder, document or web address", ar: "برنامج أو مجلد أو مستند أو عنوان ويب", ja: "プログラム、フォルダー、ドキュメント、または Web アドレス", pt: "Um programa, pasta, documento ou endereço web", zh: "程序、文件夹、文档或网址", es: "Un programa, carpeta, documento o dirección web", tw: "程式、資料夾、檔案或網址", uk: "Ім'я програми, теки, документа або вебадреси", fr: "Un programme, un dossier, un document ou une adresse web", de: "Ein Programm, Ordner, Dokument oder eine Webadresse", tr: "Program, klasör, belge veya web adresi"), Font::Small, th.dim);
        let buttons = [
            (lay.run_ok, t!("ОК", "OK", ar: "موافق", ja: "OK", pt: "OK", zh: "确定", es: "Aceptar", tw: "確定", uk: "ОК"), Hit::RunOk, true),
            (lay.run_cancel, t!("Отмена", "Cancel", ar: "إلغاء", ja: "キャンセル", pt: "Cancelar", zh: "取消", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", uk: "Скасувати"), Hit::RunCancel, false),
            (lay.run_browse, t!("Обзор…", "Browse…", ar: "استعراض…", ja: "参照…", pt: "Procurar…", zh: "浏览…", es: "Examinar…", tw: "瀏覽…", uk: "Огляд…", fr: "Parcourir…", de: "Durchsuchen…", tr: "Gözat…"), Hit::RunBrowse, false),
        ];
        for (r, label, hit, primary) in buttons {
            let hov = ui.hit == hit;
            if primary {
                g.round(r, Some(if hov { th.accent.lerp(th.text, 0.18) } else { th.accent }), None);
                g.text_center(r, label, Font::Ui, on_accent());
            } else {
                g.round(r, Some(if hov { th.hover } else { th.panel }), Some(th.border));
                g.text_center(r, label, Font::Ui, th.text);
            }
        }
    }

    pub fn draw_overlay(&self, g: &G, ui: &Ui, client: R) {
        let th = g.th;
        if let Some((text, (mx, my))) = &ui.tip {
            let w = (g.text_w(text, Font::Small) + g.px(26.0)).min(g.px(430.0));
            let h = g.wrap_h(text, Font::Small, w - g.sp(&[S7])) + g.sp(&[S6, S2]);
            let mut x = mx + g.sp(&[S5, S1]);
            let mut y = my + g.sp(&[S6, S2]);
            if x + w > client.r {
                x = client.r - w - g.sp(&[S3]);
            }
            if y + h > client.b {
                y = my - h - g.sp(&[S4]);
            }
            let r = R::new(x, y, x + w, y + h);
            g.round(r, Some(th.panel), Some(th.dim.lerp(th.bg, 0.4)));
            g.text_wrapped(R::new(r.l + g.sp(&[S5]), r.t + g.sp(&[S4]), r.r - g.sp(&[S5]), r.b - g.sp(&[S4])), text, Font::Small, th.text);
        }
        if let Some((msg, _)) = &ui.toast {
            let tw = g.text_w(msg, Font::Ui).min(client.w() - g.px(160.0)) + g.sp(&[S7, S4, S4]);
            let r = R::new(client.l + (client.w() - tw) / 2 + g.sp(&[S6, S2]), client.b - g.sp(&[S7, S4, S7, S2]), client.l + (client.w() + tw) / 2 + g.sp(&[S6, S2]), client.b - g.sp(&[S6, S2]));
            g.round(r, Some(th.panel), Some(th.dim.lerp(th.bg, 0.5)));
            g.text_center(r.inset(g.sp(&[S4])), msg, Font::Ui, th.text);
        }
    }
}

