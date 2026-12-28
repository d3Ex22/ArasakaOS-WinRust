use std::{cell::RefCell, ffi::c_void, os::windows::ffi::OsStrExt, path::{Path, PathBuf}};
use windows::{core::*, Win32::{Foundation::*, System::{Com::*, DataExchange::RegisterClipboardFormatW, Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock}, Ole::*, SystemServices::{MK_RBUTTON, MODIFIERKEYS_FLAGS}}, UI::{Shell::*, WindowsAndMessaging::*}}};
use super::clip::ui;

/// Starts an OLE drag of `paths`. A non-null `list` supplies the shell's default drag image; desktop icon drags
/// pass null and draw their own live, snapped target preview.
pub fn drag(h: *mut c_void, list: *mut c_void, paths: &[PathBuf]) -> Result<()> {
    unsafe {
        let hwnd = HWND(h);
        let data = drag_data(hwnd, paths)?;
        if !list.is_null() {
            if let Ok(helper) = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) {
                let _ = helper.InitializeFromWindow(Some(HWND(list)), None, &data);
            }
        }
        SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)?;
        Ok(())
    }
}

/// Drags things inside the archive `arc` out as virtual files (ZipData): nothing is unpacked before a target reads it.
pub fn drag_zip(h: *mut c_void, arc: &Path, names: &[String]) -> Result<()> {
    let items = crate::zipx::pick_some(arc, names).map_err(|e| Error::new(E_FAIL, e))?;
    descriptors(&items)?; // a path too long for a descriptor fails here, not at the drop
    let data: IDataObject = ZipData { h: h as isize, arc: arc.to_path_buf(), names: names.to_vec(), items, real: RefCell::new(None), kept: RefCell::new(vec![]) }.into();
    unsafe { SHDoDragDrop(Some(HWND(h)), &data, None, DROPEFFECT_COPY)?; }
    Ok(())
}

pub(super) fn clip_format(name: PCWSTR) -> u16 { unsafe { RegisterClipboardFormatW(name) as u16 } }

pub(super) fn format(cf: u16, tymed: TYMED, lindex: i32) -> FORMATETC {
    FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0 as u32, lindex, tymed: tymed.0 as u32 }
}

pub(super) fn global_medium(bytes: &[u8]) -> Result<STGMEDIUM> {
    unsafe {
        let hg = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), GlobalLock(hg) as *mut u8, bytes.len());
        let _ = GlobalUnlock(hg);
        Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: hg }, pUnkForRelease: std::mem::ManuallyDrop::new(None) })
    }
}

/// The FileGroupDescriptorW of `items`: folders as directory entries, files with their size and time, paths with
/// backslashes, so a target makes the folders and puts each file under its own.
pub(super) fn descriptors(items: &[crate::zipx::Picked]) -> Result<Vec<u8>> {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    let mut out = (items.len() as u32).to_le_bytes().to_vec();
    for it in items {
        let mut d = FILEDESCRIPTORW::default();
        let name: Vec<u16> = it.rel.replace('/', "\\").encode_utf16().collect();
        let mut file_name = [0u16; 260]; // the struct is packed: filled here, then copied in
        if name.len() >= file_name.len() { return Err(Error::new(E_FAIL, format!("{}: the path is too long to drag out", it.rel))); }
        file_name[..name.len()].copy_from_slice(&name);
        d.cFileName = file_name;
        let ft = crate::zipx::dos_to_filetime(it.time);
        d.dwFlags = (FD_ATTRIBUTES.0 | FD_PROGRESSUI.0) as u32;
        if !it.dir { d.dwFlags |= FD_FILESIZE.0 as u32; }
        if ft != 0 { d.dwFlags |= FD_WRITESTIME.0 as u32; }
        d.dwFileAttributes = if it.dir { FILE_ATTRIBUTE_DIRECTORY.0 } else { FILE_ATTRIBUTE_NORMAL.0 };
        d.ftLastWriteTime = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        (d.nFileSizeHigh, d.nFileSizeLow) = ((it.size >> 32) as u32, it.size as u32);
        out.extend_from_slice(unsafe { std::slice::from_raw_parts(&d as *const _ as *const u8, size_of::<FILEDESCRIPTORW>()) });
    }
    Ok(out)
}

