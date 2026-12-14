//! Windows OLE `IDropTarget` integration for dragging images and files directly
//! from File Explorer OR web browsers (Google Images / Chrome / Edge / Firefox)
//! into the SHREDDER viewport.

use std::{
    path::PathBuf,
    sync::{Mutex, mpsc},
};

use bevy::{prelude::*, window::PrimaryWindow};

#[derive(Debug)]
pub enum ExternalDropItem {
    FilePath(PathBuf),
    /// Virtual file or downloaded web asset (images, OBJ/GLB/STL meshes, STEP, SVG, SHREDDER project).
    FileBytes {
        name: String,
        bytes: Vec<u8>,
    },
    ImageBytes {
        name: String,
        bytes: Vec<u8>,
    },
    RgbaImage {
        name: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Error(String),
}

/// Zero-sized `!Send` marker resource forcing `ensure_windows_drop_target_system` onto the main
/// UI thread where `bevy::winit::WINIT_WINDOWS` lives.
#[derive(Default)]
pub struct WinDropMainThread(std::marker::PhantomData<*const ()>);

#[derive(Resource)]
pub struct ExternalDropChannel {
    tx: mpsc::Sender<ExternalDropItem>,
    rx: Mutex<mpsc::Receiver<ExternalDropItem>>,
    registered: bool,
}

impl Default for ExternalDropChannel {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx: Mutex::new(rx),
            registered: false,
        }
    }
}

impl ExternalDropChannel {
    pub fn drain(&self) -> Vec<ExternalDropItem> {
        let mut out = Vec::new();
        if let Ok(rx) = self.rx.lock() {
            while let Ok(item) = rx.try_recv() {
                out.push(item);
            }
        }
        out
    }

    pub fn sender(&self) -> mpsc::Sender<ExternalDropItem> {
        self.tx.clone()
    }
}

#[cfg(windows)]
mod win32 {
    use super::*;
    use std::ffi::c_void;
    use windows::{
        Win32::{
            Foundation::{HWND, POINTL},
            Graphics::Gdi::{BI_BITFIELDS, BI_RGB, BITMAPINFOHEADER, BITMAPV5HEADER},
            System::{
                Com::{
                    COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, DVASPECT_CONTENT,
                    FORMATETC, IDataObject, IStream, STGMEDIUM, TYMED_HGLOBAL, TYMED_ISTREAM,
                },
                DataExchange::RegisterClipboardFormatW,
                Memory::{GlobalLock, GlobalSize, GlobalUnlock},
                Ole::{
                    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
                    OleInitialize, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
                },
                SystemServices::MODIFIERKEYS_FLAGS,
            },
            UI::Shell::{DragQueryFileW, FILEGROUPDESCRIPTORW, HDROP},
        },
    };
    use windows_core::{HRESULT, PCWSTR, Ref, implement};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    const CF_TEXT_ID: u16 = 1;
    const CF_UNICODETEXT_ID: u16 = 13;
    const CF_HDROP_ID: u16 = 15;
    const CF_DIB_ID: u16 = 8;
    const CF_DIBV5_ID: u16 = 17;

    const WM_NULL: u32 = 0x0000;
    const WM_COPYDATA: u32 = 0x004A;
    const WM_COPYGLOBALDATA: u32 = 0x0049;
    const WM_DROPFILES: u32 = 0x0233;
    const MSGFLT_ALLOW: u32 = 1;

    const INTERNET_OPEN_TYPE_PRECONFIG: u32 = 0;
    const INTERNET_FLAG_RELOAD: u32 = 0x8000_0000;
    const INTERNET_FLAG_SECURE: u32 = 0x0080_0000;
    const INTERNET_FLAG_NO_UI: u32 = 0x0000_0200;

    #[link(name = "urlmon")]
    unsafe extern "system" {
        fn URLOpenBlockingStreamW(
            pcaller: *mut c_void,
            szurl: PCWSTR,
            ppstream: *mut Option<IStream>,
            dwreserved: u32,
            lpfncb: *mut c_void,
        ) -> HRESULT;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn ChangeWindowMessageFilterEx(
            hwnd: *mut c_void,
            message: u32,
            action: u32,
            pchangefilterstruct: *mut c_void,
        ) -> i32;
    }

