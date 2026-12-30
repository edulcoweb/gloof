//! Icon extraction: one sharp icon (256 px) per app, in a PNG disk cache (the IPC only carries
//! a **URL**, never pixels).
//!
//! Chain of sources, best quality → fallback: (1) **UWP** `FOLDERID_AppsFolder` + AUMID;
//! (2) **shell on the exe** `IShellItemImageFactory`; (2b) when the exe has no icon of its own, the
//! **Start menu shortcut** that launches it; (3) `WM_GETICON` with a timeout; (4) class icon. `HBITMAP`/`HICON` → BGRA (`GetDIBits`/`DrawIconEx`) → alpha un-premultiplication of the
//! shell surfaces (PARGB) → PNG. Owned `HBITMAP`s are `DeleteObject`-ed; window/class HICONs are
//! **shared** (no destroy).

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use windows::Win32::Foundation::{HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ,
    ReleaseDC, SelectObject,
};
use windows::Win32::UI::Shell::{
    FOLDERID_AppsFolder, IShellItemImageFactory, KF_FLAG_DONT_VERIFY, SHCreateItemFromParsingName,
    SHCreateItemInKnownFolder, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DI_NORMAL, DrawIconEx, GCLP_HICON, GetClassLongPtrW, GetIconInfo, HICON, ICONINFO,
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_GETICON,
};
use windows::core::PCWSTR;

use crate::AppIdentity;

/// `ApplicationFrameHost.exe` hosts the native UWP windows: its icon is the shell's **generic** one
/// (placeholder "grey window + blue rectangle"). Serves as a fast path AND as the **reference** for
/// the generic ([`generic_ref`]) — the same `GetImage` path produces it, so it is directly
/// comparable.
fn is_uwp_frame_host(exe: &str) -> bool {
    std::path::Path::new(exe).file_name().is_some_and(|f| {
        f.to_string_lossy()
            .eq_ignore_ascii_case("applicationframehost.exe")
    })
}

/// 256×256 RGBA of the shell's **generic placeholder**, captured through `ApplicationFrameHost.exe`
/// (a system file that always renders this generic through `GetImage`). `None` if unavailable.
/// Memoized.
fn generic_ref() -> Option<&'static Vec<u8>> {
    static REF: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    REF.get_or_init(|| {
        shell_bgra(ShellSource::ParsingName(
            r"C:\Windows\System32\ApplicationFrameHost.exe",
        ))
        .filter(|(w, h, _)| *w == 256 && *h == 256)
        .map(|(_, _, bgra)| bgra_to_rgba(&bgra, true))
    })
    .as_ref()
}

/// Is a shell icon the **generic placeholder** (to be rejected as a source, whatever exe produces
/// it: `ApplicationFrameHost`, `*.Root.exe` stubs, …)? The generic has sharp edges → a high
/// "sharpness" that would fool the comparison in [`extract`] and beat the real UWP tile. Compared
/// at the 256×256 format only (the one from `GetImage`), mean per-byte diff < threshold (the
/// generic is **deterministic** → almost zero diff against the reference; wide safety threshold).
fn is_generic_placeholder(rgba: &[u8], w: u32, h: u32) -> bool {
    if w != 256 || h != 256 {
        return false;
    }
    let Some(reference) = generic_ref() else {
        return false;
    };
    if reference.len() != rgba.len() {
        return false;
    }
    let sum: u64 = rgba
        .iter()
        .zip(reference)
        .map(|(a, b)| a.abs_diff(*b) as u64)
        .sum();
    (sum as f64 / rgba.len() as f64) < 6.0
}

/// Target size (px). The dock displays big → 256.
const ICON_SIZE: i32 = 256;
/// `E_PENDING`: the data needed is not yet available.
const E_PENDING: windows::core::HRESULT = windows::core::HRESULT(0x8000_000A_u32 as i32);
/// Waits while the shell answers `E_PENDING` for an icon it is still preparing, about 0.6 s in all.
const PENDING_WAITS: [std::time::Duration; 5] = [
    std::time::Duration::from_millis(20),
    std::time::Duration::from_millis(40),
    std::time::Duration::from_millis(80),
    std::time::Duration::from_millis(160),
    std::time::Duration::from_millis(320),
];
/// `WM_GETICON` wParam: the large icon.
const ICON_BIG: usize = 1;
const MAX_ICON_DIMENSION: u32 = 512;
const MAX_PNG_BYTES: usize = 512 * 1024;
const MAX_CACHE_FILES: usize = 512;
const MAX_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const PRUNE_EVERY_NEW_FILES: usize = 32;
/// LRU bound for *incidental* keys only (transient windows, systray owners). Keys the shell is
/// currently displaying are held as display leases instead and are never evicted by this bound.
const MAX_ACTIVE_KEYS: usize = 96;
/// Pruning target, as a fraction of each budget. Stopping exactly at the limit left the cache
/// permanently saturated: every new icon evicted another one, so a dormant pinned entry lost its PNG
/// while its URL was already held by the UI. Pruning below the limit restores headroom instead.
const PRUNE_TARGET_RATIO: f64 = 0.8;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_USE_ID: AtomicU64 = AtomicU64::new(1);
static CACHE_GOVERNOR: LazyLock<Mutex<HashMap<PathBuf, CacheBudget>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static ACTIVE_KEYS: LazyLock<Mutex<HashMap<(PathBuf, String), IconLease>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct IconLease {
    path: PathBuf,
    used: u64,
    /// The shell is currently displaying this key ([`set_display_keys`]). Such a lease is exempt from
    /// the [`MAX_ACTIVE_KEYS`] LRU: its PNG must outlive the URL already handed to the UI.
    displayed: bool,
}

#[derive(Default)]
struct CacheBudget {
    initialized: bool,
    files: usize,
    bytes: u64,
    new_files: usize,
}

/// Result of an extraction.
#[derive(Debug, Clone)]
pub struct IconOutcome {
    /// Source that answered (`uwp` / `shell-exe` / `shortcut` / `wm-geticon` / `class-icon` /
    /// `none`).
    pub source: &'static str,
    pub size: (u32, u32),
    pub png: Option<PathBuf>,
}