/// Things inside a .zip dragged out as virtual files (FileGroupDescriptorW + FileContents, a copy): the target reads each
/// file through an EntryStream. A target that only takes real files asks for CF_HDROP instead: they are unpacked to the
/// temp folder then, once, on a worker while this thread keeps serving messages and COM calls.
#[implement(IDataObject)]
pub(super) struct ZipData {
    h: isize,
    arc: PathBuf,
    names: Vec<String>,
    items: Vec<crate::zipx::Picked>,
    real: RefCell<Option<IDataObject>>,
    kept: RefCell<Vec<(FORMATETC, STGMEDIUM)>>, // what the drag helper stores on it (the drag image)
}

impl Drop for ZipData {
    fn drop(&mut self) {
        for (_, m) in self.kept.get_mut() { unsafe { ReleaseStgMedium(m) }; }
    }
}

impl ZipData {
    fn formats(&self) -> Vec<FORMATETC> {
        let mut v = vec![
            format(clip_format(CFSTR_FILEDESCRIPTORW), TYMED_HGLOBAL, -1),
            format(clip_format(CFSTR_FILECONTENTS), TYMED_ISTREAM, -1),
            format(clip_format(CFSTR_PREFERREDDROPEFFECT), TYMED_HGLOBAL, -1),
        ];
        if self.hdrop() { v.push(format(CF_HDROP.0, TYMED_HGLOBAL, -1)); }
        v.extend(self.kept.borrow().iter().map(|k| k.0));
        v
    }

    /// Real files are offered for a small selection only: some targets ask for them on hover, and a big one would be
    /// unpacked to the temp folder just for that.
    fn hdrop(&self) -> bool {
        const HDROP_MAX: u64 = 200 << 20;
        self.items.iter().map(|it| it.size).sum::<u64>() < HDROP_MAX
    }

    /// The shell's data object for a temp-folder copy of the selection, made at the first ask. Esc stops the unpacking.
    fn real(&self) -> Result<IDataObject> {
        if let Some(o) = self.real.borrow().clone() { return Ok(o); }
        let (arc, names) = (self.arc.clone(), self.names.clone());
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let t = std::thread::spawn({ let stop = stop.clone(); move || crate::materialize(&arc, &names, &stop) });
        // the drop target waits for this answer: the window keeps painting meanwhile
        let done = HANDLE(std::os::windows::io::AsRawHandle::as_raw_handle(&t));
        loop {
            match unsafe { CoWaitForMultipleHandles((COWAIT_DISPATCH_WINDOW_MESSAGES.0 | COWAIT_DISPATCH_CALLS.0) as u32, 100, &[done]) } {
                Err(e) if e.code() == RPC_S_CALLPENDING => {
                    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
                    if unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } < 0 { stop.store(true, std::sync::atomic::Ordering::Relaxed); }
                }
                _ => break,
            }
        }
        let paths = t.join().map_err(|_| Error::from(E_FAIL))?.map_err(|e| Error::new(E_FAIL, e))?;
        let o: IDataObject = ui(HWND(self.h as *mut c_void), &paths)?;
        *self.real.borrow_mut() = Some(o.clone());
        Ok(o)
    }
}

