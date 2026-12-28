use std::cell::RefCell;
use windows::core::{implement, Error, Interface, Result, GUID, HSTRING, PCWSTR};
use windows::Foundation::Numerics::Vector2;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl,
};
use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionEffectSourceParameter, CompositionRoundedRectangleGeometry,
    Compositor, ContainerVisual, SpriteVisual,
};
use windows::Win32::Foundation::{BOOL, D2DERR_RECREATE_TARGET, E_FAIL, E_INVALIDARG, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BORDER_MODE_HARD, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
    D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, D2D1CreateFactory, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_ERROR_DEVICE_REMOVED,
    DXGI_ERROR_DEVICE_RESET, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, RoInitialize, DQTAT_COM_NONE,
    DQTYPE_THREAD_CURRENT, RO_INIT_SINGLETHREADED,
};

thread_local! {
    static DISPATCHER_QUEUE: RefCell<Option<DispatcherQueueController>> = const { RefCell::new(None) };
}

fn ensure_dispatcher_queue() -> Result<()> {
    DISPATCHER_QUEUE.with(|cell| {
        if cell.borrow().is_some() {
            return Ok(());
        }
        unsafe {
            // Ignore S_FALSE / RPC_E_CHANGED_MODE if COM/WinRT is already initialized on this thread.
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
            let opts = DispatcherQueueOptions {
                dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            };
            let controller = CreateDispatcherQueueController(opts)?;
            *cell.borrow_mut() = Some(controller);
        }
        Ok(())
    })
}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct GaussianBlurEffect {
    blur_amount: f32,
    source: IGraphicsEffectSource,
}

impl IGraphicsEffect_Impl for GaussianBlurEffect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::from("GaussianBlur"))
    }

    fn SetName(&self, _name: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for GaussianBlurEffect_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for GaussianBlurEffect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }

    fn GetNamedPropertyMapping(
        &self,
        _name: &PCWSTR,
        _index: *mut u32,
        _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        Err(Error::from(E_INVALIDARG))
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(3)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        match index {
            // StandardDeviation
            0 => PropertyValue::CreateSingle(self.blur_amount)?.cast(),
            // Optimization
            1 => PropertyValue::CreateUInt32(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32)?.cast(),
            // BorderMode: HARD avoids dark halo bleed at capsule edges.
            2 => PropertyValue::CreateUInt32(D2D1_BORDER_MODE_HARD.0 as u32)?.cast(),
            _ => Err(Error::from(E_INVALIDARG)),
        }
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index == 0 {
            Ok(self.source.clone())
        } else {
            Err(Error::from(E_INVALIDARG))
        }
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut core::ffi::c_void,
    cb_data: usize,
}

/// Ask DWM to attach a live desktop backdrop texture so `CreateHostBackdropBrush` samples behind the HWND.
fn enable_host_backdrop(hwnd: HWND) {
    type SetWcaFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> BOOL;
    unsafe {
        let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let Ok(module) = GetModuleHandleW(PCWSTR(user32.as_ptr())) else {
            return;
        };
        let Some(proc_addr) = GetProcAddress(module, windows::core::s!("SetWindowCompositionAttribute")) else {
            return;
        };
        let set_wca: SetWcaFn = std::mem::transmute(proc_addr);
        let mut policy = AccentPolicy {
            accent_state: 5, // ACCENT_ENABLE_HOSTBACKDROP
            accent_flags: 0,
            gradient_color: 0,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: 19, // WCA_ACCENT_POLICY
            pv_data: &mut policy as *mut _ as *mut core::ffi::c_void,
            cb_data: std::mem::size_of::<AccentPolicy>(),
        };
        let _ = set_wca(hwnd, &mut data);
    }
}

fn build_glass_backdrop_brush(compositor: &Compositor) -> Result<CompositionBrush> {
    let source_name = HSTRING::from("source");
    let source: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(&source_name)?.cast()?;
    let effect: IGraphicsEffect = GaussianBlurEffect {
        blur_amount: 24.0,
        source,
    }
    .into();
    let factory = compositor.CreateEffectFactory(&effect)?;
    let effect_brush = factory.CreateBrush()?;
    let host_backdrop = compositor.CreateHostBackdropBrush()?;
    effect_brush.SetSourceParameter(&source_name, &host_backdrop)?;
    effect_brush.cast()
}