/// Extracts a window's icon (by its `id`/HWND) and writes it as a PNG in `cache_dir`, indexed by
/// the identity key. Assumes COM is initialized by the caller.
pub fn extract(
    id: i64,
    identity: &AppIdentity,
    exe: &Option<String>,
    cache_dir: &Path,
) -> IconOutcome {
    let hwnd = HWND(id as *mut core::ffi::c_void);

    // "Shell" sources (256 px, potentially high quality). For a PACKAGED app (AUMID) we ALSO try
    // the exe's icon: the MSIX tile logo is sometimes a small UPSCALED asset (blurry), whereas the
    // exe carries the sharp native icon (packaged Electron case, e.g. Claude). We keep the SHARPER
    // of the two (sharpness score), preferring the official source (uwp) at comparable quality — we
    // switch to the exe only if it is *clearly* sharper (factor 1.15).
    // We REJECT any source that renders the shell's **generic placeholder**
    // ([`is_generic_placeholder`]): its sharp edges give it a "sharpness" (~1404) that beats the
    // real UWP tile (~450-980) in the comparison below. Confirmed cases: UWP windows hosted by
    // `ApplicationFrameHost.exe` (Calculator, Settings) and `*.Root.exe` launcher stubs (WhatsApp)
    // — all render THIS generic. We try `AppsFolder` for **every** AUMID, without presuming its
    // shape. The historical guard `aumid.contains('!')` assumed that an `AppsFolder` AUMID always
    // carries a `!` (`Family!App`). That is false: Firefox derivatives (Zen) declare a
    // **per-profile** AUMID — a hexadecimal string without `!` — that is indeed registered in
    // `AppsFolder` (measured). The guard therefore skipped the only icon source of a pinned AUMID
    // app (it has no exe), and the dock fell back to the first letter of the label. An AUMID absent
    // from `AppsFolder` fails cleanly here.
    let uwp = match identity {
        AppIdentity::Aumid(aumid) => shell_bgra(ShellSource::AppsFolder(aumid))
            .map(|(w, h, bgra)| (w, h, bgra_to_rgba(&bgra, true))),
        _ => None,
    }
    .filter(|(w, h, rgba)| !is_generic_placeholder(rgba, *w, *h));
    // The EXE's icon serves the "app packaged in ITS process" case (Electron/MSIX, e.g. Claude —
    // sharp native icon vs blurry tile). `is_uwp_frame_host` = fast path (avoids a `GetImage`); the
    // generic filter catches the rest (stubs).
    let exe_icon = exe
        .as_deref()
        .filter(|p| !is_uwp_frame_host(p))
        .and_then(|p| shell_bgra(ShellSource::ParsingName(p)))
        .map(|(w, h, bgra)| (w, h, bgra_to_rgba(&bgra, true)))
        .filter(|(w, h, rgba)| !is_generic_placeholder(rgba, *w, *h));
    let shell = match (uwp, exe_icon) {
        (Some(u), Some(e)) if sharpness(&e.2, e.0, e.1) > sharpness(&u.2, u.0, u.1) * 1.15 => {
            Some(("shell-exe", e))
        }
        (Some(u), _) => Some(("uwp", u)),
        (None, Some(e)) => Some(("shell-exe", e)),
        // An exe that carries no icon resource renders the generic one, rejected above: the
        // application's icon then lives only in its Start menu shortcut (`IconLocation`, often a
        // loose `.ico` next to the exe), where the taskbar finds it too. Atlas, a GPUI app, ships
        // `atlas.ico` beside an icon-less `atlas.exe` and declares no window icon either.
        (None, None) => exe
            .as_deref()
            .and_then(shortcut_icon)
            .map(|icon| ("shortcut", icon)),
    };

    let (source, w, h, rgba) = if let Some((src, (w, h, rgba))) = shell {
        (src, w, h, rgba)
    } else if let Some((w, h, bgra)) = wm_geticon(hwnd) {
        ("wm-geticon", w, h, bgra_to_rgba(&bgra, false))
    } else if let Some((w, h, bgra)) = class_icon(hwnd) {
        ("class-icon", w, h, bgra_to_rgba(&bgra, false))
    } else {
        return IconOutcome {
            source: "none",
            size: (0, 0),
            png: None,
        };
    };

    let (w, h, rgba) = trim_padding(w, h, rgba);
    let png = store_png(cache_dir, &identity.group_key(), w, h, &rgba).ok();
    IconOutcome {
        source,
        size: (w, h),
        png,
    }
}

/// How long a listing of the Start menu shortcuts serves [`shortcut_icon`]: windows of an icon-less
/// app arrive in bursts, and an app installed meanwhile shows up at the next listing.
const SHORTCUTS_TTL: std::time::Duration = std::time::Duration::from_secs(60);

/// Start menu shortcuts by target: normalized target, `AppsFolder` id, has arguments.
type Shortcuts = Vec<(String, String, bool)>;

/// The last listing of [`Shortcuts`] and when it was made.
type ShortcutListing = (std::time::Instant, std::sync::Arc<Shortcuts>);

static SHORTCUTS: LazyLock<Mutex<Option<ShortcutListing>>> = LazyLock::new(|| Mutex::new(None));

