#![windows_subsystem = "windows"]
mod anim;
mod config;

use std::{cell::RefCell, ffi::c_void, mem::zeroed, path::Path, ptr::{null, null_mut}};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, System::{LibraryLoader::*, Registry::*, Threading::*},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*}};

struct Item { path: String, icon: HICON, scale: anim::Spring, bounce: f32, running: HWND, x: f32, w: f32 }

struct Dock { cfg: config::Config, items: Vec<Item>, dc: HDC, bits: *mut u32, w: i32, h: i32, top: i32, dpi: f32,
    hover: Option<usize>, drag: Option<usize>, ticks: u32, dirty: bool }

thread_local!(static DOCK: RefCell<Option<Dock>> = const { RefCell::new(None) });

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

fn with<R>(f: impl FnOnce(&mut Dock) -> R) -> Option<R> {
    DOCK.with(|d| d.try_borrow_mut().ok().and_then(|mut d| d.as_mut().map(f)))
}

unsafe fn item(path: &str) -> Item {
    let mut icon: HICON = null_mut();
    if !path.starts_with('@') {
        PrivateExtractIconsW(wide(path).as_ptr(), 0, 128, 128, &mut icon, null_mut(), 1, 0);
        if icon.is_null() {
            let mut info: SHFILEINFOW = zeroed();
            SHGetFileInfoW(wide(path).as_ptr(), 0, &mut info, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
            icon = info.hIcon;
        }
    }
    Item { path: path.into(), icon, scale: anim::Spring::new(1.0), bounce: 1.0, running: null_mut(), x: 0.0, w: 0.0 }
}

unsafe extern "system" fn enum_cb(hwnd: HWND, out: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() || GetWindowTextLengthW(hwnd) == 0
        || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 { return 1; }
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if !p.is_null() {
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len) != 0 {
            (*(out as *mut Vec<(String, HWND)>)).push((String::from_utf16_lossy(&buf[..len as usize]).to_lowercase(), hwnd));
        }
        CloseHandle(p);
    }
    1
}