    #[link(name = "wininet")]
    unsafe extern "system" {
        fn InternetOpenW(
            lpszagent: *const u16,
            dwaccesstype: u32,
            lpszproxy: *const u16,
            lpszproxybypass: *const u16,
            dwflags: u32,
        ) -> *mut c_void;
        fn InternetOpenUrlW(
            hinternet: *mut c_void,
            lpszurl: *const u16,
            lpszheaders: *const u16,
            dwheaderslength: u32,
            dwflags: u32,
            dwcontext: usize,
        ) -> *mut c_void;
        fn InternetReadFile(
            hfile: *mut c_void,
            lpbuffer: *mut c_void,
            dwnumberofbytestoread: u32,
            lpdwnumberofbytesread: *mut u32,
        ) -> i32;
        fn InternetCloseHandle(hinternet: *mut c_void) -> i32;
    }

    fn wake_window(hwnd_raw: isize) {
        if hwnd_raw != 0 {
            unsafe {
                let _ = PostMessageW(hwnd_raw as *mut c_void, WM_NULL, 0, 0);
            }
        }
    }

    #[implement(IDropTarget)]
    struct ShredderDropTarget {
        tx: mpsc::Sender<ExternalDropItem>,
        hwnd_raw: isize,
    }

    impl IDropTarget_Impl for ShredderDropTarget_Impl {
        fn DragEnter(
            &self,
            pdataobj: Ref<'_, IDataObject>,
            _grfkeystate: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdweffect: *mut DROPEFFECT,
        ) -> windows_core::Result<()> {
            let ok = pdataobj.as_ref().is_some_and(has_supported_format);
            unsafe {
                if !pdweffect.is_null() {
                    *pdweffect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
                }
            }
            Ok(())
        }

        fn DragOver(
            &self,
            _grfkeystate: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdweffect: *mut DROPEFFECT,
        ) -> windows_core::Result<()> {
            unsafe {
                if !pdweffect.is_null() {
                    *pdweffect = DROPEFFECT_COPY;
                }
            }
            Ok(())
        }

        fn DragLeave(&self) -> windows_core::Result<()> {
            Ok(())
        }

        fn Drop(
            &self,
            pdataobj: Ref<'_, IDataObject>,
            _grfkeystate: MODIFIERKEYS_FLAGS,
            _pt: &POINTL,
            pdweffect: *mut DROPEFFECT,
        ) -> windows_core::Result<()> {
            let mut accepted = false;
            if let Some(data_obj) = pdataobj.as_ref() {
                accepted = handle_drop_data_object(data_obj, &self.tx, self.hwnd_raw);
            }
            if accepted {
                wake_window(self.hwnd_raw);
            }
            unsafe {
                if !pdweffect.is_null() {
                    *pdweffect = if accepted {
                        DROPEFFECT_COPY
                    } else {
                        DROPEFFECT_NONE
                    };
                }
            }
            Ok(())
        }
    }