/// A path compared as Windows does: case-insensitive, either slash.
fn normalized_path(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

/// The `AppsFolder` id of the Start menu shortcut that launches `exe`, preferring one without
/// arguments (a second shortcut may open a mode or a profile of the same exe, with its own icon).
fn shortcut_app_id(shortcuts: &Shortcuts, exe: &str) -> Option<String> {
    let exe = normalized_path(exe);
    shortcuts
        .iter()
        .filter(|(target, _, _)| *target == exe)
        .min_by_key(|(_, _, arguments)| *arguments)
        .map(|(_, app_id, _)| app_id.clone())
}

/// The icon of the Start menu shortcut that launches `exe`, rendered through `AppsFolder` — the
/// shell then reads the shortcut's own `IconLocation`. Called only when the exe has no icon of its
/// own, so the listing of the shortcuts is paid only by such apps, and once a minute at most.
fn shortcut_icon(exe: &str) -> Option<(u32, u32, Vec<u8>)> {
    let shortcuts = {
        let mut memo = SHORTCUTS.lock().ok()?;
        match memo.as_ref() {
            Some((listed, shortcuts)) if listed.elapsed() < SHORTCUTS_TTL => shortcuts.clone(),
            _ => {
                let shortcuts: Shortcuts = crate::apps::installed()
                    .into_iter()
                    .filter_map(|app| {
                        let target = normalized_path(app.target.as_deref()?);
                        Some((target, app.app_id, app.arguments))
                    })
                    .collect();
                let shortcuts = std::sync::Arc::new(shortcuts);
                *memo = Some((std::time::Instant::now(), shortcuts.clone()));
                shortcuts
            }
        }
    };
    let app_id = shortcut_app_id(&shortcuts, exe)?;
    shell_bgra(ShellSource::AppsFolder(&app_id))
        .map(|(w, h, bgra)| (w, h, bgra_to_rgba(&bgra, true)))
        .filter(|(w, h, rgba)| !is_generic_placeholder(rgba, *w, *h))
}

/// Trims the margin of a heavily "padded" icon (content ≪ canvas). Some exes ship a small centered
/// glyph in a large canvas (e.g. File Pilot ≈ 15% filled, **+ a faint alpha halo** covering the
/// whole canvas) → rendered at dock size, the glyph is tiny. We crop to the **bbox of the SOLID
/// content** — alpha threshold **relative to the max** (ignores faint halos/glows), square, ~14%
/// margin → the icon fills like the others (`object-fit:contain`). Icons that are already well
/// filled (one dimension ≥ 60% of the canvas) are left **untouched**.
fn trim_padding(w: u32, h: u32, rgba: Vec<u8>) -> (u32, u32, Vec<u8>) {
    if w == 0 || h == 0 || rgba.len() < (w as usize) * (h as usize) * 4 {
        return (w, h, rgba);
    }
    // Threshold = 40% of the max alpha (floor 32): above the faint veil, below the bright glyph.
    let max_a = rgba.chunks_exact(4).map(|px| px[3]).max().unwrap_or(0);
    let thr = ((max_a as u32 * 2 / 5).max(32)) as u8;
    let (mut minx, mut miny, mut maxx, mut maxy) = (w, h, 0u32, 0u32);
    for y in 0..h {
        for x in 0..w {
            if rgba[((y * w + x) * 4 + 3) as usize] > thr {
                minx = minx.min(x);
                miny = miny.min(y);
                maxx = maxx.max(x);
                maxy = maxy.max(y);
            }
        }
    }
    if maxx < minx || maxy < miny {
        return (w, h, rgba); // fully transparent → we leave it alone
    }
    let (bw, bh) = (maxx - minx + 1, maxy - miny + 1);
    // Crops ONLY the heavily padded icons (both dimensions < 60% of the canvas) → never the full or
    // well-designed icons.
    if bw * 100 >= w * 60 || bh * 100 >= h * 60 {
        return (w, h, rgba);
    }
    // Square centered on the bbox, side = max(bw, bh) × 1.14 (margin), bounded to the canvas.
    let side = (((bw.max(bh) as f32) * 1.14) as u32).clamp(1, w.min(h));
    let (cx, cy) = ((minx + maxx) / 2, (miny + maxy) / 2);
    let x0 = cx.saturating_sub(side / 2).min(w - side);
    let y0 = cy.saturating_sub(side / 2).min(h - side);
    let mut out = Vec::with_capacity((side as usize) * (side as usize) * 4);
    for y in y0..y0 + side {
        let row = ((y * w + x0) * 4) as usize;
        out.extend_from_slice(&rgba[row..row + (side as usize) * 4]);
    }
    (side, side, out)
}

/// Extracts the icon of an **`hIcon`** (tray handle received through `WM_COPYDATA` — icon handles
/// are usable for **drawing** by other processes) and writes it as a PNG in `cache_dir`,
/// indexed by `key`. `None` if the handle is null or the drawing fails. No COM required (pure GDI
/// drawing).
pub fn extract_hicon(hicon: i64, key: &str, cache_dir: &Path) -> Option<PathBuf> {
    if hicon == 0 {
        return None;
    }
    let hicon = HICON(hicon as *mut core::ffi::c_void);
    // At the size the application drew it, not stretched to the size of the cache: GDI enlarges
    // an icon by repeating its pixels, and a tray icon of 16 to 32 px came out as blocks that no
    // later filtering takes away. Whoever shows it enlarges it smoothly.
    let size = hicon_side(hicon).unwrap_or(ICON_SIZE);
    let (w, h, bgra) = hicon_to_bgra_sized(hicon, size)?;
    let rgba = bgra_to_rgba(&bgra, false);
    store_png(cache_dir, key, w, h, &rgba).ok()
}

/// The side of the bitmap of `hicon`, in pixels, at most [`ICON_SIZE`]; `None` if it cannot be
/// read. A monochrome icon stacks its two masks in one bitmap twice as high as it is wide.
fn hicon_side(hicon: HICON) -> Option<i32> {
    // SAFETY: `info` is written by GetIconInfo, whose two bitmaps are copies we own and release.
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(hicon, &mut info).ok()?;
        let source = if info.hbmColor.is_invalid() {
            info.hbmMask
        } else {
            info.hbmColor
        };
        let mut bmp = BITMAP::default();
        let got = GetObjectW(
            HGDIOBJ(source.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bmp as *mut _ as *mut core::ffi::c_void),
        );
        for bitmap in [info.hbmColor, info.hbmMask] {
            if !bitmap.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
            }
        }
        (got != 0 && bmp.bmWidth > 0).then(|| bmp.bmWidth.clamp(16, ICON_SIZE))
    }
}

