//! The addresses other programs hand Explorer: `shell:` folders, `::{CLSID}` places and Control Panel pages, opened
//! without it. ArasakaOS runs no explorer.exe, and the "explore" verb of these addresses would start one.
use std::path::PathBuf;

#[derive(Debug, PartialEq)]
pub enum Place {
    /// A folder on disk (Documents, Downloads, a library's folder...).
    Folder(PathBuf),
    /// This PC, the Network folder or the Recycle Bin, which rust-explorer shows itself: its own address for them.
    Ours(&'static str),
    /// A Settings page, in WinRust's settings app.
    Settings(&'static str),
    /// A classic applet, run by rundll32 as control.exe would.
    Applet(&'static str),
    /// An app's own address, opened by the shell.
    Link(&'static str),
}

const PC: &str = "20d04fe0-3aea-1069-a2d8-08002b30309d";
const NETWORK: &str = "f02c1a0d-be21-4350-88b0-7367fc96ef3c";
const BIN: &str = "645ff040-5081-101b-9f08-00aa002f954e";
const CONTROL_PANEL: [&str; 2] = ["26ee0668-a00a-44d7-9371-beb064c98683", "21ec2020-3aea-1069-a2dd-08002b30309d"];

/// Control Panel items by their canonical name (`System.ApplicationName` of their CLSID), to the page or applet that
/// does their work now. Power Options and the firewall are pages Explorer hosts: their applets only open them again through
/// the folder binding, back here.
const PAGES: [(&str, Place); 16] = [
    ("Microsoft.ProgramsAndFeatures", Place::Settings("ms-settings:appsfeatures")),
    ("Microsoft.NetworkAndSharingCenter", Place::Settings("ms-settings:network-status")),
    ("Microsoft.System", Place::Settings("ms-settings:about")),
    ("Microsoft.DevicesAndPrinters", Place::Settings("ms-settings:printers")),
    ("Microsoft.UserAccounts", Place::Settings("ms-settings:yourinfo")),
    ("Microsoft.Personalization", Place::Settings("ms-settings:personalization")),
    ("Microsoft.Recovery", Place::Settings("ms-settings:recovery")),
    ("Microsoft.Troubleshooting", Place::Settings("ms-settings:troubleshoot")),
    ("Microsoft.Sound", Place::Applet("mmsys.cpl")),
    ("Microsoft.PowerOptions", Place::Settings("ms-settings:powersleep")),
    ("Microsoft.Mouse", Place::Applet("main.cpl")),
    ("Microsoft.Keyboard", Place::Applet("main.cpl,@1")),
    ("Microsoft.DateAndTime", Place::Applet("timedate.cpl")),
    ("Microsoft.RegionAndLanguage", Place::Applet("intl.cpl")),
    ("Microsoft.WindowsFirewall", Place::Link("windowsdefender://network")),
    ("Microsoft.InternetOptions", Place::Applet("inetcpl.cpl")),
];

/// Control Panel items Windows 11 dropped, by the CLSID old shortcuts still hand over: Display, Windows Update, Game
/// Controllers.
const GONE: [(&str, Place); 3] = [
    ("c555438b-3c23-4769-a71f-b6d3d9b6053a", Place::Settings("ms-settings:display")),
    ("36eef7db-88ad-4e81-ad49-0e313f0c35f8", Place::Settings("ms-settings:windowsupdate")),
    ("259ef4b1-e6c9-4176-b574-481532c9bce8", Place::Applet("joy.cpl")),
];

/// The last `{GUID}` of an address, lower case: the item itself, past the folders it sits in.
fn last_clsid(addr: &str) -> Option<String> {
    let start = addr.rfind('{')?;
    let end = start + addr[start..].find('}')?;
    Some(addr[start + 1..end].to_ascii_lowercase())
}

/// Where `addr` goes. A Control Panel item no page stands for opens Settings' home; any other address This PC.
pub fn resolve(addr: &str) -> Place {
    let l = addr.to_ascii_lowercase();
    let id = last_clsid(&l);
    let is = |g: &str| id.as_deref() == Some(g);
    if is(PC) || l.ends_with("mycomputerfolder") {
        return Place::Ours(winrust_common::THIS_PC);
    }
    if is(NETWORK) || l.ends_with("networkplacesfolder") {
        return Place::Ours(crate::sh::NETWORK);
    }
    if is(BIN) || l.ends_with("recyclebinfolder") {
        return Place::Ours("--bin");
    }
    if let Some(p) = on_disk(addr) {
        return Place::Folder(p);
    }
    let gone = GONE.into_iter().find(|(g, _)| is(g)).map(|(_, p)| p);
    let named = gone.or_else(|| id.as_deref().and_then(canonical).and_then(|n| PAGES.into_iter().find(|(k, _)| k.eq_ignore_ascii_case(&n)).map(|(_, p)| p)));
    match named {
        Some(p) => p,
        None if CONTROL_PANEL.iter().any(|g| l.contains(g)) || l.starts_with("shell:controlpanel") => Place::Settings("ms-settings:"),
        None => Place::Ours(winrust_common::THIS_PC),
    }
}

/// `place`, or Settings' home when an applet or a link started from here comes back (`hop`): whatever reopens the address
/// through the folder binding never brings rust-explorer back to run it again.
pub fn guard(place: Place, hop: bool) -> Place {
    match place {
        Place::Applet(_) | Place::Link(_) if hop => Place::Settings("ms-settings:"),
        p => p,
    }
}

/// The canonical name the registry gives a Control Panel item's CLSID.
fn canonical(clsid: &str) -> Option<String> {
    winrust_common::reg::get_text(&format!(r"HKCR\CLSID\{{{clsid}}}"), "System.ApplicationName")
}

/// The folder on disk an address names, through the shell's own parsing.
fn on_disk(addr: &str) -> Option<PathBuf> {
    use windows::{Win32::UI::Shell::{GPFIDL_DEFAULT, SHGetPathFromIDListEx, SHParseDisplayName}, core::HSTRING};
    let mut pidl = std::ptr::null_mut();
    unsafe { SHParseDisplayName(&HSTRING::from(addr), None, &mut pidl, 0, None) }.ok()?;
    let mut buf = [0u16; 1024];
    let ok = unsafe { SHGetPathFromIDListEx(pidl, &mut buf, GPFIDL_DEFAULT) }.as_bool();
    unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(pidl as *const _)) };
    let p = PathBuf::from(String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]));
    (ok && p.is_dir()).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_item_is_the_last_guid_of_the_address() {
        assert_eq!(last_clsid("::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0\\::{7B81BE6A-CE2B-4676-A29E-EB907A5126C5}").as_deref(), Some("7b81be6a-ce2b-4676-a29e-eb907a5126c5"));
        assert_eq!(last_clsid("shell:Downloads"), None);
    }

