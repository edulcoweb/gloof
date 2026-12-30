//! The content of a GPUI window handed to the glass, so that the glass is drawn over it.
//!
//! GPUI draws a window on its own Direct3D 11 device into a swap chain; the glass is drawn by the
//! shader pass on the capture device, which is another one. After each frame GPUI presents, the back
//! buffer is copied on the GPU into a texture the two devices share (an NT handle with a keyed
//! mutex), and the pass copies it again into a texture of its own when it draws. No pixel goes
//! through the CPU. `Surface::present_input` of the host's presentation provider is where it
//! happens: GPUI calls it right before `Present`, on the thread that owns the renderer, after its
//! own draw commands were queued on the same immediate context, so the copy sees the finished frame.
//!
//! On the Dock and the Bar, on whenever the material is Custom Glass and the content takes some of
//! the lens (Content depth above 0): at 0 the content is left out of the glass, and nothing is
//! copied. A liquid popup asks for it on its own while its body moves, and only then: its
//! glass then shows the whole of its content, and the window's own picture is hidden
//! ([`hide_own_picture`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use loof_shell_native::SharedContent;
use loof_shell_native::material_surface::ContentSink;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{
    DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIKeyedMutex, IDXGIResource1,
    IDXGISwapChain1,
};
use windows::core::Interface;

/// How long the copy waits for the glass to be done with the shared texture, ms. The glass holds it
/// for the duration of its own copy; past this the image is left for the next present.
const WAIT_MS: u32 = 2;

/// The same wait for a window whose own picture is hidden: its glass is all there is to see
/// of its content, and an image left out is one the glass shows late. Still under a frame.
const HIDDEN_WAIT_MS: u32 = 6;

/// Is the glass of a Dock or a Bar drawn over its content? Only a Custom Glass that
/// stays what it is (`steady`: no cross-fade of two materials, which keeps the surface's own
/// colour), and only while the content takes some of the lens: at a Content depth of 0 the content
/// is left as it is, out of the glass, and nothing of it is copied.
pub fn glass_over(material: loof_style::Material, steady: bool, content_depth: f32) -> bool {
    steady
        && content_depth > 0.
        && crate::materials::available(material) == loof_style::Material::CustomGlass
}

thread_local! {
    /// The windows whose content goes to a glass (key: the HWND of the GPUI window), and where.
    static SINKS: RefCell<HashMap<isize, ContentSink>> = RefCell::new(HashMap::new());
    /// What the bridge of each window did, for the tests and the log.
    static STATS: RefCell<HashMap<isize, Stats>> = RefCell::new(HashMap::new());
    /// The windows whose own picture is hidden: their glass shows all of their content.
    static HIDDEN: RefCell<std::collections::HashSet<isize>> =
        RefCell::new(std::collections::HashSet::new());
}

/// Hides the picture the `hwnd` window presents itself, from its next present on, or shows it
/// again (UI thread). The window still draws and presents: its frames still reach the glass, and
/// its clicks are its own. Only for a window whose glass is over it and has drawn its content
/// (`materials::Surface::content_shown`): the glass is then all there is to see of it.
pub fn hide_own_picture(hwnd: isize, hidden: bool) {
    HIDDEN.with_borrow_mut(|all| {
        if hidden {
            all.insert(hwnd);
        } else {
            all.remove(&hwnd);
        }
    });
}

/// Is the picture of the `hwnd` window to be hidden at its next present?
pub fn own_picture_hidden(hwnd: isize) -> bool {
    HIDDEN.with_borrow(|all| all.contains(&hwnd))
}

/// Sends the content of the `hwnd` window to `sink` from now on (UI thread).
pub fn register(hwnd: isize, sink: ContentSink) {
    SINKS.with_borrow_mut(|sinks| sinks.insert(hwnd, sink));
}

/// Stops sending the content of the `hwnd` window; the glass draws without it.
pub fn unregister(hwnd: isize) {
    if let Some(sink) = SINKS.with_borrow_mut(|sinks| sinks.remove(&hwnd)) {
        sink.withdraw();
    }
}

/// The `hwnd` window stops: its content no longer goes anywhere, and nothing of it stays keyed by its
/// handle, which Windows may give to a later window.
pub fn stopped(hwnd: isize) {
    unregister(hwnd);
    STATS.with_borrow_mut(|all| all.remove(&hwnd));
    HIDDEN.with_borrow_mut(|all| all.remove(&hwnd));
}

/// Is the content of the `hwnd` window wanted by a glass?
pub fn wanted(hwnd: isize) -> bool {
    SINKS.with_borrow(|sinks| sinks.contains_key(&hwnd))
}