/// Extracts the shell icon of the file or folder at `path` at `side` px (the icon of its type for
/// most files, its own for a shortcut or an executable) and writes it as a PNG in `cache_dir`.
/// A shortcut ([`is_shortcut`]) gets the shell's shortcut arrow over it, as the Explorer draws it.
/// `None` if the shell has no icon for it. The PNG holds no lease: the cache may prune it, and the
/// caller checks that the file is still there before handing out its name again. Assumes COM is
/// initialized by the caller.
pub fn extract_file_icon(path: &str, side: u32, cache_dir: &Path) -> Option<PathBuf> {
    let side = i32::try_from(side.clamp(16, ICON_SIZE as u32)).ok()?;
    let (w, h, bgra) = shell_bgra_sized(ShellSource::ParsingName(path), side)?;
    let mut rgba = bgra_to_rgba(&bgra, true);
    if is_shortcut(path)
        && let Some((ow, oh, overlay)) = shortcut_overlay(side)
        && (ow, oh) == (w, h)
    {
        draw_over(&mut rgba, &overlay);
    }
    store_png_with(cache_dir, None, w, h, &rgba).ok()
}

/// Is the file at `path` a shortcut, which the Explorer marks with an arrow and names without its
/// extension: a shell link (`.lnk`), an Internet shortcut (`.url`) or a DOS one (`.pif`)?
pub fn is_shortcut(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["lnk", "url", "pif"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// The shell's shortcut arrow (`SIID_LINK`) at `side` px, as RGBA: a full icon canvas, transparent
/// but for the arrow in its lower-left corner, to lay over an icon of the same size.
fn shortcut_overlay(side: i32) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::UI::Shell::{
        SHGSI_ICONLOCATION, SHGetStockIconInfo, SHSTOCKICONINFO, SIID_LINK,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, PrivateExtractIconsW};
    // SAFETY: plain out-parameters; the extracted icon is destroyed after drawing.
    unsafe {
        let mut info = SHSTOCKICONINFO {
            cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32,
            ..Default::default()
        };
        SHGetStockIconInfo(SIID_LINK, SHGSI_ICONLOCATION, &mut info).ok()?;
        let mut icon = [HICON::default()];
        let extracted = PrivateExtractIconsW(
            &info.szPath,
            info.iIcon,
            side,
            side,
            Some(&mut icon),
            None,
            0,
        );
        if extracted == 0 || extracted == u32::MAX || icon[0].is_invalid() {
            return None;
        }
        let drawn = hicon_to_bgra_sized(icon[0], side);
        let _ = DestroyIcon(icon[0]);
        drawn.map(|(w, h, bgra)| (w, h, bgra_to_rgba(&bgra, false)))
    }
}

/// Lays `over` on `under`, two straight-alpha RGBA images of the same size.
fn draw_over(under: &mut [u8], over: &[u8]) {
    for (base, top) in under.chunks_exact_mut(4).zip(over.chunks_exact(4)) {
        let top_alpha = f32::from(top[3]) / 255.;
        if top_alpha <= 0. {
            continue;
        }
        let base_alpha = f32::from(base[3]) / 255.;
        let alpha = top_alpha + base_alpha * (1. - top_alpha);
        for channel in 0..3 {
            let color = (f32::from(top[channel]) * top_alpha
                + f32::from(base[channel]) * base_alpha * (1. - top_alpha))
                / alpha;
            base[channel] = color.round().clamp(0., 255.) as u8;
        }
        base[3] = (alpha * 255.).round().clamp(0., 255.) as u8;
    }
}

enum ShellSource<'a> {
    ParsingName(&'a str),
    AppsFolder(&'a str),
}

fn shell_bgra(source: ShellSource) -> Option<(u32, u32, Vec<u8>)> {
    shell_bgra_sized(source, ICON_SIZE)
}

/// Like [`shell_bgra`], at `side` px instead of [`ICON_SIZE`].
fn shell_bgra_sized(source: ShellSource, side: i32) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: COM initialized by the caller; failures → `None`. `hbm` destroyed after reading.
    unsafe {
        let factory: IShellItemImageFactory = match source {
            ShellSource::ParsingName(path) => {
                let wide = wide(path);
                SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?
            }
            ShellSource::AppsFolder(aumid) => {
                let wide = wide(aumid);
                SHCreateItemInKnownFolder(
                    &FOLDERID_AppsFolder,
                    KF_FLAG_DONT_VERIFY,
                    PCWSTR(wide.as_ptr()),
                )
                .ok()?
            }
        };
        let size = SIZE { cx: side, cy: side };
        // The shell prepares some icons asynchronously: under load `GetImage` answers `E_PENDING`
        // ("not yet available") and a moment later the image. Giving up there left a letter in
        // place of the icon.
        let mut waits = PENDING_WAITS.iter();
        let hbm = loop {
            match factory.GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK) {
                Ok(hbm) => break hbm,
                Err(error) if error.code() == E_PENDING => {
                    std::thread::sleep(*waits.next()?);
                }
                Err(_) => return None,
            }
        };
        let out = hbitmap_to_bgra(hbm);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        out
    }
}

fn hbitmap_to_bgra(hbm: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: `hbm` valid; local buffers sized.
    unsafe {
        let mut bmp = BITMAP::default();
        let got = GetObjectW(
            HGDIOBJ(hbm.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bmp as *mut _ as *mut core::ffi::c_void),
        );
        if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
            return None;
        }
        let (w, h) = (bmp.bmWidth, bmp.bmHeight);
        if w as u32 > MAX_ICON_DIMENSION || h as u32 > MAX_ICON_DIMENSION {
            return None;
        }
        let mut bi = bitmapinfo_32bpp(w, h);
        let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        let mut buf = vec![0u8; len];
        let hdc = GetDC(None);
        let scanned = GetDIBits(
            hdc,
            hbm,
            0,
            h as u32,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            &mut bi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, hdc);
        if scanned == 0 {
            return None;
        }
        Some((w as u32, h as u32, buf))
    }
}

fn wm_geticon(hwnd: HWND) -> Option<(u32, u32, Vec<u8>)> {
    let mut result: usize = 0;
    // SAFETY: send bounded by the timeout; `result` receives the HICON, if any.
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(ICON_BIG),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            200,
            Some(&mut result),
        )
    };
    if ok.0 == 0 || result == 0 {
        return None;
    }
    hicon_to_bgra(HICON(result as *mut core::ffi::c_void))
}

