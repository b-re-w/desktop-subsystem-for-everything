//! The capture itself, over Direct3D 11. Where there is no processor for graphics, Windows' own software draws.

use windows::core::{factory, Error, IInspectable, Interface, Result};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureDirtyRegionMode, GraphicsCaptureItem,
    GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{E_NOTIMPL, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

/// How many pictures Windows may have under way: one that it draws, and one that is read.
const PICTURES: i32 = 2;
const FORM: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
/// All of a picture, however large.
const ALL: RECT = RECT {
    left: 0,
    top: 0,
    right: i32::MAX,
    bottom: i32::MAX,
};

/// What draws, one for all windows.
pub struct Drawer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    shared: IDirect3DDevice,
}

impl Drawer {
    /// The one that Windows takes by itself, or with `is_software` its own software in any case.
    pub fn new(is_software: bool) -> Result<Drawer> {
        let made = |kind: D3D_DRIVER_TYPE| -> Result<(ID3D11Device, ID3D11DeviceContext)> {
            let (mut device, mut context) = (None, None);
            // SAFETY: places for the two that are made, and nothing else is given.
            unsafe {
                D3D11CreateDevice(
                    None,
                    kind,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )?;
            }
            device.zip(context).ok_or_else(Error::empty)
        };
        let (device, context) = match is_software {
            true => made(D3D_DRIVER_TYPE_WARP)?,
            false => made(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| made(D3D_DRIVER_TYPE_WARP))?,
        };
        let of: IDXGIDevice = device.cast()?;
        // SAFETY: a device that is there.
        let shared: IInspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&of)? };
        Ok(Drawer {
            device,
            context,
            shared: shared.cast()?,
        })
    }

    /// What Windows calls it.
    pub fn name(&self) -> Result<String> {
        let of: IDXGIDevice = self.device.cast()?;
        // SAFETY: only questions.
        let about = unsafe { of.GetAdapter()?.GetDesc()? };
        let name = about.Description;
        let len = name.iter().position(|unit| *unit == 0);
        Ok(String::from_utf16_lossy(&name[..len.unwrap_or(name.len())]))
    }

    /// A picture of that size that the processor reads.
    fn for_the_processor(&self, (width, height): (u32, u32)) -> Result<ID3D11Texture2D> {
        let about = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut made = None;
        // SAFETY: a description of a texture without anything in it, and a place for it.
        unsafe { self.device.CreateTexture2D(&about, None, Some(&mut made))? };
        made.ok_or_else(Error::empty)
    }
}

/// A window's picture as it is now.
pub struct Picture<'a> {
    pub width: u32,
    pub height: u32,
    /// Blue, green, red and how much it covers, line after line, each `pitch` bytes behind the one before.
    pub bytes: &'a [u8],
    pub pitch: usize,
    /// What is new since the last one, all of it inside.
    pub new: &'a [RECT],
}

struct Kept {
    size: (u32, u32),
    texture: ID3D11Texture2D,
}

/// The capture of one window, until it is dropped.
pub struct Capture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    /// How large the pictures are that Windows makes.
    size: SizeInt32,
    kept: Option<Kept>,
    new: Vec<RECT>,
    tells_new: bool,
}

/// Whether this Windows can do so at all.
pub fn is_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

/// Whether there is a processor for graphics, and not only Windows' own software that stands for one.
pub fn has_processor() -> bool {
    /// The numbers of the maker and of the adapter that Windows makes up where there is none.
    const NONE: (u32, u32) = (0x1414, 0x8C);
    // SAFETY: only questions.
    let adapters = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() };
    let Ok(adapters) = adapters else {
        return false;
    };
    // SAFETY: as above.
    let all = (0..).map_while(|number| unsafe { adapters.EnumAdapters1(number) }.ok());
    // SAFETY: as above.
    let mut all = all.filter_map(|one| unsafe { one.GetDesc1() }.ok());
    all.any(|one| {
        let is_software = one.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
        !is_software && (one.VendorId, one.DeviceId) != NONE
    })
}