impl Dock {
    unsafe fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, rgb: [u32; 3], alpha: f32) {
        let buf = std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize);
        for py in (y as i32).max(0)..((y + h).ceil() as i32).min(self.h) {
            for px in (x as i32).max(0)..((x + w).ceil() as i32).min(self.w) {
                let dx = ((px as f32 + 0.5 - x - w / 2.0).abs() - (w / 2.0 - r)).max(0.0);
                let dy = ((py as f32 + 0.5 - y - h / 2.0).abs() - (h / 2.0 - r)).max(0.0);
                let a = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0) * alpha;
                let p = &mut buf[(py * self.w + px) as usize];
                let mix = |shift: u32, c: f32| ((c * a + ((*p >> shift) & 255) as f32 * (1.0 - a)) as u32) << shift;
                *p = mix(24, 255.0) | mix(16, rgb[0] as f32) | mix(8, rgb[1] as f32) | mix(0, rgb[2] as f32);
            }
        }
    }

    unsafe fn tick(&mut self, hwnd: HWND) {
        if self.ticks % 60 == 0 {
            let mut list: Vec<(String, HWND)> = vec![];
            EnumWindows(Some(enum_cb), &mut list as *mut _ as LPARAM);
            for it in &mut self.items {
                let path = it.path.to_lowercase();
                let found = list.iter().find(|(p, _)| *p == path).map_or(null_mut(), |f| f.1);
                self.dirty |= found != it.running;
                it.running = found;
            }
        }
        self.ticks = self.ticks.wrapping_add(1);

        let size = self.cfg.size as f32 * self.dpi;
        let (gap, pad, margin) = (8.0 * self.dpi, 10.0 * self.dpi, self.cfg.margin as f32 * self.dpi);
        let n = self.items.len() as f32;
        let rest = (self.w as f32 - n * (size + gap)) / 2.0;
        let mut c: POINT = zeroed();
        GetCursorPos(&mut c);
        let (mx, my) = (c.x as f32, (c.y - self.top) as f32);
        let near = my > self.h as f32 - margin - size * 1.8 && my < self.h as f32 && mx > rest - size && mx < self.w as f32 - rest + size;

        let mut moving = false;
        for (i, it) in self.items.iter_mut().enumerate() {
            let center = rest + (i as f32 + 0.5) * (size + gap);
            let target = if near { anim::magnify(mx - center, size * 2.8) } else { 1.0 };
            moving |= it.scale.step(target, 0.016);
            if it.bounce < 1.0 { it.bounce += 0.02; moving = true; }
        }
        let total: f32 = self.items.iter().map(|i| size * i.scale.x + gap).sum();
        let mut x = (self.w as f32 - total) / 2.0;
        let mut hover = None;
        for (i, it) in self.items.iter_mut().enumerate() {
            it.w = size * it.scale.x;
            it.x = x + gap / 2.0;
            if near && mx >= x && mx < x + it.w + gap { hover = Some(i); }
            x += it.w + gap;
        }
        if !moving && hover == self.hover && !self.dirty { return; }
        (self.hover, self.dirty) = (hover, false);

        std::ptr::write_bytes(self.bits, 0, (self.w * self.h) as usize);
        let base = self.h as f32 - margin - pad;
        self.fill((self.w as f32 - total) / 2.0 - pad, base - size - pad, total + 2.0 * pad, size + 2.0 * pad, 18.0 * self.dpi,
            [40, 40, 48], self.cfg.opacity as f32 / 0.55);
        for i in 0..self.items.len() {
            let it = &self.items[i];
            let (ix, w, icon, running, start) = (it.x, it.w, it.icon, !it.running.is_null(), it.path == "@start");
            let jump = (it.bounce * std::f32::consts::PI * 3.0).sin().abs() * (1.0 - it.bounce) * size * 0.6;
            let y = base - w - jump - (it.scale.x - 1.0) * size * 0.15;
            if !icon.is_null() {
                DrawIconEx(self.dc, ix as i32, y as i32, icon, w as i32, w as i32, 0, null_mut(), DI_NORMAL);
            } else {
                self.fill(ix, y, w, w, w * 0.22, [0, 120, 215], 1.0);
                if start {
                    for k in 0..4 {
                        let (cx, cy) = ((k % 2) as f32, (k / 2) as f32);
                        self.fill(ix + w * (0.24 + cx * 0.28), y + w * (0.24 + cy * 0.28), w * 0.24, w * 0.24, 1.0, [255; 3], 1.0);
                    }
                } else {
                    self.fill(ix + w * 0.22, y + w * 0.22, w * 0.45, w * 0.45, w * 0.22, [255; 3], 1.0);
                    self.fill(ix + w * 0.30, y + w * 0.30, w * 0.29, w * 0.29, w * 0.14, [0, 120, 215], 1.0);
                    self.fill(ix + w * 0.60, y + w * 0.60, w * 0.18, w * 0.18, w * 0.05, [255; 3], 1.0);
                }
            }
            if running {
                let d = 5.0 * self.dpi;
                self.fill(ix + (w - d) / 2.0, base + 2.0 * self.dpi, d, d, d / 2.0, [255; 3], 1.0);
            }
        }
        if let Some(i) = self.hover {
            let p = self.items[i].path.clone();
            let name = match p.as_str() {
                "@start" => "Пуск".into(),
                "@search" => "Поиск".into(),
                _ => Path::new(&p).file_stem().map_or(p.clone(), |s| s.to_string_lossy().into_owned()),
            };
            let tw = (name.chars().count() as f32 * 9.0 + 24.0) * self.dpi;
            let left = self.items[i].x + self.items[i].w / 2.0 - tw / 2.0;
            let top = base - size * 1.7 - 40.0 * self.dpi;
            let mut r = RECT { left: left as i32, top: top as i32, right: (left + tw) as i32, bottom: (top + 26.0 * self.dpi) as i32 };
            self.fill(left, top, tw, 26.0 * self.dpi, 0.0, [30, 30, 34], 1.0);
            let text = wide(&name);
            DrawTextW(self.dc, text.as_ptr(), -1, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            GdiFlush();
            for y in r.top.max(0)..r.bottom.min(self.h) {
                for x in r.left.max(0)..r.right.min(self.w) { *self.bits.add((y * self.w + x) as usize) |= 0xff00_0000; }
            }
        }
        let size = SIZE { cx: self.w, cy: self.h };
        let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: (self.cfg.opacity * 255 / 100) as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
        UpdateLayeredWindow(hwnd, null_mut(), &POINT { x: 0, y: self.top }, &size, self.dc, &POINT { x: 0, y: 0 }, 0, &blend, ULW_ALPHA);
    }

    fn changed(&mut self) {
        self.cfg.items = self.items.iter().map(|i| i.path.clone()).collect();
        self.cfg.save();
        (self.dirty, self.ticks) = (true, 0);
    }
}

unsafe fn key(vk: u16, up: bool) { keybd_event(vk as u8, 0, if up { KEYEVENTF_KEYUP } else { 0 }, 0); }

unsafe fn open(path: &str, running: HWND) {
    if path.starts_with('@') {
        key(VK_LWIN, false);
        if path == "@search" { key(b'S' as u16, false); key(b'S' as u16, true); }
        key(VK_LWIN, true);
    } else if !running.is_null() {
        if IsIconic(running) != 0 { ShowWindow(running, SW_RESTORE); }
        SetForegroundWindow(running);
    } else {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(path).as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APP: &str = "RustMacDock";

unsafe fn autostart_on() -> bool {
    RegGetValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(APP).as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), null_mut()) == 0
}