    #[test]
    fn our_own_places_are_known_by_address() {
        assert_eq!(resolve("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), Place::Ours(winrust_common::THIS_PC));
        assert_eq!(resolve("shell:MyComputerFolder"), Place::Ours(winrust_common::THIS_PC));
        assert_eq!(resolve("shell:NetworkPlacesFolder"), Place::Ours(crate::sh::NETWORK));
        assert_eq!(resolve("shell:RecycleBinFolder"), Place::Ours("--bin"));
        assert_eq!(resolve("shell:::{26EE0668-A00A-44D7-9371-BEB064C98683}"), Place::Settings("ms-settings:"));
    }

    #[test]
    fn pages_explorer_hosts_open_without_it() {
        let cp = "::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0\\";
        assert_eq!(resolve(&format!("{cp}::{{025A5937-A6BE-4686-A844-36FE4BEC8B6D}}")), Place::Settings("ms-settings:powersleep"));
        assert_eq!(resolve(&format!("{cp}::{{4026492F-2F69-46B8-B9BF-5654FC07E423}}")), Place::Link("windowsdefender://network"));
        assert_eq!(resolve("::{36EEF7DB-88AD-4E81-AD49-0E313F0C35F8}"), Place::Settings("ms-settings:windowsupdate"));
        assert!(!PAGES.iter().chain(&GONE).any(|(_, p)| matches!(p, Place::Applet(a) if a.starts_with("powercfg") || a.starts_with("firewall"))));
    }

    #[test]
    fn an_address_coming_back_never_runs_again() {
        assert_eq!(guard(Place::Applet("mmsys.cpl"), false), Place::Applet("mmsys.cpl"));
        assert_eq!(guard(Place::Applet("mmsys.cpl"), true), Place::Settings("ms-settings:"));
        assert_eq!(guard(Place::Link("windowsdefender://network"), true), Place::Settings("ms-settings:"));
        assert_eq!(guard(Place::Ours("--bin"), true), Place::Ours("--bin"));
    }
}