impl IDataObject_Impl for ZipData_Impl {
    fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
        let f = unsafe { *f };
        let has = |t: TYMED| f.tymed & t.0 as u32 != 0;
        if f.cfFormat == clip_format(CFSTR_FILEDESCRIPTORW) && has(TYMED_HGLOBAL) { return global_medium(&descriptors(&self.items)?); }
        if f.cfFormat == clip_format(CFSTR_FILECONTENTS) && has(TYMED_ISTREAM) {
            let it = usize::try_from(f.lindex).ok().and_then(|i| self.items.get(i)).ok_or(Error::from(DV_E_LINDEX))?;
            let entry = it.entry.clone().ok_or(Error::from(DV_E_LINDEX))?;
            let s: IStream = EntryStream { arc: self.arc.clone(), entry, size: it.size, rx: RefCell::new(None), chunk: RefCell::new((vec![], 0)), pos: std::cell::Cell::new(0) }.into();
            return Ok(STGMEDIUM { tymed: TYMED_ISTREAM.0 as u32, u: STGMEDIUM_0 { pstm: std::mem::ManuallyDrop::new(Some(s)) }, pUnkForRelease: std::mem::ManuallyDrop::new(None) });
        }
        if f.cfFormat == clip_format(CFSTR_PREFERREDDROPEFFECT) && has(TYMED_HGLOBAL) { return global_medium(&DROPEFFECT_COPY.0.to_le_bytes()); }
        if f.cfFormat == CF_HDROP.0 && has(TYMED_HGLOBAL) && self.hdrop() { return unsafe { self.real()?.GetData(&f) }; }
        if let Some((_, m)) = self.kept.borrow().iter().find(|k| k.0.cfFormat == f.cfFormat && has(TYMED_HGLOBAL)) {
            let copy = unsafe { OleDuplicateData(HANDLE(m.u.hGlobal.0), CLIPBOARD_FORMAT(f.cfFormat), GMEM_MOVEABLE) };
            if copy.is_invalid() { return Err(E_OUTOFMEMORY.into()); }
            return Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: HGLOBAL(copy.0) }, pUnkForRelease: std::mem::ManuallyDrop::new(None) });
        }
        Err(DV_E_FORMATETC.into())
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
        let f = unsafe { *f };
        if self.formats().iter().any(|k| k.cfFormat == f.cfFormat && k.tymed & f.tymed != 0) { S_OK } else { DV_E_FORMATETC }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        unsafe { (*out).ptd = std::ptr::null_mut() };
        E_NOTIMPL
    }
    fn SetData(&self, f: *const FORMATETC, m: *const STGMEDIUM, release: BOOL) -> Result<()> {
        let (f, m) = unsafe { (*f, &*m) };
        if m.tymed != TYMED_HGLOBAL.0 as u32 { return Err(E_NOTIMPL.into()); }
        let mine = if release.as_bool() {
            m.clone() // ours to release from here
        } else {
            let copy = unsafe { OleDuplicateData(HANDLE(m.u.hGlobal.0), CLIPBOARD_FORMAT(f.cfFormat), GMEM_MOVEABLE) };
            if copy.is_invalid() { return Err(E_OUTOFMEMORY.into()); }
            STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: HGLOBAL(copy.0) }, pUnkForRelease: std::mem::ManuallyDrop::new(None) }
        };
        let mut kept = self.kept.borrow_mut();
        if let Some(i) = kept.iter().position(|k| k.0.cfFormat == f.cfFormat) { unsafe { ReleaseStgMedium(&mut kept.remove(i).1) }; }
        kept.push((f, mine));
        Ok(())
    }
    fn EnumFormatEtc(&self, dir: u32) -> Result<IEnumFORMATETC> {
        if dir != DATADIR_GET.0 as u32 { return Err(E_NOTIMPL.into()); }
        unsafe { SHCreateStdEnumFmtEtc(&self.formats()) }
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<'_, IAdviseSink>) -> Result<u32> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
    fn DUnadvise(&self, _: u32) -> Result<()> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
}

/// One file of a zip drag, unpacked on a worker as the target reads it. Forward only: the data is never all in memory.
#[implement(IStream)]
pub(super) struct EntryStream {
    arc: PathBuf,
    entry: crate::zipx::Entry,
    size: u64,
    rx: RefCell<Option<std::sync::mpsc::Receiver<Option<Vec<u8>>>>>, // None = the entry could not be unpacked
    chunk: RefCell<(Vec<u8>, usize)>,
    pos: std::cell::Cell<u64>,
}