    pub fn ensure_registered(primary_entity: Entity, channel: &mut ExternalDropChannel) {
        if channel.registered {
            return;
        }
        let mut hwnd_opt: Option<HWND> = None;
        bevy::winit::WINIT_WINDOWS.with_borrow(|ww| {
            if let Some(win) = ww.get_window(primary_entity)
                && let Ok(wh) = win.window_handle()
                && let RawWindowHandle::Win32(w32) = wh.as_raw()
            {
                hwnd_opt = Some(HWND(w32.hwnd.get() as *mut c_void));
            }
        });
        let Some(hwnd) = hwnd_opt else {
            return;
        };

        unsafe {
            // Allow drag-and-drop messages across UIPI boundaries (e.g. Explorer/Browser -> elevated or standard window)
            let _ = ChangeWindowMessageFilterEx(hwnd.0, WM_DROPFILES, MSGFLT_ALLOW, std::ptr::null_mut());
            let _ = ChangeWindowMessageFilterEx(hwnd.0, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
            let _ = ChangeWindowMessageFilterEx(hwnd.0, WM_COPYGLOBALDATA, MSGFLT_ALLOW, std::ptr::null_mut());

            let _ = OleInitialize(None);
            let _ = RevokeDragDrop(hwnd);
            let target: IDropTarget = ShredderDropTarget {
                tx: channel.sender(),
                hwnd_raw: hwnd.0 as isize,
            }
            .into();
            if RegisterDragDrop(hwnd, &target).is_ok() {
                channel.registered = true;
            }
        }
    }

    fn reg_fmt(name: &str) -> u16 {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) as u16 }
    }

    fn query_has(obj: &IDataObject, cf: u16, tymed: u32) -> bool {
        if cf == 0 {
            return false;
        }
        let fmt = FORMATETC {
            cfFormat: cf,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed,
        };
        unsafe { obj.QueryGetData(&fmt).is_ok() }
    }

    fn has_supported_format(obj: &IDataObject) -> bool {
        let cf_fgd_w = reg_fmt("FileGroupDescriptorW");
        let cf_fgd_a = reg_fmt("FileGroupDescriptor");
        let cf_fc = reg_fmt("FileContents");
        let cf_png = reg_fmt("PNG");
        let cf_img_png = reg_fmt("image/png");
        let cf_img_webp = reg_fmt("image/webp");
        let cf_img_jpeg = reg_fmt("image/jpeg");
        let cf_html = reg_fmt("HTML Format");
        let cf_text_html = reg_fmt("text/html");
        let cf_uri_list = reg_fmt("text/uri-list");
        let cf_url_w = reg_fmt("UniformResourceLocatorW");
        let cf_url_a = reg_fmt("UniformResourceLocator");
        let h_or_s = (TYMED_HGLOBAL.0 | TYMED_ISTREAM.0) as u32;
        query_has(obj, CF_HDROP_ID, TYMED_HGLOBAL.0 as u32)
            || ((query_has(obj, cf_fgd_w, TYMED_HGLOBAL.0 as u32)
                || query_has(obj, cf_fgd_a, TYMED_HGLOBAL.0 as u32))
                && query_has(obj, cf_fc, h_or_s))
            || query_has(obj, cf_png, h_or_s)
            || query_has(obj, cf_img_png, h_or_s)
            || query_has(obj, cf_img_webp, h_or_s)
            || query_has(obj, cf_img_jpeg, h_or_s)
            || query_has(obj, cf_html, h_or_s)
            || query_has(obj, cf_text_html, h_or_s)
            || query_has(obj, cf_uri_list, h_or_s)
            || query_has(obj, cf_url_w, TYMED_HGLOBAL.0 as u32)
            || query_has(obj, cf_url_a, TYMED_HGLOBAL.0 as u32)
            || query_has(obj, CF_DIBV5_ID, TYMED_HGLOBAL.0 as u32)
            || query_has(obj, CF_DIB_ID, TYMED_HGLOBAL.0 as u32)
            || query_has(obj, CF_UNICODETEXT_ID, TYMED_HGLOBAL.0 as u32)
            || query_has(obj, CF_TEXT_ID, TYMED_HGLOBAL.0 as u32)
    }

    fn get_data_bytes(obj: &IDataObject, cf: u16, lindex: i32) -> Option<Vec<u8>> {
        if cf == 0 {
            return None;
        }
        let fmt = FORMATETC {
            cfFormat: cf,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex,
            tymed: (TYMED_HGLOBAL.0 | TYMED_ISTREAM.0) as u32,
        };
        let mut stg: STGMEDIUM = unsafe { obj.GetData(&fmt).ok()? };
        let res = read_stg_medium_bytes(&stg);
        unsafe {
            ReleaseStgMedium(&mut stg);
        }
        res
    }

    fn read_stg_medium_bytes(stg: &STGMEDIUM) -> Option<Vec<u8>> {
        unsafe {
            if stg.tymed == TYMED_HGLOBAL.0 as u32 {
                let h = stg.u.hGlobal;
                if h.is_invalid() {
                    return None;
                }
                let size = GlobalSize(h);
                if size == 0 {
                    return None;
                }
                let ptr = GlobalLock(h);
                if ptr.is_null() {
                    return None;
                }
                let slice = std::slice::from_raw_parts(ptr as *const u8, size);
                let out = slice.to_vec();
                let _ = GlobalUnlock(h);
                Some(out)
            } else if stg.tymed == TYMED_ISTREAM.0 as u32 {
                let stream_opt: &Option<IStream> = &*(&stg.u.pstm as *const _ as *const Option<IStream>);
                let stream = stream_opt.as_ref()?;
                read_istream_all(stream)
            } else {
                None
            }
        }
    }

    fn read_istream_all(stream: &IStream) -> Option<Vec<u8>> {
        unsafe {
            let mut stat = std::mem::zeroed();
            let _ = stream.Stat(&mut stat, windows::Win32::System::Com::STATFLAG_NONAME);
            let mut out = if stat.cbSize > 0 && stat.cbSize < 128 * 1024 * 1024 {
                Vec::with_capacity(stat.cbSize as usize)
            } else {
                Vec::new()
            };
            let mut buf = [0u8; 32768];
            loop {
                let mut read = 0u32;
                let hr = stream.Read(buf.as_mut_ptr() as *mut c_void, buf.len() as u32, Some(&mut read));
                if hr.is_err() || read == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..read as usize]);
                if out.len() > 128 * 1024 * 1024 {
                    break;
                }
            }
            (!out.is_empty()).then_some(out)
        }
    }

    fn handle_drop_data_object(
        obj: &IDataObject,
        tx: &mpsc::Sender<ExternalDropItem>,
        hwnd_raw: isize,
    ) -> bool {
        // 1. Explorer local files (CF_HDROP)
        let hdrop_fmt = FORMATETC {
            cfFormat: CF_HDROP_ID,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        if let Ok(mut stg) = unsafe { obj.GetData(&hdrop_fmt) } {
            let mut paths = Vec::new();
            unsafe {
                if stg.tymed == TYMED_HGLOBAL.0 as u32 && !stg.u.hGlobal.is_invalid() {
                    let hdrop = HDROP(stg.u.hGlobal.0);
                    let count = DragQueryFileW(hdrop, u32::MAX, None);
                    for idx in 0..count {
                        let len = DragQueryFileW(hdrop, idx, None);
                        if len > 0 {
                            let mut buf = vec![0u16; (len + 1) as usize];
                            let copied = DragQueryFileW(hdrop, idx, Some(&mut buf));
                            if copied > 0 {
                                let s = String::from_utf16_lossy(&buf[..copied as usize]);
                                paths.push(PathBuf::from(s));
                            }
                        }
                    }
                }
                ReleaseStgMedium(&mut stg);
            }
            if !paths.is_empty() {
                for p in paths {
                    let _ = tx.send(ExternalDropItem::FilePath(p));
                }
                return true;
            }
        }

        // 2. Browser / archive virtual file drop (FileGroupDescriptorW + FileContents) — handles images AND meshes!
        let cf_fgd = reg_fmt("FileGroupDescriptorW");
        let cf_fc = reg_fmt("FileContents");
        if let Some(fgd_bytes) = get_data_bytes(obj, cf_fgd, -1)
            && fgd_bytes.len() >= std::mem::size_of::<FILEGROUPDESCRIPTORW>()
        {
            let count = u32::from_le_bytes(fgd_bytes[0..4].try_into().unwrap_or([0; 4])) as usize;
            let fd_size = std::mem::size_of::<windows::Win32::UI::Shell::FILEDESCRIPTORW>();
            let mut sent_any = false;
            for i in 0..count.min(32) {
                let off = 4 + i * fd_size;
                if off + fd_size > fgd_bytes.len() {
                    break;
                }
                let fd: windows::Win32::UI::Shell::FILEDESCRIPTORW = unsafe {
                    std::ptr::read_unaligned(fgd_bytes.as_ptr().add(off)
                        as *const windows::Win32::UI::Shell::FILEDESCRIPTORW)
                };
                let c_name = fd.cFileName;
                let name_end = c_name
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(c_name.len());
                let fname = String::from_utf16_lossy(&c_name[..name_end]);
                let clean_name = if fname.is_empty() {
                    "DroppedFile".to_owned()
                } else {
                    fname
                };
                if let Some(bytes) = get_data_bytes(obj, cf_fc, i as i32)
                    && !bytes.is_empty()
                {
                    let _ = tx.send(ExternalDropItem::FileBytes {
                        name: clean_name,
                        bytes,
                    });
                    sent_any = true;
                }
            }
            if sent_any {
                return true;
            }
        }

        // 3. Direct clipboard image MIME formats ("PNG", "image/png", "image/webp", "image/jpeg", etc.)
        for fmt_name in [
            "PNG",
            "image/png",
            "image/webp",
            "image/jpeg",
            "image/gif",
            "image/bmp",
        ] {
            let cf = reg_fmt(fmt_name);
            if let Some(bytes) = get_data_bytes(obj, cf, -1)
                && !bytes.is_empty()
            {
                let _ = tx.send(ExternalDropItem::ImageBytes {
                    name: "DroppedImage".to_owned(),
                    bytes,
                });
                return true;
            }
        }

        // 4. HTML Format & text/html (<img src/data-src/srcset="data:image/..." or "https://...">) — Google Images / Chrome / Edge / Firefox!
        for fmt_name in ["HTML Format", "text/html"] {
            let cf_html = reg_fmt(fmt_name);
            if let Some(html_bytes) = get_data_bytes(obj, cf_html, -1) {
                let raw = String::from_utf8_lossy(&html_bytes);
                for candidate in extract_candidate_urls_from_html(&raw) {
                    if handle_dropped_url_or_data(&candidate, tx, hwnd_raw) {
                        return true;
                    }
                }
            }
        }

        // 5. text/uri-list (multi-file or URL drag from browsers / Linux-style apps)
        let cf_uri_list = reg_fmt("text/uri-list");
        if let Some(uri_bytes) = get_data_bytes(obj, cf_uri_list, -1) {
            let raw = String::from_utf8_lossy(&uri_bytes);
            let mut any = false;
            for line in raw.lines() {
                let t = line.trim();
                if t.is_empty() || t.starts_with('#') {
                    continue;
                }
                if handle_dropped_url_or_data(t, tx, hwnd_raw) {
                    any = true;
                }
            }
            if any {
                return true;
            }
        }

        // 6. UniformResourceLocatorW / CF_UNICODETEXT (UTF-16) and UniformResourceLocator / CF_TEXT (ANSI/UTF-8)
        let cf_url_w = reg_fmt("UniformResourceLocatorW");
        for cf in [cf_url_w, CF_UNICODETEXT_ID] {
            if let Some(bytes) = get_data_bytes(obj, cf, -1)
                && let Some(text) = utf16_bytes_to_string(&bytes)
            {
                let trimmed = text.trim();
                if handle_dropped_url_or_data(trimmed, tx, hwnd_raw) {
                    return true;
                }
            }
        }
        let cf_url_a = reg_fmt("UniformResourceLocator");
        for cf in [cf_url_a, CF_TEXT_ID] {
            if let Some(bytes) = get_data_bytes(obj, cf, -1) {
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                let text = String::from_utf8_lossy(&bytes[..end]);
                let trimmed = text.trim();
                if handle_dropped_url_or_data(trimmed, tx, hwnd_raw) {
                    return true;
                }
            }
        }

        // 7. CF_DIBV5 / CF_DIB bitmap fallback
        for cf in [CF_DIBV5_ID, CF_DIB_ID] {
            if let Some(dib_bytes) = get_data_bytes(obj, cf, -1)
                && let Some((w, h, rgba)) = decode_dib_to_rgba(&dib_bytes)
            {
                let _ = tx.send(ExternalDropItem::RgbaImage {
                    name: "DroppedImage".to_owned(),
                    width: w,
                    height: h,
                    rgba,
                });
                return true;
            }
        }

        false
    }

    fn utf16_bytes_to_string(bytes: &[u8]) -> Option<String> {
        if bytes.len() < 2 {
            return None;
        }
        let mut u16s = Vec::with_capacity(bytes.len() / 2);
        for chunk in bytes.chunks_exact(2) {
            let v = u16::from_le_bytes([chunk[0], chunk[1]]);
            if v == 0 {
                break;
            }
            u16s.push(v);
        }
        Some(String::from_utf16_lossy(&u16s))
    }

    fn unescape_html_attr(raw: &str) -> String {
        raw.replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&#x27;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
    }

    /// Scans HTML drag fragments for ALL image URLs (`<img data-iurl / data-src / src / srcset>`)
    /// plus anchor `href=` links (including Google `imgres?imgurl=...` wrappers).
    fn extract_candidate_urls_from_html(html: &str) -> Vec<String> {
        let mut out = Vec::new();
        let lower = html.to_ascii_lowercase();

        let extract_attr = |tag_lower: &str, tag_orig: &str, attr: &str| -> Option<String> {
            for quote in ['"', '\''] {
                let pat = format!("{attr}={quote}");
                if let Some(p) = tag_lower.find(&pat) {
                    let val_start = p + pat.len();
                    if let Some(rel_end) = tag_orig[val_start..].find(quote) {
                        let v = unescape_html_attr(tag_orig[val_start..val_start + rel_end].trim());
                        if !v.is_empty() {
                            return Some(v);
                        }
                    }
                }
            }
            None
        };

        // Pass 1: Every <img ...> tag (prefer full-res data-iurl / data-src / src, then srcset)
        let mut search_from = 0usize;
        while let Some(rel) = lower[search_from..].find("<img") {
            let start = search_from + rel;
            let Some(end_rel) = lower[start..].find('>') else {
                break;
            };
            let tag_lower = &lower[start..start + end_rel];
            let tag_orig = &html[start..start + end_rel];
            for attr in ["data-iurl", "data-src", "src"] {
                if let Some(u) = extract_attr(tag_lower, tag_orig, attr) {
                    out.push(u);
                }
            }
            if let Some(srcset) = extract_attr(tag_lower, tag_orig, "srcset") {
                // Pick the highest-resolution (last) URL in srcset
                if let Some(last_entry) = srcset.split(',').rev().find(|e| !e.trim().is_empty())
                    && let Some(u) = last_entry.split_whitespace().next()
                {
                    out.push(u.to_owned());
                }
            }
            search_from = start + end_rel + 1;
        }

        // Pass 2: Any <a href=...> (catches Google Images wrapped links)
        search_from = 0;
        while let Some(rel) = lower[search_from..].find("<a ") {
            let start = search_from + rel;
            let Some(end_rel) = lower[start..].find('>') else {
                break;
            };
            let tag_lower = &lower[start..start + end_rel];
            let tag_orig = &html[start..start + end_rel];
            if let Some(u) = extract_attr(tag_lower, tag_orig, "href") {
                out.push(u);
            }
            search_from = start + end_rel + 1;
        }

        out
    }

    /// Unwraps Google Images (`imgres?imgurl=...`), Google redirect (`url?url=...`),
    /// Bing Images (`mediaurl=...`), and DuckDuckGo (`uddg=...`) URLs into the direct image URL.
    fn unwrap_search_engine_image_url(url: &str) -> String {
        let Some((_, query)) = url.split_once('?') else {
            return url.to_owned();
        };
        for param_key in ["imgurl=", "mediaurl=", "url=", "uddg="] {
            for part in query.split('&') {
                if let Some(val) = part.strip_prefix(param_key) {
                    let decoded = percent_decode(val);
                    if decoded.starts_with("http://") || decoded.starts_with("https://") {
                        return decoded;
                    }
                }
            }
        }
        url.to_owned()
    }

    fn handle_dropped_url_or_data(
        src: &str,
        tx: &mpsc::Sender<ExternalDropItem>,
        hwnd_raw: isize,
    ) -> bool {
        let s = src.trim().trim_matches('"').trim();
        if s.is_empty() {
            return false;
        }
        if let Some(rest) = s.strip_prefix("data:") {
            // data:image/png;base64,... or data:image/svg+xml,...
            if let Some((meta, payload)) = rest.split_once(',') {
                let meta_l = meta.to_ascii_lowercase();
                if meta_l.contains("image/") {
                    let bytes_opt = if meta_l.contains("base64") {
                        decode_base64(payload)
                    } else {
                        Some(percent_decode(payload).into_bytes())
                    };
                    if let Some(bytes) = bytes_opt {
                        let ext = if meta_l.contains("svg") {
                            "svg"
                        } else if meta_l.contains("jpeg") || meta_l.contains("jpg") {
                            "jpg"
                        } else if meta_l.contains("webp") {
                            "webp"
                        } else {
                            "png"
                        };
                        let _ = tx.send(ExternalDropItem::ImageBytes {
                            name: format!("WebImage.{ext}"),
                            bytes,
                        });
                        return true;
                    }
                }
            }
            return false;
        }
        if let Some(file_url) = s.strip_prefix("file:///") {
            let decoded = percent_decode(file_url).replace('/', "\\");
            let p = PathBuf::from(decoded);
            if p.is_file() {
                let _ = tx.send(ExternalDropItem::FilePath(p));
                return true;
            }
            return false;
        }
        if let Some(file_unc) = s.strip_prefix("file://") {
            let decoded = format!(r"\\{}", percent_decode(file_unc).replace('/', "\\"));
            let p = PathBuf::from(decoded);
            if p.is_file() {
                let _ = tx.send(ExternalDropItem::FilePath(p));
                return true;
            }
            return false;
        }
        let normalized = if s.starts_with("//") {
            format!("https:{s}")
        } else {
            s.to_owned()
        };
        if normalized.starts_with("http://") || normalized.starts_with("https://") {
            let direct_url = unwrap_search_engine_image_url(&normalized);
            let tx_bg = tx.clone();
            std::thread::spawn(move || {
                match download_url_bytes(&direct_url) {
                    Ok(bytes) => {
                        let name = direct_url
                            .split('?')
                            .next()
                            .and_then(|u| u.rsplit('/').next())
                            .map(percent_decode)
                            .filter(|n| !n.is_empty() && n.len() <= 96)
                            .unwrap_or_else(|| "WebDrop".to_owned());
                        let _ = tx_bg.send(ExternalDropItem::FileBytes { name, bytes });
                    }
                    Err(err) => {
                        let _ = tx_bg.send(ExternalDropItem::Error(err));
                    }
                }
                // Wake Bevy's reactive_low_power loop immediately when the async download finishes!
                wake_window(hwnd_raw);
            });
            return true;
        }
        let local = PathBuf::from(s);
        if local.is_file() {
            let _ = tx.send(ExternalDropItem::FilePath(local));
            return true;
        }
        false
    }

    fn download_via_wininet(url: &str) -> Result<Vec<u8>, String> {
        let agent: Vec<u16> =
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36\0"
                .encode_utf16()
                .collect();
        let wide_url: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        let headers: Vec<u16> = "Accept: image/webp,image/png,image/jpeg,image/*,*/*;q=0.8\r\n\0"
            .encode_utf16()
            .collect();

        unsafe {
            let h_inet = InternetOpenW(
                agent.as_ptr(),
                INTERNET_OPEN_TYPE_PRECONFIG,
                std::ptr::null(),
                std::ptr::null(),
                0,
            );
            if h_inet.is_null() {
                return Err("WinINet initialization failed".to_owned());
            }
            let mut flags = INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_UI;
            if url.starts_with("https://") {
                flags |= INTERNET_FLAG_SECURE;
            }
            let h_url = InternetOpenUrlW(
                h_inet,
                wide_url.as_ptr(),
                headers.as_ptr(),
                (headers.len().saturating_sub(1)) as u32,
                flags,
                0,
            );
            if h_url.is_null() {
                let _ = InternetCloseHandle(h_inet);
                return Err("WinINet could not open dropped URL".to_owned());
            }

            let mut out = Vec::new();
            let mut buf = [0u8; 32768];
            loop {
                let mut bytes_read: u32 = 0;
                let ok = InternetReadFile(
                    h_url,
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    &mut bytes_read,
                );
                if ok == 0 || bytes_read == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..bytes_read as usize]);
                if out.len() > 128 * 1024 * 1024 {
                    break;
                }
            }
            let _ = InternetCloseHandle(h_url);
            let _ = InternetCloseHandle(h_inet);
            if out.is_empty() {
                Err("Downloaded web resource was empty".to_owned())
            } else {
                Ok(out)
            }
        }
    }

    fn download_url_bytes(url: &str) -> Result<Vec<u8>, String> {
        // Prefer WinINet with browser User-Agent (handles Google/CDN TLS + User-Agent checks reliably),
        // then fall back to urlmon's URLOpenBlockingStreamW.
        if let Ok(bytes) = download_via_wininet(url) {
            return Ok(bytes);
        }

        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        struct ComGuard;
        impl Drop for ComGuard {
            fn drop(&mut self) {
                unsafe {
                    CoUninitialize();
                }
            }
        }
        let _guard = ComGuard;

        let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        let mut stream_opt: Option<IStream> = None;
        let hr = unsafe {
            URLOpenBlockingStreamW(
                std::ptr::null_mut(),
                PCWSTR(wide.as_ptr()),
                &mut stream_opt,
                0,
                std::ptr::null_mut(),
            )
        };
        if hr.is_err() {
            return Err(format!("Failed downloading dropped web asset ({hr:?})"));
        }
        let stream = stream_opt.ok_or_else(|| "Empty download stream".to_owned())?;
        read_istream_all(&stream).ok_or_else(|| "Downloaded web asset was empty".to_owned())
    }

    fn percent_decode(s: &str) -> String {
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%'
                && i + 2 < bytes.len()
                && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
            {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn hex_val(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }

    fn decode_base64(input: &str) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(input.len() * 3 / 4);
        let mut buf: u32 = 0;
        let mut bits: u8 = 0;
        for b in input.bytes() {
            let val = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                b'=' => break,
                b' ' | b'\r' | b'\n' | b'\t' => continue,
                _ => return None,
            };
            buf = (buf << 6) | (val as u32);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push(((buf >> bits) & 0xFF) as u8);
            }
        }
        (!out.is_empty()).then_some(out)
    }

    fn decode_dib_to_rgba(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
        if dib.len() < std::mem::size_of::<BITMAPINFOHEADER>() {
            return None;
        }
        let hdr: BITMAPINFOHEADER =
            unsafe { std::ptr::read_unaligned(dib.as_ptr() as *const BITMAPINFOHEADER) };
        let hdr_size = hdr.biSize as usize;
        if hdr_size < std::mem::size_of::<BITMAPINFOHEADER>() || hdr_size > dib.len() {
            return None;
        }
        let width = hdr.biWidth;
        if width <= 0 || width > 16384 || hdr.biHeight == 0 || hdr.biHeight.abs() > 16384 {
            return None;
        }
        let w = width as u32;
        let top_down = hdr.biHeight < 0;
        let h = hdr.biHeight.unsigned_abs();
        let bpp = hdr.biBitCount;
        let comp = hdr.biCompression;
        if bpp != 24 && bpp != 32 {
            return None;
        }
        if comp != BI_RGB.0 && comp != BI_BITFIELDS.0 {
            return None;
        }

        let mask_extra = if comp == BI_BITFIELDS.0 && hdr_size == std::mem::size_of::<BITMAPINFOHEADER>() {
            12usize
        } else {
            0usize
        };
        let (r_mask, g_mask, b_mask, a_mask) = if comp == BI_BITFIELDS.0
            && dib.len() >= std::mem::size_of::<BITMAPV5HEADER>()
            && hdr_size >= std::mem::size_of::<BITMAPV5HEADER>()
        {
            let v5: BITMAPV5HEADER =
                unsafe { std::ptr::read_unaligned(dib.as_ptr() as *const BITMAPV5HEADER) };
            (v5.bV5RedMask, v5.bV5GreenMask, v5.bV5BlueMask, v5.bV5AlphaMask)
        } else {
            (0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000)
        };

        let pixel_off = hdr_size + mask_extra;
        let bytes_per_px = (bpp / 8) as usize;
        let row_stride = ((w as usize * bpp as usize + 31) / 32) * 4;
        if pixel_off + row_stride * (h as usize) > dib.len() {
            return None;
        }
        let pixels = &dib[pixel_off..];
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];

        let extract_ch = |px: u32, mask: u32| -> u8 {
            if mask == 0 {
                return 255;
            }
            let shift = mask.trailing_zeros();
            let bits = (mask >> shift).count_ones();
            if bits == 0 {
                return 255;
            }
            let v = (px & mask) >> shift;
            ((v * 255) / ((1u32 << bits) - 1).max(1)) as u8
        };

        let mut any_alpha = false;
        for y in 0..h {
            let src_y = if top_down { y } else { h - 1 - y };
            let src_row = &pixels[(src_y as usize) * row_stride..];
            let dst_row = &mut rgba[(y as usize) * (w as usize) * 4..];
            for x in 0..(w as usize) {
                let s = &src_row[x * bytes_per_px..];
                let d = &mut dst_row[x * 4..x * 4 + 4];
                if bpp == 24 {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 255;
                } else if comp == BI_BITFIELDS.0 {
                    let px = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                    d[0] = extract_ch(px, r_mask);
                    d[1] = extract_ch(px, g_mask);
                    d[2] = extract_ch(px, b_mask);
                    let a = if a_mask != 0 { extract_ch(px, a_mask) } else { 255 };
                    if a != 0 {
                        any_alpha = true;
                    }
                    d[3] = a;
                } else {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    let a = s[3];
                    if a != 0 {
                        any_alpha = true;
                    }
                    d[3] = a;
                }
            }
        }
        // Many Windows apps leave alpha=0 in 32-bit DIBs; normalize opaque when all alpha==0
        if bpp == 32 && !any_alpha {
            for px in rgba.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
        Some((w, h, rgba))
    }
}

/// Runs strictly on the main UI thread (via `NonSend<WinDropMainThread>`) so `WINIT_WINDOWS`
/// is always populated when registering our Windows OLE `IDropTarget`.
pub fn ensure_windows_drop_target_system(
    _main_thread: NonSend<WinDropMainThread>,
    primary_q: Query<Entity, With<PrimaryWindow>>,
    mut channel: ResMut<ExternalDropChannel>,
) {
    #[cfg(windows)]
    if let Ok(ent) = primary_q.single() {
        win32::ensure_registered(ent, &mut channel);
    }
    #[cfg(not(windows))]
    let _ = (primary_q, channel);
}
