//! Minimal runtime FFI to Looking Glass Bridge (`bridge_inproc.dll`).
//!
//! The DLL is loaded at runtime from the Bridge install folder, so nothing is
//! linked at build time. Signatures follow `runtime/bridge.h` (Bridge 2.6.3).
//! On Windows `unsigned long` is 32-bit, `wchar_t` is UTF-16, C++ `bool` is 1 byte.

use anyhow::{anyhow, bail, Context, Result};
use libloading::Library;
use std::path::{Path, PathBuf};

pub type WindowHandle = u32;

/// `PixelFormats::RGBA` (== GL_RGBA).
pub const PIXEL_FORMAT_RGBA: u32 = 0x1908;

type FnInit = unsafe extern "C" fn(*const u16) -> bool;
type FnVoid = unsafe extern "C" fn() -> bool;
type FnGetDisplays = unsafe extern "C" fn(*mut i32, *mut u32) -> bool;
type FnDisplayString = unsafe extern "C" fn(u32, *mut i32, *mut u16) -> bool;
type FnInstanceWindowGl = unsafe extern "C" fn(*mut WindowHandle, u32) -> bool;
type FnDefaultQuilt =
    unsafe extern "C" fn(WindowHandle, *mut f32, *mut i32, *mut i32, *mut i32, *mut i32) -> bool;
type FnWndF32 = unsafe extern "C" fn(WindowHandle, *mut f32) -> bool;
type FnWndU32 = unsafe extern "C" fn(WindowHandle, *mut u32) -> bool;
type FnWndDims = unsafe extern "C" fn(WindowHandle, *mut u32, *mut u32) -> bool;
type FnDrawQuiltGl =
    unsafe extern "C" fn(WindowHandle, u64, u32, u32, u32, u32, u32, f32, f32) -> bool;

/// Everything we need to render a quilt for one Looking Glass window.
#[derive(Debug, Clone)]
pub struct DisplaySettings {
    pub name: String,
    pub quilt_width: i32,
    pub quilt_height: i32,
    pub vx: i32,
    pub vy: i32,
    pub quilt_aspect: f32,
    pub display_aspect: f32,
    pub viewcone: f32,
    pub max_texture_size: u32,
    pub output_width: u32,
    pub output_height: u32,
}

pub struct Bridge {
    uninit: FnVoid,
    draw_quilt: FnDrawQuiltGl,
    pub wnd: WindowHandle,
    pub settings: DisplaySettings,
    pub dir: PathBuf,
    _lib: Library,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Newest `Looking Glass Bridge <version>` folder under Program Files that has
/// `bridge_inproc.dll`. `SC_HOLO_BRIDGE_DIR` overrides.
pub fn find_install_dir() -> Result<PathBuf> {
    if let Ok(dir) = std::env::var("SC_HOLO_BRIDGE_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    let root = Path::new(&pf).join("Looking Glass");
    let mut best: Option<(Vec<u32>, PathBuf)> = None;
    for entry in std::fs::read_dir(&root).with_context(|| format!("reading {}", root.display()))? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let Some(ver) = name.strip_prefix("Looking Glass Bridge ") else { continue };
        if !path.join("bridge_inproc.dll").is_file() {
            continue;
        }
        let v: Vec<u32> = ver.split('.').map(|p| p.parse().unwrap_or(0)).collect();
        if best.as_ref().map_or(true, |(bv, _)| v > *bv) {
            best = Some((v, path));
        }
    }
    best.map(|(_, p)| p)
        .ok_or_else(|| anyhow!("no Looking Glass Bridge install with bridge_inproc.dll under {}", root.display()))
}

unsafe fn sym<T: Copy>(lib: &Library, name: &str) -> Result<T> {
    let s: libloading::Symbol<T> = lib
        .get(name.as_bytes())
        .with_context(|| format!("bridge_inproc.dll has no export `{name}`"))?;
    Ok(*s)
}

fn read_wstring(f: FnDisplayString, display: u32) -> String {
    unsafe {
        let mut n: i32 = 0;
        if !f(display, &mut n, std::ptr::null_mut()) || n <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; n as usize];
        if !f(display, &mut n, buf.as_mut_ptr()) {
            return String::new();
        }
        String::from_utf16_lossy(&buf).trim_end_matches('\0').to_string()
    }
}