/// Unpacks `entry` on a worker into a small bounded queue; it stops when the reader goes away.
pub(super) fn unpack_entry(arc: PathBuf, entry: crate::zipx::Entry) -> std::sync::mpsc::Receiver<Option<Vec<u8>>> {
    struct Chunks(std::sync::mpsc::SyncSender<Option<Vec<u8>>>);
    impl std::io::Write for Chunks {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.send(Some(b.to_vec())).map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(8);
    std::thread::spawn(move || {
        let mut w = std::io::BufWriter::with_capacity(1 << 18, Chunks(tx.clone()));
        if crate::zipx::read_entry(&arc, &entry, &mut w).is_err() { let _ = tx.send(None); }
    });
    rx
}

impl ISequentialStream_Impl for EntryStream_Impl {
    fn Read(&self, pv: *mut c_void, cb: u32, read: *mut u32) -> HRESULT {
        let mut rx = self.rx.borrow_mut();
        let rx = rx.get_or_insert_with(|| unpack_entry(self.arc.clone(), self.entry.clone()));
        let mut chunk = self.chunk.borrow_mut();
        let out = unsafe { std::slice::from_raw_parts_mut(pv as *mut u8, cb as usize) };
        let mut n = 0;
        while n < out.len() {
            if chunk.1 == chunk.0.len() {
                match rx.recv() {
                    Ok(Some(v)) => *chunk = (v, 0),
                    Ok(None) => return E_FAIL,
                    Err(_) => break, // all of it was read
                }
                continue;
            }
            let k = (chunk.0.len() - chunk.1).min(out.len() - n);
            out[n..n + k].copy_from_slice(&chunk.0[chunk.1..chunk.1 + k]);
            chunk.1 += k;
            n += k;
        }
        self.pos.set(self.pos.get() + n as u64);
        if !read.is_null() { unsafe { *read = n as u32 }; }
        if n < out.len() { S_FALSE } else { S_OK }
    }
    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT { STG_E_ACCESSDENIED }
}

impl IStream_Impl for EntryStream_Impl {
    fn Seek(&self, mv: i64, origin: STREAM_SEEK, new: *mut u64) -> Result<()> {
        let pos = self.pos.get();
        let to = match origin { STREAM_SEEK_SET => mv, STREAM_SEEK_CUR => pos as i64 + mv, STREAM_SEEK_END => self.size as i64 + mv, _ => -1 };
        if to != pos as i64 { return Err(STG_E_INVALIDFUNCTION.into()); }
        if !new.is_null() { unsafe { *new = pos }; }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn CopyTo(&self, to: Ref<'_, IStream>, cb: u64, read: *mut u64, written: *mut u64) -> Result<()> {
        let to = to.ok()?;
        let (mut buf, mut total) = (vec![0u8; 1 << 16], 0u64);
        while total < cb {
            let mut n = 0u32;
            ISequentialStream_Impl::Read(self, buf.as_mut_ptr() as _, (cb - total).min(buf.len() as u64) as u32, &mut n).ok()?;
            if n == 0 { break; }
            unsafe { to.Write(buf.as_ptr() as _, n, None).ok()? };
            total += n as u64;
        }
        for p in [read, written] { if !p.is_null() { unsafe { *p = total }; } }
        Ok(())
    }
    fn Commit(&self, _: &STGC) -> Result<()> { Ok(()) }
    fn Revert(&self) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> { Err(STG_E_INVALIDFUNCTION.into()) }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> { Err(STG_E_INVALIDFUNCTION.into()) }
    fn Stat(&self, s: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        unsafe {
            *s = std::mem::zeroed();
            (*s).r#type = STGTY_STREAM.0 as u32;
            (*s).cbSize = self.size;
        }
        Ok(())
    }
    fn Clone(&self) -> Result<IStream> { Err(E_NOTIMPL.into()) }
}

/// The items of a FileGroupDescriptorW: name (a relative path), folder or not, size and time when given.
pub(super) fn parse_descriptors(b: &[u8]) -> Vec<crate::jobs::Incoming> {
    let Some(n) = b.get(..4).map(|n| u32::from_le_bytes(n.try_into().unwrap()) as usize) else { return vec![] };
    let size = size_of::<FILEDESCRIPTORW>();
    (0..n).map_while(|i| b.get(4 + i * size..4 + (i + 1) * size)).map(|raw| {
        let d: FILEDESCRIPTORW = unsafe { std::ptr::read_unaligned(raw.as_ptr() as *const _) };
        let name = d.cFileName;
        let has = |f: FD_FLAGS| d.dwFlags & f.0 as u32 != 0;
        let ticks = (d.ftLastWriteTime.dwHighDateTime as u64) << 32 | d.ftLastWriteTime.dwLowDateTime as u64;
        crate::jobs::Incoming {
            name: String::from_utf16_lossy(&name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())]),
            dir: has(FD_ATTRIBUTES) && d.dwFileAttributes & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY.0 != 0,
            size: has(FD_FILESIZE).then_some((d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64),
            time: ticks.checked_sub(116_444_736_000_000_000).filter(|_| has(FD_WRITESTIME)).map(|t| std::time::UNIX_EPOCH + std::time::Duration::from_nanos(t * 100)),
        }
    }).collect()
}

pub(super) fn read_descriptors(o: &IDataObject) -> Result<Vec<crate::jobs::Incoming>> {
    unsafe {
        let mut m = o.GetData(&format(clip_format(CFSTR_FILEDESCRIPTORW), TYMED_HGLOBAL, -1))?;
        let p = GlobalLock(m.u.hGlobal) as *const u8;
        let bytes = if p.is_null() { vec![] } else { std::slice::from_raw_parts(p, windows::Win32::System::Memory::GlobalSize(m.u.hGlobal)).to_vec() };
        let _ = GlobalUnlock(m.u.hGlobal);
        ReleaseStgMedium(&mut m);
        Ok(parse_descriptors(&bytes))
    }
}

/// An IStream as io::Read, for the worker that writes a virtual-file drop.
pub(super) struct StreamRead(IStream);
impl std::io::Read for StreamRead {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        let hr = unsafe { self.0.Read(b.as_mut_ptr() as _, b.len() as u32, Some(&mut n)) };
        if hr.is_err() { Err(std::io::Error::other(hr.message())) } else { Ok(n as usize) }
    }
}