/// What the bridge of a window has done since it opened.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// Images copied into the shared texture.
    pub copied: u64,
    /// Presents whose copy was left because the glass still held the texture.
    pub busy: u64,
    /// Presents whose copy failed.
    pub failed: u64,
    /// Textures made (one at the first present, one more per resize).
    pub textures: u64,
    /// CPU time of the copies, microseconds, summed.
    pub cpu_micros: u64,
    /// The adapter of the renderer's device (its locally unique id), and the size of the texture.
    pub luid: Option<(u32, i32)>,
    pub size: (u32, u32),
}

pub fn stats(hwnd: isize) -> Stats {
    STATS.with_borrow(|all| all.get(&hwnd).copied().unwrap_or_default())
}

/// The texture the two devices share, made on GPUI's device.
struct Shared {
    texture: ID3D11Texture2D,
    mutex: IDXGIKeyedMutex,
    /// Owned: closed with the texture.
    handle: HANDLE,
    width: u32,
    height: u32,
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: the handle was made by `CreateSharedHandle` for this texture and is closed once.
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

/// The copy of one window's back buffer into the texture shared with the glass.
#[derive(Default)]
pub struct Bridge {
    shared: Option<Shared>,
    /// Texture made so far, which tells the glass to open it again.
    serial: u64,
    /// The adapter the texture lives on.
    luid: Option<(u32, i32)>,
    /// Images copied so far.
    frame: u64,
}

/// What a copy did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copied {
    /// A new image is in the shared texture.
    Published(SharedContent),
    /// The glass held the texture: nothing was copied, the next present tries again.
    Busy,
}

impl Bridge {
    /// The texture shared with the glass at the size and format of `buffer`, made when there is
    /// none or it does not fit.
    fn ensure(
        &mut self,
        device: &ID3D11Device,
        buffer: &D3D11_TEXTURE2D_DESC,
    ) -> windows::core::Result<&Shared> {
        let fits = self
            .shared
            .as_ref()
            .is_some_and(|kept| (kept.width, kept.height) == (buffer.Width, buffer.Height));
        if !fits {
            if buffer.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                // The pass reads blue first: another layout would show the wrong colours.
                return Err(windows::core::Error::new(
                    windows::Win32::Foundation::E_INVALIDARG,
                    format!("the back buffer is {:?}, not B8G8R8A8_UNORM", buffer.Format),
                ));
            }
            let mut texture = None;
            // SAFETY: Direct3D 11 calls on the thread that owns the renderer's device.
            unsafe {
                device.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: buffer.Width,
                        Height: buffer.Height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: buffer.Format,
                        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0
                            | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0)
                            as u32,
                    },
                    None,
                    Some(&mut texture),
                )?;
            }
            let texture: ID3D11Texture2D = texture.expect("shared texture");
            let mutex: IDXGIKeyedMutex = texture.cast()?;
            let resource: IDXGIResource1 = texture.cast()?;
            // SAFETY: no name and no security attributes: a handle for this process.
            let handle = unsafe {
                resource.CreateSharedHandle(
                    None,
                    DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
                    windows::core::PCWSTR::null(),
                )?
            };
            self.serial += 1;
            let adapter = device
                .cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice>()
                .and_then(|dxgi| unsafe { dxgi.GetAdapter()?.GetDesc() });
            self.luid = adapter
                .ok()
                .map(|adapter| (adapter.AdapterLuid.LowPart, adapter.AdapterLuid.HighPart));
            self.shared = Some(Shared {
                texture,
                mutex,
                handle,
                width: buffer.Width,
                height: buffer.Height,
            });
        }
        Ok(self.shared.as_ref().expect("shared was just ensured"))
    }

    /// Copies the image GPUI has just drawn into `chain` (buffer 0) into the shared texture. Called
    /// right before the present, on the renderer's thread.
    #[cfg(test)]
    pub fn copy(&mut self, chain: &IDXGISwapChain1) -> windows::core::Result<Copied> {
        self.copy_within(chain, WAIT_MS)
    }

    /// [`Self::copy`], waiting `wait_ms` for the glass to be done with the shared texture.
    pub fn copy_within(
        &mut self,
        chain: &IDXGISwapChain1,
        wait_ms: u32,
    ) -> windows::core::Result<Copied> {
        // SAFETY: Direct3D 11 calls on the thread that owns the renderer and the swap chain.
        unsafe {
            let buffer: ID3D11Texture2D = chain.GetBuffer(0)?;
            let mut description = D3D11_TEXTURE2D_DESC::default();
            buffer.GetDesc(&mut description);
            let device: ID3D11Device = buffer.GetDevice()?;
            let context: ID3D11DeviceContext = device.GetImmediateContext()?;
            self.ensure(&device, &description)?;
            let shared = self.shared.as_ref().expect("shared was just ensured");
            // `AcquireSync` answers WAIT_TIMEOUT (0x102) as a success code, which `Result` would
            // take for an acquisition: the code itself is read.
            let acquired = (Interface::vtable(&shared.mutex).AcquireSync)(
                Interface::as_raw(&shared.mutex),
                0,
                wait_ms,
            );
            if acquired.0 != 0 {
                if acquired.0 >= 0 {
                    return Ok(Copied::Busy);
                }
                return Err(windows::core::Error::from(acquired));
            }
            context.CopyResource(&shared.texture, &buffer);
            shared.mutex.ReleaseSync(0)?;
            self.frame += 1;
            Ok(Copied::Published(SharedContent {
                handle: shared.handle.0 as isize,
                serial: self.serial,
                frame: self.frame,
            }))
        }
    }
}