impl Bridge {
    /// Loads Bridge, initializes it and opens the GL window on the first Looking
    /// Glass display. Our GL context must be current on this thread.
    pub fn open(app_name: &str) -> Result<Self> {
        let dir = find_install_dir()?;
        let dll = dir.join("bridge_inproc.dll");
        trace(&format!("loading {}", dll.display()));
        let lib: Library = unsafe {
            // Bridge's own dependencies (SDL2, ffmpeg, ...) live next to the DLL.
            let wdir = wide(&dir.to_string_lossy());
            windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW(wdir.as_ptr());
            libloading::os::windows::Library::load_with_flags(
                &dll,
                libloading::os::windows::LOAD_WITH_ALTERED_SEARCH_PATH,
            )
            .with_context(|| format!("loading {}", dll.display()))?
            .into()
        };

        unsafe {
            let init: FnInit = sym(&lib, "initialize_bridge")?;
            let uninit: FnVoid = sym(&lib, "uninitialize_bridge")?;
            let get_displays: FnGetDisplays = sym(&lib, "get_displays")?;
            let name_for_display: FnDisplayString = sym(&lib, "get_device_name_for_display")?;
            let instance_window_gl: FnInstanceWindowGl = sym(&lib, "instance_window_gl")?;
            let default_quilt: FnDefaultQuilt = sym(&lib, "get_default_quilt_settings")?;
            let get_viewcone: FnWndF32 = sym(&lib, "get_viewcone")?;
            let get_displayaspect: FnWndF32 = sym(&lib, "get_displayaspect")?;
            let get_max_tex: FnWndU32 = sym(&lib, "get_max_texture_size")?;
            let get_dims: FnWndDims = sym(&lib, "get_window_dimensions")?;
            let draw_quilt: FnDrawQuiltGl = sym(&lib, "draw_interop_quilt_texture_gl")?;

            trace("calling initialize_bridge");
            let app = wide(app_name);
            if !init(app.as_ptr()) {
                bail!("initialize_bridge failed (is Looking Glass Bridge installed and up to date?)");
            }

            let mut count: i32 = 0;
            trace("initialize_bridge ok; calling get_displays");
            get_displays(&mut count, std::ptr::null_mut());
            let mut ids = vec![0u32; count.max(0) as usize];
            if count > 0 {
                get_displays(&mut count, ids.as_mut_ptr());
            }
            if ids.is_empty() {
                uninit();
                bail!("Bridge found no Looking Glass display (is the Go connected and in Desktop Mode?)");
            }
            let display = ids[0];
            trace(&format!("{} display(s): {ids:?}", ids.len()));
            let name = read_wstring(name_for_display, display);

            let mut wnd: WindowHandle = 0;
            trace(&format!("display {display} is {name:?}; calling instance_window_gl"));
            if !instance_window_gl(&mut wnd, display) || wnd == 0 {
                uninit();
                bail!("instance_window_gl failed for display {display} ({name})");
            }

            let mut s = DisplaySettings {
                name,
                quilt_width: 0,
                quilt_height: 0,
                vx: 0,
                vy: 0,
                quilt_aspect: 0.0,
                display_aspect: 0.0,
                viewcone: 40.0,
                max_texture_size: 0,
                output_width: 0,
                output_height: 0,
            };
            trace(&format!("instance_window_gl ok, wnd={wnd}"));
            default_quilt(wnd, &mut s.quilt_aspect, &mut s.quilt_width, &mut s.quilt_height, &mut s.vx, &mut s.vy);
            get_viewcone(wnd, &mut s.viewcone);
            get_displayaspect(wnd, &mut s.display_aspect);
            get_max_tex(wnd, &mut s.max_texture_size);
            get_dims(wnd, &mut s.output_width, &mut s.output_height);
            if s.vx <= 0 || s.vy <= 0 || s.quilt_width <= 0 || s.quilt_height <= 0 {
                uninit();
                bail!("Bridge returned unusable quilt settings: {s:?}");
            }

            Ok(Bridge { uninit, draw_quilt, wnd, settings: s, dir, _lib: lib })
        }
    }

    /// Hands a finished quilt texture to Bridge, which interlaces it onto the display.
    pub fn draw_quilt(&self, texture: u32, width: u32, height: u32, vx: u32, vy: u32, aspect: f32, zoom: f32) -> bool {
        unsafe { (self.draw_quilt)(self.wnd, texture as u64, PIXEL_FORMAT_RGBA, width, height, vx, vy, aspect, zoom) }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        unsafe {
            (self.uninit)();
        }
    }
}

/// Step logging for Bridge set-up (also written to sc-holo.log).
fn trace(msg: &str) {
    crate::logging::line(&format!("[bridge] {msg}"));
}