/// The data of virtual file `i`, as a stream or a memory block (the two media sources give).
pub(super) fn contents(o: &IDataObject, i: usize) -> std::io::Result<Box<dyn std::io::Read>> {
    unsafe {
        let fmt = format(clip_format(CFSTR_FILECONTENTS), TYMED(TYMED_ISTREAM.0 | TYMED_HGLOBAL.0), i as i32);
        let mut m = o.GetData(&fmt).map_err(|e| std::io::Error::other(e.message()))?;
        let r: std::io::Result<Box<dyn std::io::Read>> = if m.tymed == TYMED_ISTREAM.0 as u32 && let Some(s) = (*m.u.pstm).clone() {
            let _ = s.Seek(0, STREAM_SEEK_SET, None); // some sources hand it over at its end
            Ok(Box::new(StreamRead(s)))
        } else if m.tymed == TYMED_HGLOBAL.0 as u32 {
            let p = GlobalLock(m.u.hGlobal) as *const u8;
            let v = if p.is_null() { vec![] } else { std::slice::from_raw_parts(p, windows::Win32::System::Memory::GlobalSize(m.u.hGlobal)).to_vec() };
            let _ = GlobalUnlock(m.u.hGlobal);
            Ok(Box::new(std::io::Cursor::new(v)))
        } else {
            Err(std::io::Error::other("the source gives this item in a form that cannot be saved"))
        };
        ReleaseStgMedium(&mut m);
        r
    }
}

pub(super) fn hdrop_paths(o: &IDataObject) -> Result<Vec<PathBuf>> {
    unsafe {
        let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let mut med = o.GetData(&fmt)?;
        let hd = HDROP(med.u.hGlobal.0);
        let mut out = vec![];
        for i in 0..DragQueryFileW(hd, u32::MAX, None) {
            let mut buf = vec![0u16; DragQueryFileW(hd, i, None) as usize + 1];
            let n = DragQueryFileW(hd, i, Some(&mut buf)) as usize;
            out.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
        }
        ReleaseStgMedium(&mut med);
        Ok(out)
    }
}

/// A drag with the right button: the folder's own drop target shows Explorer's menu (copy, move or link here, and what other
/// programs add, such as "Extract here") and does what is chosen there. Calls `DragLeave` if `Drop` fails.
pub(super) fn ask(main: isize, o: &IDataObject, paths: &[PathBuf], pt: &POINTL, allowed: DROPEFFECT, to: &Path) -> Result<DROPEFFECT> {
    let h = HWND(main as *mut c_void);
    let mut eff = allowed;
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(to), None)?;
        let folder: IShellFolder = item.BindToHandler(None, &BHID_SFObject)?;
        let target: IDropTarget = folder.CreateViewObject(h)?;
        target.DragEnter(o, MK_RBUTTON, *pt, &mut eff)?;
        let _ = SetForegroundWindow(h); // a menu of a window in the background does not close by itself
        eff = allowed;
        if let Err(err) = target.Drop(o, MODIFIERKEYS_FLAGS(0), *pt, &mut eff) {
            let _ = target.DragLeave();
            return Err(err);
        }
        // a move within a drive answers "none", like Cancel: there the files are gone from their place
        if eff != DROPEFFECT_NONE || paths.iter().any(|p| p.symlink_metadata().is_err()) { crate::undo::record_unsupported(); }
        let _ = PostMessageW(Some(h), crate::WM_APP, WPARAM(0), LPARAM(0));
    }
    Ok(eff)
}