fn class_icon(hwnd: HWND) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: read of a class long; the class HICON is **shared** (no destroy).
    let handle = unsafe { GetClassLongPtrW(hwnd, GCLP_HICON) };
    if handle == 0 {
        return None;
    }
    hicon_to_bgra(HICON(handle as *mut core::ffi::c_void))
}

fn hicon_to_bgra(hicon: HICON) -> Option<(u32, u32, Vec<u8>)> {
    hicon_to_bgra_sized(hicon, ICON_SIZE)
}

/// Like [`hicon_to_bgra`], drawn at `size` px.
fn hicon_to_bgra_sized(hicon: HICON, size: i32) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: local memory DC + DIB section, released at the end of the function.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bi = bitmapinfo_32bpp(size, size);
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok();

        let result = hbm.and_then(|hbm| {
            let old = SelectObject(dc, HGDIOBJ(hbm.0));
            let n = (size * size * 4) as usize;
            let drawn = DrawIconEx(dc, 0, 0, hicon, size, size, 0, None, DI_NORMAL).is_ok()
                && !bits.is_null();
            let out = if drawn {
                let mut buf = std::slice::from_raw_parts(bits as *const u8, n).to_vec();
                // Legacy mask-based icons (color plane + AND mask, no alpha channel) leave the DIB's
                // alpha byte untouched by DrawIconEx's raster ops -> every pixel keeps alpha 0 and the
                // PNG is fully transparent (invisible tile, and the letter fallback never triggers).
                // Reconstruct 1-bit alpha from the icon mask: draw over black and over white; a pixel
                // equal on both backgrounds is opaque, one that changed with the background is masked.
                if buf.iter().skip(3).step_by(4).all(|&a| a == 0) {
                    std::ptr::write_bytes(bits as *mut u8, 0x00, n);
                    let ok_b = DrawIconEx(dc, 0, 0, hicon, size, size, 0, None, DI_NORMAL).is_ok();
                    let black = std::slice::from_raw_parts(bits as *const u8, n).to_vec();
                    std::ptr::write_bytes(bits as *mut u8, 0xFF, n);
                    let ok_w = DrawIconEx(dc, 0, 0, hicon, size, size, 0, None, DI_NORMAL).is_ok();
                    let white = std::slice::from_raw_parts(bits as *const u8, n).to_vec();
                    if ok_b && ok_w {
                        buf = black;
                        for px in 0..(size * size) as usize {
                            let o = px * 4;
                            let opaque = buf[o] == white[o]
                                && buf[o + 1] == white[o + 1]
                                && buf[o + 2] == white[o + 2];
                            if opaque {
                                buf[o + 3] = 0xFF;
                            } else {
                                // Masked pixel: zero the black-background color and stay transparent.
                                buf[o] = 0;
                                buf[o + 1] = 0;
                                buf[o + 2] = 0;
                                buf[o + 3] = 0;
                            }
                        }
                    }
                }
                Some((size as u32, size as u32, buf))
            } else {
                None
            };
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(hbm.0));
            out
        });

        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        result
    }
}

fn bitmapinfo_32bpp(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// BGRA (GDI) → RGBA (PNG). If `premultiplied`, un-premultiplies the alpha (PARGB shell surfaces).
fn bgra_to_rgba(bgra: &[u8], premultiplied: bool) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(bgra.len());
    for px in bgra.chunks_exact(4) {
        let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
        if premultiplied && a > 0 {
            let un = |c: u8| ((c as u32 * 255) / a as u32).min(255) as u8;
            rgba.extend_from_slice(&[un(r), un(g), un(b), a]);
        } else {
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    rgba
}

/// Sharpness score of an RGBA image: **variance of the Laplacian** of the luminance premultiplied
/// by alpha. High = sharp edges (native icon, real detail); low = blurry image (small upscaled
/// asset — typically the tile logo of a packaged MSIX app). Used to tell two candidate sources of
/// the same target size apart. Premultiplying by alpha makes opaque/transparent edges count (icon
/// on a transparent background) without the transparent areas interfering.
fn sharpness(rgba: &[u8], w: u32, h: u32) -> f64 {
    let (w, h) = (w as usize, h as usize);
    if w < 3 || h < 3 || rgba.len() < w * h * 4 {
        return 0.0;
    }
    let luma = |x: usize, y: usize| -> f64 {
        let i = (y * w + x) * 4;
        let (r, g, b, a) = (
            rgba[i] as f64,
            rgba[i + 1] as f64,
            rgba[i + 2] as f64,
            rgba[i + 3] as f64,
        );
        (0.299 * r + 0.587 * g + 0.114 * b) * a / 255.0
    };
    let (mut sum, mut sumsq, mut n) = (0.0f64, 0.0f64, 0.0f64);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            // 4-neighbour Laplacian: strong response on edges, zero on flat areas/soft gradients.
            let lap = 4.0 * luma(x, y)
                - luma(x - 1, y)
                - luma(x + 1, y)
                - luma(x, y - 1)
                - luma(x, y + 1);
            sum += lap;
            sumsq += lap * lap;
            n += 1.0;
        }
    }
    if n == 0.0 {
        0.0
    } else {
        sumsq / n - (sum / n).powi(2)
    }
}

fn store_png(
    cache_dir: &Path,
    logical_key: &str,
    w: u32,
    h: u32,
    rgba: &[u8],
) -> std::io::Result<PathBuf> {
    store_png_with(cache_dir, Some(logical_key), w, h, rgba)
}

/// Writes the PNG in `cache_dir`, named by its content; with a `logical_key`, under a lease that
/// keeps it from the pruning.
fn store_png_with(
    cache_dir: &Path,
    logical_key: Option<&str>,
    w: u32,
    h: u32,
    rgba: &[u8],
) -> std::io::Result<PathBuf> {
    let png = encode_png(w, h, rgba)?;
    let digest = Sha256::digest(&png);
    let filename = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let path = cache_dir.join(format!("{filename}.png"));
    std::fs::create_dir_all(cache_dir)?;

    let wrote_new = if path.exists() {
        touch(&path)?;
        false
    } else {
        write_atomic_unique(&path, &png)?
    };
    if let Some(logical_key) = logical_key {
        register_lease(cache_dir, logical_key, &path)?;
    }
    if let Err(error) = maybe_prune_cache(cache_dir, &path, wrote_new, png.len() as u64) {
        eprintln!("[winsys::icons] icon cache pruning failed ({error})");
    }
    Ok(path)
}