struct BackdropLayer {
    visual: SpriteVisual,
    geom: CompositionRoundedRectangleGeometry,
}

impl BackdropLayer {
    fn new(compositor: &Compositor, brush: &CompositionBrush, width: f32, height: f32) -> Result<Self> {
        let visual = compositor.CreateSpriteVisual()?;
        visual.SetSize(Vector2 { X: width, Y: height })?;
        visual.SetBrush(brush)?;
        let geom = compositor.CreateRoundedRectangleGeometry()?;
        let clip = compositor.CreateGeometricClipWithGeometry(&geom)?;
        visual.SetClip(&clip)?;
        visual.SetIsVisible(false)?;
        Ok(Self { visual, geom })
    }

    fn set_rect(&self, rect: D2D_RECT_F, radius: f32, flush_top: bool) {
        let w = (rect.right - rect.left).max(1.0);
        let h = (rect.bottom - rect.top).max(1.0);
        let r = radius.min(w * 0.5).min(if flush_top { h * 0.85 } else { h * 0.5 });
        let (oy, gh) = if flush_top {
            (rect.top - r, h + r)
        } else {
            (rect.top, h)
        };
        let _ = self.geom.SetOffset(Vector2 { X: rect.left, Y: oy });
        let _ = self.geom.SetSize(Vector2 { X: w, Y: gh });
        let _ = self.geom.SetCornerRadius(Vector2 { X: r, Y: r });
        let _ = self.visual.SetIsVisible(true);
    }

    fn hide(&self) {
        let _ = self.visual.SetIsVisible(false);
    }
}

// Keep COM/DXGI/WinRT interfaces alive for the lifetime of the visual tree.
#[allow(dead_code)]
pub struct DCompContext {
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: f32,
    pub d3d_device: ID3D11Device,
    pub d2d_factory: ID2D1Factory1,
    pub d2d_device: ID2D1Device,
    pub d2d_ctx: ID2D1DeviceContext,
    pub dwrite_factory: IDWriteFactory,
    pub swap_chain: IDXGISwapChain1,
    _compositor: Compositor,
    _desktop_target: DesktopWindowTarget,
    _root: ContainerVisual,
    _content_visual: SpriteVisual,
    pill_backdrop: Option<BackdropLayer>,
    side_backdrop: Option<BackdropLayer>,
}