/// Handles a right-button drop: folders open the shell menu via `ask`, while Recycle Bin / program targets ask via a
/// small confirmation menu instead of deleting or launching silently. Returns `None` when the caller should proceed normally.
pub(super) fn handle_right_drop(main: isize, o: &IDataObject, dragged: &[PathBuf], pt: &POINTL, allowed: DROPEFFECT, to: &DropAt, before_menu: impl FnOnce(DROPEFFECT)) -> Option<Result<DROPEFFECT>> {
    match to {
        DropAt::Folder(dir) if dragged.is_empty() || !super::drop::from_bin(dragged) => {
            before_menu(DROPEFFECT_COPY); // clear the drag image before showing the menu
            Some(ask(main, o, dragged, pt, allowed, dir))
        }
        DropAt::Bin(_) => {
            before_menu(DROPEFFECT_MOVE);
            let act = winrust_common::t!("Переместить в корзину", "Move to Recycle Bin", ar: "النقل إلى سلة المحذوفات", zh: "移至回收站", tw: "移至資源回收筒", ja: "ごみ箱に移動", pt: "Mover para a Lixeira", es: "Mover a la Papelera", de: "In den Papierkorb verschieben", fr: "Déplacer vers la Corbeille", tr: "Geri Dönüşüm Kutusuna taşı", ko: "휴지통으로 이동", uk: "Перемістити в Кошик");
            (!confirm_drop_menu(main, pt, act)).then_some(Ok(DROPEFFECT_NONE))
        }
        DropAt::File(target) => {
            before_menu(DROPEFFECT_LINK);
            let name = target.file_name().unwrap_or_default().to_string_lossy();
            let act = winrust_common::tf!("Открыть с помощью {name}", "Open with {name}", ar: "الفتح باستخدام {name}", zh: "使用 {name} 打开", tw: "以 {name} 開啟", ja: "{name} で開く", pt: "Abrir com {name}", es: "Abrir con {name}", de: "Mit {name} öffnen", fr: "Ouvrir avec {name}", tr: "{name} ile aç", ko: "{name}(으)로 열기", uk: "Відкрити за допомогою {name}");
            (!confirm_drop_menu(main, pt, &act)).then_some(Ok(DROPEFFECT_NONE))
        }
        _ => None,
    }
}

/// Shows a minimal right-drag action menu for non-folder targets (Recycle Bin, executables) so right-dragging never acts silently.
pub(super) fn confirm_drop_menu(main: isize, pt: &POINTL, action: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{AppendMenuW, CreatePopupMenu, DestroyMenu, MF_STRING, SetForegroundWindow as SysSetFg, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let cancel = winrust_common::t!("Отмена", "Cancel", ar: "إلغاء الأمر", ja: "キャンセル", pt: "Cancelar", zh: "取消", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소", uk: "Скасувати");
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() { return false; }
        AppendMenuW(menu, MF_STRING, 1, wide(action).as_ptr());
        AppendMenuW(menu, MF_STRING, 0, wide(cancel).as_ptr());
        SysSetFg(main as _);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, main as _, std::ptr::null());
        DestroyMenu(menu);
        cmd == 1
    }
}

/// What lies under a drop: a folder (its folder), the Recycle Bin, or a file to run with the dropped files (#1055).
pub(super) enum DropAt { Folder(PathBuf), Bin(PathBuf), File(PathBuf) }

impl DropAt {
    pub(super) fn path(&self) -> &Path {
        match self { DropAt::Folder(p) | DropAt::Bin(p) | DropAt::File(p) => p }
    }
}

/// Only programs take dropped files (Explorer's rule): a slip onto a document or a script must not open it.
pub fn takes_files(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["exe", "com", "bat", "cmd", "lnk"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub(super) fn drop_args(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| format!("\"{}\"", p.display())).collect::<Vec<_>>().join(" ")
}

/// Runs `target` with the dropped files as its command line, like Explorer's drop on a file (#1055).
pub fn open_with_files(h: HWND, target: &Path, paths: &[PathBuf]) {
    let params = drop_args(paths);
    let target = target.to_path_buf();
    let hw = h.0 as usize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let run_as = crate::actions::link_runas(&target);
        crate::actions::shell_execute_path(hw as windows_sys::Win32::Foundation::HWND, &target, Some(&params), run_as);
    });
}


/// Creates a `.lnk` shortcut to `src` in folder `dest` and returns the file it made (#1017).
pub fn create_shortcut(src: &Path, dest: &Path) -> std::result::Result<PathBuf, String> {
    let name = src.file_name().ok_or_else(|| "no file name".to_string())?.to_string_lossy();
    write_shortcut(src, "", crate::jobs::free_name(dest, &format!("{name} - Shortcut.lnk"), false))
}