/// What the presentation does at each present of the `hwnd` window when a glass wants its content:
/// copies the frame and tells the glass (UI thread).
pub fn present(hwnd: isize, bridge: &mut Bridge, chain: &IDXGISwapChain1) {
    let Some(sink) = SINKS.with_borrow(|sinks| sinks.get(&hwnd).cloned()) else {
        return;
    };
    let started = Instant::now();
    let wait = if own_picture_hidden(hwnd) {
        HIDDEN_WAIT_MS
    } else {
        WAIT_MS
    };
    let copied = bridge.copy_within(chain, wait);
    let micros = started.elapsed().as_micros() as u64;
    let (textures, luid) = (bridge.serial, bridge.luid);
    let size = bridge
        .shared
        .as_ref()
        .map_or((0, 0), |shared| (shared.width, shared.height));
    STATS.with_borrow_mut(|all| {
        let stats = all.entry(hwnd).or_default();
        stats.cpu_micros += micros;
        stats.textures = textures;
        stats.luid = luid;
        stats.size = size;
        match &copied {
            Ok(Copied::Published(_)) => stats.copied += 1,
            Ok(Copied::Busy) => stats.busy += 1,
            Err(_) => stats.failed += 1,
        }
    });
    match copied {
        Ok(Copied::Published(source)) => {
            if source.frame == 1 {
                let mut description = Default::default();
                // SAFETY: a state read of the swap chain.
                let described = unsafe { chain.GetDesc1() };
                if let Ok(chain_description) = described {
                    description = chain_description;
                }
                eprintln!(
                    "[loof-gpui-host] glass over: content bridge {:#x} {}x{} {:?} alpha {:?} swap {:?}",
                    hwnd,
                    description.Width,
                    description.Height,
                    description.Format,
                    description.AlphaMode,
                    description.SwapEffect,
                );
            }
            sink.publish(source);
        }
        Ok(Copied::Busy) => {}
        Err(error) => {
            if stats(hwnd).failed == 1 {
                eprintln!("[loof-gpui-host] glass over: the content cannot be shared ({error})");
            }
        }
    }
}

/// The renderer of the `hwnd` window lost its device or the window stops: what was shared is gone.
pub fn forget(hwnd: isize) {
    if let Some(sink) = SINKS.with_borrow(|sinks| sinks.get(&hwnd).cloned()) {
        sink.withdraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window that stops leaves neither its counts nor its hidden picture behind, which a
    /// later window of the same handle would inherit.
    #[test]
    fn a_stopped_window_leaves_nothing_under_its_handle() {
        for hwnd in 0x7300..0x7300 + 64 {
            STATS.with_borrow_mut(|all| all.entry(hwnd).or_default().copied += 1);
            hide_own_picture(hwnd, true);
            stopped(hwnd);
            assert_eq!(stats(hwnd).copied, 0);
            assert!(!HIDDEN.with_borrow(|all| all.contains(&hwnd)));
        }
        assert!(STATS.with_borrow(HashMap::is_empty));
        assert!(HIDDEN.with_borrow(std::collections::HashSet::is_empty));
    }

    /// The glass is over the content on every Custom Glass that takes some of the lens, with
    /// no switch to turn; a Content depth of 0, a cross-fade or another material leave it under.
    #[test]
    fn the_glass_is_over_the_content_on_custom_glass_with_some_depth() {
        use loof_style::Material;
        // Below build 28000 Custom Glass stands in as Windows Blur: never over anything.
        let drawn = crate::materials::available(Material::CustomGlass) == Material::CustomGlass;
        assert_eq!(glass_over(Material::CustomGlass, true, 0.5), drawn);
        assert_eq!(glass_over(Material::CustomGlass, true, 0.01), drawn);
        assert!(!glass_over(Material::CustomGlass, true, 0.));
        assert!(!glass_over(Material::CustomGlass, false, 0.5));
        for other in [
            Material::Off,
            Material::Blur,
            Material::Acrylic,
            Material::Mica,
        ] {
            assert!(!glass_over(other, true, 0.5), "{other:?}");
        }
    }

    #[test]
    fn nothing_is_wanted_until_a_glass_registers() {
        assert!(!wanted(0x733));
        assert_eq!(stats(0x733).copied, 0);
    }
}