impl DCompContext {
    pub fn new(hwnd: HWND, width_px: u32, height_px: u32, dpi: f32) -> Result<Self> {
        ensure_dispatcher_queue()?;
        let width = width_px.max(1);
        let height = height_px.max(1);
        unsafe {
            let mut d3d_device: Option<ID3D11Device> = None;
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            let hr = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                None,
            );
            if hr.is_err() {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    None,
                    flags,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    None,
                )?;
            }
            let d3d_device = d3d_device.ok_or_else(|| Error::from(E_FAIL))?;
            let dxgi_device: IDXGIDevice = d3d_device.cast()?;

            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
            let d2d_ctx = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;

            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let adapter = dxgi_device.GetAdapter()?;
            let dxgi_factory: IDXGIFactory2 = adapter.GetParent()?;

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width.max(1),
                Height: height.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };

            let swap_chain = dxgi_factory.CreateSwapChainForComposition(&dxgi_device, &desc, None)?;

            enable_host_backdrop(hwnd);
            let compositor = Compositor::new()?;
            let desktop_interop: ICompositorDesktopInterop = compositor.cast()?;
            let desktop_target = desktop_interop.CreateDesktopWindowTarget(hwnd, true)?;

            let w = width.max(1) as f32;
            let h = height.max(1) as f32;
            let root = compositor.CreateContainerVisual()?;
            root.SetSize(Vector2 { X: w, Y: h })?;
            desktop_target.SetRoot(&root)?;

            let children = root.Children()?;
            let (pill_backdrop, side_backdrop) = match build_glass_backdrop_brush(&compositor) {
                Ok(brush) => {
                    let pill = BackdropLayer::new(&compositor, &brush, w, h).ok();
                    let side = BackdropLayer::new(&compositor, &brush, w, h).ok();
                    if let Some(p) = &pill {
                        let _ = children.InsertAtTop(&p.visual);
                    }
                    if let Some(s) = &side {
                        let _ = children.InsertAtTop(&s.visual);
                    }
                    (pill, side)
                }
                Err(_) => (None, None),
            };

            let interop: ICompositorInterop = compositor.cast()?;
            let surface = interop.CreateCompositionSurfaceForSwapChain(&swap_chain)?;
            let surface_brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
            let content_visual = compositor.CreateSpriteVisual()?;
            content_visual.SetSize(Vector2 { X: w, Y: h })?;
            content_visual.SetBrush(&surface_brush)?;
            children.InsertAtTop(&content_visual)?;

            let ctx = Self {
                width_px: width,
                height_px: height,
                dpi: dpi.max(96.0),
                d3d_device,
                d2d_factory,
                d2d_device,
                d2d_ctx,
                dwrite_factory,
                swap_chain,
                _compositor: compositor,
                _desktop_target: desktop_target,
                _root: root,
                _content_visual: content_visual,
                pill_backdrop,
                side_backdrop,
            };
            ctx.bind_backbuffer()?;
            Ok(ctx)
        }
    }

    pub fn has_backdrop_blur(&self) -> bool {
        self.pill_backdrop.is_some()
    }

    pub fn hide_backdrop(&self) {
        if let Some(p) = &self.pill_backdrop {
            p.hide();
        }
        if let Some(s) = &self.side_backdrop {
            s.hide();
        }
    }

    pub fn update_backdrop(
        &self,
        active: bool,
        pill_rect: D2D_RECT_F,
        radius: f32,
        flush_top: bool,
        side_rect: Option<(D2D_RECT_F, f32)>,
    ) {
        if !active || !self.has_backdrop_blur() {
            self.hide_backdrop();
            return;
        }
        let scale = self.dpi / 96.0;
        let scaled = D2D_RECT_F {
            left: pill_rect.left * scale,
            top: pill_rect.top * scale,
            right: pill_rect.right * scale,
            bottom: pill_rect.bottom * scale,
        };
        if let Some(p) = &self.pill_backdrop {
            p.set_rect(scaled, radius * scale, flush_top);
        }
        if let Some(s) = &self.side_backdrop {
            if let Some((sr, srad)) = side_rect {
                let sscaled = D2D_RECT_F {
                    left: sr.left * scale,
                    top: sr.top * scale,
                    right: sr.right * scale,
                    bottom: sr.bottom * scale,
                };
                s.set_rect(sscaled, srad * scale, false);
            } else {
                s.hide();
            }
        }
    }

    pub fn bind_backbuffer(&self) -> Result<()> {
        unsafe {
            let surface: IDXGISurface = self.swap_chain.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: self.dpi,
                dpiY: self.dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let bitmap = self.d2d_ctx.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.d2d_ctx.SetTarget(&bitmap);
            Ok(())
        }
    }

    pub fn begin_draw(&self) {
        unsafe {
            self.d2d_ctx.BeginDraw();
            self.d2d_ctx.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
    }

    /// Returns `Ok(true)` if the caller should recreate GPU resources (device lost).
    pub fn end_draw_and_present(&self) -> Result<bool> {
        unsafe {
            let end_res = self.d2d_ctx.EndDraw(None, None);
            if let Err(err) = end_res {
                let code = err.code();
                if code == D2DERR_RECREATE_TARGET
                    || code == DXGI_ERROR_DEVICE_REMOVED
                    || code == DXGI_ERROR_DEVICE_RESET
                {
                    return Ok(true);
                }
                return Err(err);
            }
            let hr = self.swap_chain.Present(0, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0));
            if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                return Ok(true);
            }
            if hr.is_err() {
                return Err(Error::from_hresult(hr));
            }
            Ok(false)
        }
    }
}