/// Writes the shortcut file `lnk` to `src`, started with `args`, and returns it.
pub fn write_shortcut(src: &Path, args: &str, lnk: PathBuf) -> std::result::Result<PathBuf, String> {
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let src_w = wide(src);
    let dir_w = src.parent().map(wide);
    let lnk_w = wide(&lnk);
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        link.SetPath(PCWSTR(src_w.as_ptr())).map_err(|e| e.message())?;
        if let Some(d) = dir_w.as_ref() {
            let _ = link.SetWorkingDirectory(PCWSTR(d.as_ptr()));
        }
        if !args.is_empty() { link.SetArguments(&HSTRING::from(args)).map_err(|e| e.message())?; }
        link.cast::<IPersistFile>().map_err(|e| e.message())?.Save(PCWSTR(lnk_w.as_ptr()), true).map_err(|e| e.message())?;
    }
    Ok(lnk)
}

fn drag_data(hwnd: HWND, paths: &[PathBuf]) -> Result<IDataObject> {
    let data: IDataObject = ui(hwnd, paths)?;
    // A preference, not a restriction. Shell targets can still negotiate a move or an explicit link.
    if !paths.is_empty() && paths.iter().all(|p| p.is_absolute()) {
        // A read-only shell provider can reject SetData. Keep its original drag usable.
        let _ = super::clip::set_preference(&data, DROPEFFECT_COPY.0);
    }
    Ok(data)
}
#[cfg(test)]
use super::{clip::preferred_drop_effect, fileop::{drop_onto_folder, item}};
#[test]
fn chat_drag_real_paths_and_copy_preference() {
    unsafe { OleInitialize(None).unwrap() };
    let root = std::env::temp_dir().join(format!("wr-drag-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let paths = [root.join("照片 測試.txt"), root.join("second.txt")];
    for p in &paths { std::fs::write(p, b"drag fixture").unwrap(); }
    let (actual, effect) = {
        let data = drag_data(HWND::default(), &paths).unwrap();
        (hdrop_paths(&data).unwrap(), preferred_drop_effect(&data))
    };
    let same = actual.len() == paths.len() && actual.iter().zip(&paths).all(|(a,b)| a.canonicalize().unwrap() == b.canonicalize().unwrap());
    for p in &paths { std::fs::remove_file(p).unwrap(); }
    std::fs::remove_dir(root).unwrap();
    unsafe { OleUninitialize() };
    assert!(same);
    assert_eq!(effect, Some(DROPEFFECT_COPY.0));
}

#[test]
fn chat_drag_shell_receiver_keeps_sources_and_copies_exact_files() {
    unsafe { OleInitialize(None).unwrap() };
    let root = std::env::temp_dir().join(format!("wr-chat-copy-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let dest = root.join("收件區");
    std::fs::create_dir(&dest).unwrap();
    let paths = [root.join("測試 中文.txt"), root.join("second.bin")];
    for (i, p) in paths.iter().enumerate() { std::fs::write(p, [i as u8, 0, 255]).unwrap(); }
    {
        let data = drag_data(HWND::default(), &paths).unwrap();
        let folder = item(&dest).unwrap();
        drop_onto_folder(HWND::default(), &data, &folder).unwrap();
    }
    for _ in 0..100 {
        if paths.iter().all(|p| dest.join(p.file_name().unwrap()).is_file()) { break; }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 2);
    for (i, p) in paths.iter().enumerate() {
        let copy = dest.join(p.file_name().unwrap());
        assert_eq!(std::fs::read(p).unwrap(), [i as u8, 0, 255]);
        assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(p).unwrap());
        std::fs::remove_file(copy).unwrap();
        std::fs::remove_file(p).unwrap();
    }
    std::fs::remove_dir(dest).unwrap();
    std::fs::remove_dir(root).unwrap();
    unsafe { OleUninitialize() };
}

#[cfg(test)]
mod zip_drag_tests {
    use super::*;

    /// What a drop reads from a FileGroupDescriptorW: names, folders, sizes and times, and nothing past a short block.
    #[test]
    fn descriptors_read_back() {
        use crate::zipx::Picked;
        let p = |rel: &str, dir: bool, size: u64, time: (u16, u16)| Picked { rel: rel.into(), entry: None, dir, size, time };
        let bytes = descriptors(&[p("dir", true, 0, (0, 0x21)), p("dir/sub/a.txt", false, 5_000_000_000, (0x6000, 0x5A21))]).unwrap();
        let got = parse_descriptors(&bytes);
        assert_eq!(got.iter().map(|i| (i.name.as_str(), i.dir, i.size)).collect::<Vec<_>>(), [("dir", true, None), (r"dir\sub\a.txt", false, Some(5_000_000_000))]);
        assert!(got[0].time.is_none() && got[1].time.is_some());
        assert_eq!(parse_descriptors(&bytes[..bytes.len() - 1]).len(), 1, "a cut-off block gives what is whole");
        assert!(parse_descriptors(&[1, 0]).is_empty());
    }

    /// A zip drag as a target sees it: the descriptors, and each file's data read through its stream.
    #[test]
    fn a_zip_drag_hands_over_virtual_files() {
        let d = std::env::temp_dir().join(format!("rx-zipdrag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect(); // more than one queued chunk
        std::fs::write(d.join("big.bin"), &big).unwrap();
        std::fs::write(d.join("s.txt"), "small").unwrap();
        let z = d.join("a.zip");
        let mut w = crate::zipx::Writer::new(std::fs::File::create(&z).unwrap());
        w.add_prepared(crate::zipx::prepare("dir/sub/big.bin".into(), &d.join("big.bin")).unwrap()).unwrap();
        w.add_prepared(crate::zipx::prepare("dir/s.txt".into(), &d.join("s.txt")).unwrap()).unwrap();
        w.finish().unwrap();
        let items = crate::zipx::pick_some(&z, &["dir".to_string()]).unwrap();
        let data: IDataObject = ZipData { h: 0, arc: z.clone(), names: vec!["dir".into()], items, real: RefCell::new(None), kept: RefCell::new(vec![]) }.into();
        unsafe {
            let mut m = data.GetData(&format(clip_format(CFSTR_FILEDESCRIPTORW), TYMED_HGLOBAL, -1)).unwrap();
            let p = GlobalLock(m.u.hGlobal) as *const u8;
            let n = *(p as *const u32) as usize;
            let fds = std::slice::from_raw_parts(p.add(4) as *const FILEDESCRIPTORW, n);
            let got: Vec<(String, bool, u64)> = fds.iter().map(|f| {
                let name = f.cFileName;
                let len = name.iter().position(|&c| c == 0).unwrap();
                (String::from_utf16_lossy(&name[..len]), f.dwFileAttributes & 0x10 != 0, (f.nFileSizeHigh as u64) << 32 | f.nFileSizeLow as u64)
            }).collect();
            let _ = GlobalUnlock(m.u.hGlobal);
            ReleaseStgMedium(&mut m);
            assert_eq!(got, [("dir".into(), true, 0), (r"dir\s.txt".into(), false, 5), (r"dir\sub".into(), true, 0), (r"dir\sub\big.bin".into(), false, 3_000_000)]);
            let read_all = |i: i32| -> Vec<u8> {
                let mut m = data.GetData(&format(clip_format(CFSTR_FILECONTENTS), TYMED_ISTREAM, i)).unwrap();
                let s = (*m.u.pstm).clone().unwrap();
                let (mut out, mut buf) = (vec![], vec![0u8; 100_000]);
                loop {
                    let mut n = 0u32;
                    s.Read(buf.as_mut_ptr() as _, buf.len() as u32, Some(&mut n)).ok().unwrap();
                    if n == 0 { break; }
                    out.extend_from_slice(&buf[..n as usize]);
                }
                ReleaseStgMedium(&mut m);
                out
            };
            assert_eq!(read_all(1), b"small");
            assert!(read_all(3) == big, "the big file comes out whole");
            assert!(data.GetData(&format(clip_format(CFSTR_FILECONTENTS), TYMED_ISTREAM, 0)).is_err(), "a folder has no contents");
            assert_eq!(data.QueryGetData(&format(CF_HDROP.0, TYMED_HGLOBAL, -1)), S_OK, "real files on request");
            let huge = vec![crate::zipx::Picked { rel: "huge.bin".into(), entry: None, dir: false, size: 300 << 20, time: (0, 0x21) }];
            let big: IDataObject = ZipData { h: 0, arc: z.clone(), names: vec!["huge.bin".into()], items: huge, real: RefCell::new(None), kept: RefCell::new(vec![]) }.into();
            assert_ne!(big.QueryGetData(&format(CF_HDROP.0, TYMED_HGLOBAL, -1)), S_OK, "no temp copy of a big selection");
            assert!(big.GetData(&format(CF_HDROP.0, TYMED_HGLOBAL, -1)).is_err());
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