/// Releases a short-lived logical key (notably a removed systray owner). Dock application keys are
/// retained in the bounded lease LRU because another window or pinned entry may still use them.
pub fn release_cache_key(cache_dir: &Path, logical_key: &str) {
    if let Ok(mut leases) = ACTIVE_KEYS.lock() {
        leases.remove(&(cache_dir.to_path_buf(), logical_key.to_owned()));
    }
}

fn register_lease(cache_dir: &Path, logical_key: &str, path: &Path) -> std::io::Result<()> {
    let mut leases = ACTIVE_KEYS
        .lock()
        .map_err(|_| std::io::Error::other("icon lease registry poisoned"))?;
    let key = (cache_dir.to_path_buf(), logical_key.to_owned());
    // Re-extracting a displayed key must not silently demote it out of the displayed set.
    let displayed = leases.get(&key).is_some_and(|lease| lease.displayed);
    leases.insert(
        key,
        IconLease {
            path: path.to_path_buf(),
            used: NEXT_USE_ID.fetch_add(1, Ordering::Relaxed),
            displayed,
        },
    );
    while leases.values().filter(|lease| !lease.displayed).count() > MAX_ACTIVE_KEYS {
        let Some(oldest) = leases
            .iter()
            .filter(|(_, lease)| !lease.displayed)
            .min_by_key(|(_, lease)| lease.used)
            .map(|(key, _)| key.clone())
        else {
            break;
        };
        leases.remove(&oldest);
    }
    Ok(())
}

/// Declares the exact set of logical keys the shell is displaying for `cache_dir` — current windows
/// plus the pinned entries of every dock surface. Their PNGs become exempt from pruning for as long
/// as they are displayed, because the UI holds a URL to them.
///
/// Keys absent from `keys` lose that exemption and fall back to the incidental LRU.
pub fn set_display_keys(cache_dir: &Path, keys: &HashSet<String>) {
    let Ok(mut leases) = ACTIVE_KEYS.lock() else {
        return;
    };
    for ((dir, key), lease) in leases.iter_mut() {
        if dir == cache_dir {
            lease.displayed = keys.contains(key);
        }
    }
}

fn protected_paths(cache_dir: &Path, current: &Path) -> std::io::Result<HashSet<PathBuf>> {
    let leases = ACTIVE_KEYS
        .lock()
        .map_err(|_| std::io::Error::other("icon lease registry poisoned"))?;
    let mut paths = leases
        .iter()
        .filter(|((dir, _), _)| dir == cache_dir)
        .map(|(_, lease)| lease.path.clone())
        .collect::<HashSet<_>>();
    paths.insert(current.to_path_buf());
    Ok(paths)
}

fn encode_png(w: u32, h: u32, rgba: &[u8]) -> std::io::Result<Vec<u8>> {
    let expected = (w as usize)
        .checked_mul(h as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| std::io::Error::other("icon dimensions overflow"))?;
    if w == 0
        || h == 0
        || w > MAX_ICON_DIMENSION
        || h > MAX_ICON_DIMENSION
        || rgba.len() != expected
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "icon dimensions or RGBA length exceed budget",
        ));
    }
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(std::io::Error::other)?;
        writer
            .write_image_data(rgba)
            .map_err(std::io::Error::other)?;
    }
    if png.len() > MAX_PNG_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "encoded icon exceeds cache object budget",
        ));
    }
    Ok(png)
}

/// Returns `true` only when this call installed a new content object. Concurrent writers use
/// distinct exclusive temporaries; if another writer wins, the identical completed object is kept.
fn write_atomic_unique(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("icon cache path has no parent"))?;
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("icon.png");
    let (tmp, mut file) = (0..32)
        .find_map(|_| {
            let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let tmp = parent.join(format!(".{filename}.{}.{}.tmp", std::process::id(), id));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
            {
                Ok(file) => Some(Ok((tmp, file))),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(error) => Some(Err(error)),
            }
        })
        .unwrap_or_else(|| {
            Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "icon temporary name exhausted",
            ))
        })?;
    let write = file
        .write_all(bytes)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = write {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    if path.exists() {
        let _ = std::fs::remove_file(&tmp);
        touch(path)?;
        return Ok(false);
    }
    if let Err(error) = crate::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        if path.exists() {
            touch(path)?;
            return Ok(false);
        }
        return Err(error);
    }
    Ok(true)
}

fn touch(path: &Path) -> std::io::Result<()> {
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    file.set_times(std::fs::FileTimes::new().set_modified(SystemTime::now()))
}

fn maybe_prune_cache(
    cache_dir: &Path,
    protected: &Path,
    wrote_new: bool,
    object_bytes: u64,
) -> std::io::Result<()> {
    let mut governor = CACHE_GOVERNOR
        .lock()
        .map_err(|_| std::io::Error::other("icon cache governor poisoned"))?;
    let budget = governor.entry(cache_dir.to_path_buf()).or_default();
    if wrote_new {
        budget.files = budget.files.saturating_add(1);
        budget.bytes = budget.bytes.saturating_add(object_bytes);
        budget.new_files = budget.new_files.saturating_add(1);
    }
    let should_prune = !budget.initialized
        || budget.files > MAX_CACHE_FILES
        || budget.bytes > MAX_CACHE_BYTES
        || budget.new_files >= PRUNE_EVERY_NEW_FILES;
    if should_prune {
        let protected = protected_paths(cache_dir, protected)?;
        let target_files = (MAX_CACHE_FILES as f64 * PRUNE_TARGET_RATIO) as usize;
        let target_bytes = (MAX_CACHE_BYTES as f64 * PRUNE_TARGET_RATIO) as u64;
        let (files, bytes) = prune_cache(cache_dir, &protected, target_files, target_bytes)?;
        budget.initialized = true;
        budget.files = files;
        budget.bytes = bytes;
        budget.new_files = 0;
    }
    Ok(())
}