impl Capture {
    /// Begins with `window`. `heard` is told, by some thread of Windows', whenever there is a new picture to take.
    pub fn begin(
        drawer: &Drawer,
        window: HWND,
        heard: impl Fn() + Send + 'static,
    ) -> Result<Capture> {
        if !is_supported() {
            return Err(Error::new(E_NOTIMPL, "this Windows captures no windows"));
        }
        let of = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: a window, which may be gone, and then it is an error.
        let item: GraphicsCaptureItem = unsafe { of.CreateForWindow(window)? };
        let size = item.Size()?;
        let pool =
            Direct3D11CaptureFramePool::CreateFreeThreaded(&drawer.shared, FORM, PICTURES, size)?;
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            heard();
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(&item)?;
        // The host has a pointer of its own.
        session.SetIsCursorCaptureEnabled(false)?;
        // A picture is whole in any case, and with this it tells what of it is new. One that does not is all new.
        let tells_new = session.SetDirtyRegionMode(GraphicsCaptureDirtyRegionMode::ReportOnly);
        session.StartCapture()?;
        Ok(Capture {
            pool,
            session,
            size,
            kept: None,
            new: Vec::new(),
            tells_new: tells_new.is_ok(),
        })
    }

    /// Whether Windows says which parts of a picture are new.
    pub fn tells_new(&self) -> bool {
        self.tells_new
    }

    /// Takes all that came, and has `shows` see the picture as it is then. Whether there was anything.
    pub fn take(&mut self, drawer: &Drawer, shows: impl FnOnce(&Picture<'_>)) -> Result<bool> {
        self.new.clear();
        let mut last = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            match frame.DirtyRegions() {
                Ok(regions) if self.tells_new => {
                    self.new.extend(regions.into_iter().map(|one| RECT {
                        left: one.X,
                        top: one.Y,
                        right: one.X.saturating_add(one.Width),
                        bottom: one.Y.saturating_add(one.Height),
                    }))
                }
                _ => self.new.push(ALL),
            }
            // The one before goes back to Windows here.
            last = Some(frame);
        }
        let Some(frame) = last else {
            return Ok(false);
        };
        let now = frame.ContentSize()?;
        let of: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: the surface is a texture of the device that the pool has.
        let texture: ID3D11Texture2D = unsafe { of.GetInterface()? };
        let mut about = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a texture that is there, and a place for what it is.
        unsafe { texture.GetDesc(&mut about) };
        // One of a window that grew is cut off, and the next is as large as the window.
        let side = |content: i32, has: u32| u32::try_from(content).unwrap_or(0).min(has);
        let size = (side(now.Width, about.Width), side(now.Height, about.Height));
        let shown = self.show(drawer, &texture, size, shows);
        drop(frame);
        if (now.Width, now.Height) != (self.size.Width, self.size.Height) && size != (0, 0) {
            self.size = now;
            (self.pool).Recreate(&drawer.shared, FORM, PICTURES, now)?;
        }
        shown
    }

    fn show(
        &mut self,
        drawer: &Drawer,
        texture: &ID3D11Texture2D,
        size: (u32, u32),
        shows: impl FnOnce(&Picture<'_>),
    ) -> Result<bool> {
        let (width, height) = size;
        if width == 0 || height == 0 {
            return Ok(false);
        }
        if self.kept.as_ref().is_none_or(|kept| kept.size != size) {
            self.kept = None;
            let texture = drawer.for_the_processor(size)?;
            self.kept = Some(Kept { size, texture });
            self.new = vec![ALL];
        }
        let Some(kept) = &self.kept else {
            return Ok(false);
        };
        self.new.retain_mut(|one| {
            one.left = one.left.max(0);
            one.top = one.top.max(0);
            one.right = one.right.min(width as i32);
            one.bottom = one.bottom.min(height as i32);
            one.left < one.right && one.top < one.bottom
        });
        for one in &self.new {
            let part = D3D11_BOX {
                left: one.left as u32,
                top: one.top as u32,
                front: 0,
                right: one.right as u32,
                bottom: one.bottom as u32,
                back: 1,
            };
            let (left, top) = (part.left, part.top);
            // SAFETY: both are textures of this device, and the part is inside of both.
            unsafe {
                drawer.context.CopySubresourceRegion(
                    &kept.texture,
                    0,
                    left,
                    top,
                    0,
                    texture,
                    0,
                    Some(&part),
                );
            }
        }
        let mut there = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: a texture for the processor to read, which is given back below. It has as many lines as it is high, and
        // `shows` cannot keep them.
        unsafe {
            (drawer.context).Map(&kept.texture, 0, D3D11_MAP_READ, 0, Some(&mut there))?;
            let pitch = there.RowPitch as usize;
            let len = pitch * (height as usize - 1) + width as usize * 4;
            shows(&Picture {
                width,
                height,
                bytes: std::slice::from_raw_parts(there.pData.cast(), len),
                pitch,
                new: &self.new,
            });
            drawer.context.Unmap(&kept.texture, 0);
        }
        Ok(true)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // One that is over already says so, which is as well.
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