unsafe fn menu(hwnd: HWND) {
    let target = with(|d| d.hover).flatten();
    let auto = autostart_on();
    let m = CreatePopupMenu();
    for (id, text) in [(1, "Открепить"), (2, "Крупнее"), (3, "Мельче"), (4, "Плотнее фон"), (5, "Прозрачнее"), (6, "Выше"), (7, "Ниже"), (8, "Автозапуск"), (9, "Выход")] {
        let flags = if id == 8 && auto { MF_CHECKED } else { MF_STRING };
        AppendMenuW(m, flags, id, wide(text).as_ptr());
    }
    let mut c: POINT = zeroed();
    GetCursorPos(&mut c);
    SetForegroundWindow(hwnd);
    let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_BOTTOMALIGN, c.x, c.y, 0, hwnd, null());
    DestroyMenu(m);
    if id == 9 { DestroyWindow(hwnd); return; }
    if id == 8 {
        if auto {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(APP).as_ptr());
        } else if let Ok(exe) = std::env::current_exe() {
            let v = wide(&format!("\"{}\"", exe.display()));
            RegSetKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(APP).as_ptr(), REG_SZ, v.as_ptr() as *const c_void, (v.len() * 2) as u32);
        }
        return;
    }
    with(|d| {
        match id {
            1 => if let Some(i) = target { if d.items.len() > 1 { let it = d.items.remove(i); if !it.icon.is_null() { DestroyIcon(it.icon); } } },
            2 => d.cfg.size = (d.cfg.size + 8).min(96),
            3 => d.cfg.size = (d.cfg.size - 8).max(24),
            4 => d.cfg.opacity = (d.cfg.opacity + 15).min(100),
            5 => d.cfg.opacity = (d.cfg.opacity - 15).max(10),
            6 => d.cfg.margin = (d.cfg.margin + 8).min(60),
            7 => d.cfg.margin = (d.cfg.margin - 8).max(0),
            _ => return,
        }
        d.changed();
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => { with(|d| d.tick(hwnd)); }
        WM_LBUTTONDOWN => { with(|d| d.drag = d.hover); }
        WM_LBUTTONUP => {
            let action = with(|d| {
                let (from, to) = (d.drag.take()?, d.hover?);
                if from >= d.items.len() || to >= d.items.len() { return None; }
                if from != to { let it = d.items.remove(from); d.items.insert(to, it); d.changed(); return None; }
                let it = &mut d.items[to];
                it.bounce = 0.0;
                Some((it.path.clone(), it.running))
            }).flatten();
            if let Some((path, running)) = action { open(&path, running); }
        }
        WM_RBUTTONUP => menu(hwnd),
        WM_DROPFILES => {
            let drop = wp as HDROP;
            let mut buf = [0u16; 520];
            for i in 0..DragQueryFileW(drop, u32::MAX, null_mut(), 0) {
                let len = DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32) as usize;
                let it = item(&String::from_utf16_lossy(&buf[..len]));
                with(|d| { d.items.push(it); d.changed(); });
            }
            DragFinish(drop);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let class = wide("RustMacDock");
        let mut wc: WNDCLASSW = zeroed();
               wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class.as_ptr(), class.as_ptr(),
            WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), instance, null());

        let dpi = GetDpiForSystem() as f32 / 96.0;
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), (280.0 * dpi) as i32);
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        (bi.bmiHeader.biWidth, bi.bmiHeader.biHeight, bi.bmiHeader.biPlanes, bi.bmiHeader.biBitCount) = (w, -h, 1, 32);
        let dc = CreateCompatibleDC(null_mut());
        let mut bits: *mut c_void = null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if hwnd.is_null() || bmp.is_null() { return; }
        SelectObject(dc, bmp);
        SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
        SetBkMode(dc, 1);
        SetTextColor(dc, 0x00ff_ffff);

        let cfg = config::Config::load();
        let items = cfg.items.iter().map(|p| item(p)).collect();
        DOCK.with(|d| *d.borrow_mut() = Some(Dock { cfg, items, dc, bits: bits as *mut u32, w, h,
            top: GetSystemMetrics(SM_CYSCREEN) - h, dpi, hover: None, drag: None, ticks: 0, dirty: true }));
        DragAcceptFiles(hwnd, 1);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
               SetTimer(hwnd, 1, 16, None);
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
            taskbar(false);
        }
        taskbar(true);
    }
}

unsafe fn taskbar(show: bool) {
    let bar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
    if bar.is_null() { return; }
    if show {
        SetWindowRgn(bar, null_mut(), 1);
        return;
    }
    let tray = FindWindowExW(bar, null_mut(), wide("TrayNotifyWnd").as_ptr(), null());
    let (mut b, mut t, mut now): (RECT, RECT, RECT) = (zeroed(), zeroed(), zeroed());
    if tray.is_null() || GetWindowRect(bar, &mut b) == 0 || GetWindowRect(tray, &mut t) == 0 { return; }
    let left = t.left - b.left;
    if GetWindowRgnBox(bar, &mut now) == 0 || now.left != left {
        ShowWindow(bar, SW_SHOWNOACTIVATE);
        SetWindowRgn(bar, CreateRectRgn(left, 0, t.right - b.left, b.bottom - b.top), 1);
    }
}

unsafe fn taskbar(show: bool) {
    for class in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        let h = FindWindowW(wide(class).as_ptr(), null());
        if !h.is_null() {
            ShowWindow(h, if show { SW_SHOW } else { SW_HIDE });
        }
    }
}