fn prune_cache(
    cache_dir: &Path,
    protected: &HashSet<PathBuf>,
    max_files: usize,
    max_bytes: u64,
) -> std::io::Result<(usize, u64)> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(cache_dir)?.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "png") {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_file() {
            entries.push((
                path,
                metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                metadata.len(),
            ));
        }
    }
    entries.sort_by_key(|(_, modified, _)| *modified);
    let mut files = entries.len();
    let mut bytes = entries.iter().map(|(_, _, len)| len).sum::<u64>();
    for (path, _, len) in entries {
        if files <= max_files && bytes <= max_bytes {
            break;
        }
        if protected.contains(&path) {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            files = files.saturating_sub(1);
            bytes = bytes.saturating_sub(len);
        }
    }
    Ok((files, bytes))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_cache(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "loof-icon-cache-{name}-{}-{}",
            std::process::id(),
            NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ))
    }

    /// Opaque grayscale RGBA image, filled in by `f(x, y)`.
    fn gray(w: u32, h: u32, f: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let mut v = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let l = f(x, y);
                v.extend_from_slice(&[l, l, l, 255]);
            }
        }
        v
    }

    /// Box blur (radius `r`) on the grey channel — simulates a smooth upscale.
    fn box_blur(src: &[u8], w: u32, h: u32, r: i32) -> Vec<u8> {
        let (wi, hi) = (w as i32, h as i32);
        let mut out = vec![0u8; src.len()];
        for y in 0..hi {
            for x in 0..wi {
                let (mut sum, mut cnt) = (0u32, 0u32);
                for dy in -r..=r {
                    for dx in -r..=r {
                        let (nx, ny) = (x + dx, y + dy);
                        if (0..wi).contains(&nx) && (0..hi).contains(&ny) {
                            sum += src[((ny * wi + nx) * 4) as usize] as u32;
                            cnt += 1;
                        }
                    }
                }
                let v = (sum / cnt) as u8;
                let i = ((y * wi + x) * 4) as usize;
                out[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        out
    }

    #[test]
    fn sharpness_ranks_crisp_above_blurred() {
        let n = 64;
        // 8×8 blocks at max contrast → sharp edges (sharp native icon).
        let blocks = gray(n, n, |x, y| if (x / 8 + y / 8) % 2 == 0 { 255 } else { 0 });
        // Same pattern blurred → soft edges (small upscaled asset).
        let blurred = box_blur(&blocks, n, n, 3);
        // Uniform flat area → no edge.
        let flat = gray(n, n, |_, _| 128);

        let s_net = sharpness(&blocks, n, n);
        let s_blurred = sharpness(&blurred, n, n);
        let s_flat = sharpness(&flat, n, n);

        assert!(
            s_net > s_blurred,
            "sharp {s_net} must exceed blurred {s_blurred}"
        );
        assert!(
            s_blurred > s_flat,
            "blurred {s_blurred} must exceed flat {s_flat}"
        );
        assert!(s_flat < 1e-9, "flat must score ~0, got {s_flat}");
    }

    #[test]
    fn sharpness_survives_degenerate_icons() {
        assert_eq!(sharpness(&[], 0, 0), 0.0);
        assert_eq!(sharpness(&[0; 16], 2, 2), 0.0); // < 3 px per side
        assert_eq!(sharpness(&[0; 8], 4, 4), 0.0); // buffer too short
    }

    #[test]
    fn trim_padding_crops_only_heavily_padded_icons() {
        // Small opaque 10×10 glyph centered in a transparent 100×100 → cropped (square, margin
        // included).
        let (w, h) = (100u32, 100u32);
        let mut img = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 45..55 {
            for x in 45..55 {
                let i = ((y * w + x) * 4) as usize;
                img[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        let (tw, th, _) = trim_padding(w, h, img);
        assert!(tw < w && th < h, "tiny glyph → cropped ({tw}×{th})");
        assert_eq!(tw, th, "square crop");

        // Almost full icon (20×20 fully opaque) → untouched.
        let (fw, fh, _) = trim_padding(20, 20, vec![255u8; 20 * 20 * 4]);
        assert_eq!((fw, fh), (20, 20), "a full icon is not cropped");
    }

    /// `ApplicationFrameHost.exe` (host of the UWP windows) is recognized whatever the folder/case
    /// (exclusion fast path). The complete mechanism — the shell's **generic placeholder**
    /// (rendered by AFH, the `*.Root.exe` stubs, …) beats the real UWP tile in the sharpness
    /// comparison, hence the rejection by [`is_generic_placeholder`] — was proven by the manual
    /// probe of 2026-07-08 (extract(): calc/settings/whatsapp `source=shell-exe` before the fix →
    /// `source=uwp` after; WhatsApp.Root.exe recognized as generic).
    /// An icon-less exe finds the shortcut that launches it, whatever the case or slashes, and the
    /// plain shortcut wins over one that passes arguments (Atlas has both).
    #[test]
    fn an_icon_less_exe_finds_its_plain_shortcut() {
        let shortcuts: Shortcuts = vec![
            (
                normalized_path(r"C:\Program Files\Atlas\atlas.exe"),
                "Atlas.Terminal".into(),
                true,
            ),
            (
                normalized_path(r"C:\Program Files\Atlas\atlas.exe"),
                r"{6D809377-6AF0-444B-8957-A3773F02200E}\Atlas\atlas.exe".into(),
                false,
            ),
            (
                normalized_path(r"C:\Tools\other.exe"),
                "other".into(),
                false,
            ),
        ];
        assert_eq!(
            shortcut_app_id(&shortcuts, "c:/program files/ATLAS/atlas.exe").as_deref(),
            Some(r"{6D809377-6AF0-444B-8957-A3773F02200E}\Atlas\atlas.exe")
        );
        assert_eq!(shortcut_app_id(&shortcuts, r"C:\Tools\missing.exe"), None);
    }

    #[test]
    fn uwp_frame_host_recognized() {
        assert!(is_uwp_frame_host(
            r"C:\Windows\System32\ApplicationFrameHost.exe"
        ));
        assert!(is_uwp_frame_host(
            r"c:\windows\system32\applicationframehost.exe"
        )); // case
        assert!(is_uwp_frame_host("ApplicationFrameHost.exe")); // bare basename
        assert!(!is_uwp_frame_host(
            r"C:\Users\x\AppData\Local\Discord\app-1.0\Discord.exe"
        ));
        assert!(!is_uwp_frame_host(
            r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe"
        ));
    }

    /// A pinned folder or document takes the same shell route as an executable: the
    /// item parsed from its path gives its icon, the folder glyph or the one of its file type.
    #[test]
    fn a_folder_and_a_document_get_a_shell_icon() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: STA init for this test thread; ignored if already initialized.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let root = temp_cache("pinned-path");
        let folder = root.join("My.Folder");
        std::fs::create_dir_all(&folder).unwrap();
        let document = root.join("notes.txt");
        std::fs::write(&document, b"hello").unwrap();
        let cache = root.join("icons");
        for path in [&folder, &document] {
            let path_text = path.to_string_lossy().into_owned();
            let outcome = extract(
                0,
                &AppIdentity::Exe(path_text.clone()),
                &Some(path_text),
                &cache,
            );
            assert_eq!(outcome.source, "shell-exe", "{}", path.display());
            let png = outcome.png.expect("an icon file");
            assert!(png.exists(), "{}", png.display());
            assert!(outcome.size.0 > 0 && outcome.size.1 > 0);
            // The rows of a folder's Flyout take a small icon, held by no lease.
            let small =
                extract_file_icon(&path.to_string_lossy(), 48, &cache).expect("a small icon file");
            let decoder = png::Decoder::new(std::io::BufReader::new(
                std::fs::File::open(&small).unwrap(),
            ));
            let info = decoder.read_info().unwrap();
            assert_eq!(
                (info.info().width, info.info().height),
                (48, 48),
                "{}",
                path.display()
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// A shortcut wears the shell's arrow, as in the Explorer; another file does not.
    #[test]
    fn a_shortcut_gets_the_arrow_of_the_shell() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: STA init for this test thread; ignored if already initialized.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        assert!(is_shortcut(r"C:\a\Notepad.LNK"));
        assert!(is_shortcut("site.url"));
        assert!(!is_shortcut("notes.txt"));
        assert!(!is_shortcut("lnk"));
        let root = temp_cache("shortcut-arrow");
        std::fs::create_dir_all(&root).unwrap();
        let link = root.join("Example.url");
        std::fs::write(&link, "[InternetShortcut]\r\nURL=https://example.com\r\n").unwrap();
        let cache = root.join("icons");
        let png = extract_file_icon(&link.to_string_lossy(), 48, &cache).expect("an icon");
        let decoder =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&png).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().expect("png size")];
        reader.next_frame(&mut pixels).unwrap();
        let (_, _, arrow) = shortcut_overlay(48).expect("the shell's shortcut arrow");
        // Where the arrow is opaque, the icon shows the arrow.
        let opaque: Vec<usize> = (0..48 * 48).filter(|at| arrow[at * 4 + 3] == 255).collect();
        assert!(!opaque.is_empty(), "the arrow has opaque pixels");
        assert!(
            opaque
                .iter()
                .all(|at| pixels[at * 4..at * 4 + 4] == arrow[at * 4..at * 4 + 4]),
            "the arrow is laid over the icon"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn drawing_over_keeps_what_the_top_leaves_transparent() {
        let mut under = vec![10, 20, 30, 255, 10, 20, 30, 255, 0, 0, 0, 0];
        draw_over(&mut under, &[200, 0, 0, 0, 200, 0, 0, 255, 0, 0, 200, 128]);
        assert_eq!(&under[..4], &[10, 20, 30, 255]);
        assert_eq!(&under[4..8], &[200, 0, 0, 255]);
        assert_eq!(&under[8..], &[0, 0, 200, 128]);
    }

    #[test]
    fn content_hash_deduplicates_concurrent_atomic_writes() {
        let dir = temp_cache("dedup");
        let rgba = vec![0x7f; 4 * 4 * 4];
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let dir = dir.clone();
                let rgba = rgba.clone();
                std::thread::spawn(move || store_png(&dir, "same-key", 4, 4, &rgba).unwrap())
            })
            .collect();
        let paths: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert!(paths.iter().all(|path| path == &paths[0]));
        let stem = paths[0].file_stem().unwrap().to_string_lossy();
        assert_eq!(stem.len(), 64);
        assert!(stem.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(files.len(), 1, "one content object and no temporary");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn different_pixels_have_different_full_hashes() {
        let dir = temp_cache("hash");
        let first = store_png(&dir, "first", 2, 2, &[0; 16]).unwrap();
        let second = store_png(&dir, "second", 2, 2, &[255; 16]).unwrap();
        assert_ne!(first, second);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_or_oversized_icon_objects_are_rejected() {
        assert!(encode_png(2, 2, &[0; 15]).is_err());
        assert!(encode_png(MAX_ICON_DIMENSION + 1, 1, &[0; 4]).is_err());
    }

    #[test]
    fn lru_pruning_preserves_the_current_object() {
        let dir = temp_cache("lru");
        std::fs::create_dir_all(&dir).unwrap();
        let protected = dir.join("protected.png");
        let middle = dir.join("middle.png");
        let newest = dir.join("newest.png");
        for path in [&protected, &middle, &newest] {
            std::fs::write(path, [1; 8]).unwrap();
        }
        let now = SystemTime::now();
        std::fs::File::options()
            .write(true)
            .open(&protected)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(now - Duration::from_secs(30)))
            .unwrap();
        std::fs::File::options()
            .write(true)
            .open(&middle)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(now - Duration::from_secs(20)))
            .unwrap();
        std::fs::File::options()
            .write(true)
            .open(&newest)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(now - Duration::from_secs(10)))
            .unwrap();

        prune_cache(&dir, &HashSet::from([protected.clone()]), 2, u64::MAX).unwrap();
        assert!(protected.exists());
        assert!(!middle.exists());
        assert!(newest.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
