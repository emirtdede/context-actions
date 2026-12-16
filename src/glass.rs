//! Windows Composition host backdrop and a transparent Direct2D foreground.
use super::{Action, Surface, icon_paths};
use std::cell::OnceCell;
use windows::{
    Foundation::{Size, TimeSpan},
    Graphics::{
        DirectX::{DirectXAlphaMode, DirectXPixelFormat},
        SizeInt32,
    },
    System::DispatcherQueueController,
    UI::{
        Color,
        Composition::{Desktop::DesktopWindowTarget, *},
    },
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectWrite::*,
            Dwm::*,
            Dxgi::*,
        },
        System::{
            Com::*,
            Registry::*,
            WinRT::{Composition::*, *},
        },
        UI::WindowsAndMessaging::*,
    },
    core::{Interface, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

thread_local! {
    static QUEUE: OnceCell<DispatcherQueueController> = const { OnceCell::new() };
}

pub(super) struct Glass {
    target: DesktopWindowTarget,
    compositor: Compositor,
    root: ContainerVisual,
    geometry: CompositionRoundedRectangleGeometry,
    surface: CompositionDrawingSurface,
    _graphics: CompositionGraphicsDevice,
    foreground: SpriteVisual,
    format: IDWriteTextFormat,
    menu_format: IDWriteTextFormat,
    dimensions: (i32, i32),
}

impl Glass {
    pub(super) fn new(hwnd: HWND) -> Result<Self> {
        // SAFETY: Dispatcher and Composition objects are created and used on the owning UI thread.
        unsafe {
            QUEUE.with(|cell| {
                if cell.get().is_none() {
                    CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
                    let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                        dwSize: size_of::<DispatcherQueueOptions>() as u32,
                        threadType: DQTYPE_THREAD_CURRENT,
                        apartmentType: DQTAT_COM_STA,
                    });
                    if queue.is_err() {
                        CoUninitialize();
                    }
                    let _ = cell.set(queue?);
                }
                Ok::<(), windows::core::Error>(())
            })?;
            let adapters: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let adapter: IDXGIAdapter1 =
                adapters.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)?;
            let mut device = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device: ID3D11Device =
                device.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))?;
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&device.cast::<IDXGIDevice>()?)?;
            let compositor = Compositor::new()?;
            let graphics = compositor
                .cast::<ICompositorInterop>()?
                .CreateGraphicsDevice(&d2d)?;
            let surface = graphics.CreateDrawingSurface(
                Size {
                    Width: 1.0,
                    Height: 1.0,
                },
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXAlphaMode::Premultiplied,
            )?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = write.CreateTextFormat(
                w!("Segoe UI Variable"),
                None,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                12.0,
                w!(""),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let menu_format = write.CreateTextFormat(
                w!("Segoe UI Variable"),
                None,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                13.0,
                w!(""),
            )?;
            menu_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            menu_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let on = 1_i32;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&on as *const i32).cast(),
                4,
            )?;
            let target = compositor
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(hwnd, true)?;
            let root = compositor.CreateContainerVisual()?;
            let geometry = compositor.CreateRoundedRectangleGeometry()?;
            root.SetClip(&compositor.CreateGeometricClipWithGeometry(&geometry)?)?;
            let fill = Vector2 { X: 1.0, Y: 1.0 };
            root.SetRelativeSizeAdjustment(fill)?;

            let backdrop = compositor.CreateSpriteVisual()?;
            backdrop.SetRelativeSizeAdjustment(fill)?;
            backdrop.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
            let tint = compositor.CreateSpriteVisual()?;
            tint.SetRelativeSizeAdjustment(fill)?;
            tint.SetBrush(&compositor.CreateColorBrushWithColor(Color {
                A: 108,
                R: 19,
                G: 21,
                B: 27,
            })?)?;
            let foreground = compositor.CreateSpriteVisual()?;
            let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
            brush.SetStretch(CompositionStretch::None)?;
            brush.SetHorizontalAlignmentRatio(0.0)?;
            brush.SetVerticalAlignmentRatio(0.0)?;
            foreground.SetBrush(&brush)?;
            let children = root.Children()?;
            children.InsertAtTop(&backdrop)?;
            children.InsertAtTop(&tint)?;
            children.InsertAtTop(&foreground)?;
            target.SetRoot(&root)?;
            set_redirection(hwnd, false);
            Ok(Self {
                target,
                compositor,
                root,
                geometry,
                surface,
                _graphics: graphics,
                foreground,
                format,
                menu_format,
                dimensions: (1, 1),
            })
        }
    }

    pub(super) fn animate_open(&self) -> Result<()> {
        let animation = self.compositor.CreateScalarKeyFrameAnimation()?;
        animation.InsertKeyFrame(0.0, 0.0)?;
        animation.InsertKeyFrame(1.0, 1.0)?;
        animation.SetDuration(TimeSpan {
            Duration: 1_200_000,
        })?;
        self.root
            .StartAnimation(windows::core::h!("Opacity"), &animation)
    }

    pub(super) fn detach(self, hwnd: HWND) {
        let _ = self.target.SetRoot(None::<&Visual>);
        // SAFETY: hwnd is the live toolbar HWND on the UI thread.
        unsafe { set_redirection(hwnd, true) };
    }

    pub(super) fn draw(
        &mut self,
        toolbar: &Surface,
        width: i32,
        height: i32,
        tr: bool,
    ) -> Result<()> {
        if width <= 0 || height <= 0 {
            return Ok(());
        }
        let scale = toolbar.dpi as f32 / 96.0;
        if self.dimensions != (width, height) {
            self.surface.Resize(SizeInt32 {
                Width: width,
                Height: height,
            })?;
            let size = Vector2 {
                X: width as f32,
                Y: height as f32,
            };
            self.foreground.SetSize(size)?;
            self.geometry.SetSize(size)?;
            self.geometry.SetCornerRadius(Vector2 {
                X: if toolbar.is_wheel() && toolbar.panel.is_none() {
                    width as f32 / 2.0
                } else {
                    14.0 * scale
                },
                Y: if toolbar.is_wheel() && toolbar.panel.is_none() {
                    height as f32 / 2.0
                } else {
                    14.0 * scale
                },
            })?;
            self.dimensions = (width, height);
        }
        let interop: ICompositionDrawingSurfaceInterop = self.surface.cast()?;
        let mut offset = POINT::default();
        // SAFETY: BeginDraw owns the temporary device context until EndDraw.
        unsafe {
            let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut offset)?;
            let result = self.draw_contents(&dc, toolbar, scale, offset, tr);
            let finish = interop.EndDraw();
            result.and(finish)
        }
    }

    fn draw_contents(
        &self,
        dc: &ID2D1DeviceContext,
        toolbar: &Surface,
        scale: f32,
        offset: POINT,
        tr: bool,
    ) -> Result<()> {
        // SAFETY: The caller owns an active drawing surface and all drawing data lives through each call.
        unsafe {
            dc.SetTransform(&Matrix3x2 {
                M11: scale,
                M22: scale,
                M31: offset.x as f32,
                M32: offset.y as f32,
                ..Default::default()
            });
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            let brush = dc.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)?;
            for (index, action) in toolbar.actions.iter().copied().enumerate() {
                let (left, top) = toolbar.cell(index);
                let (left, top) = (left as f32, top as f32);
                let enabled = toolbar.enabled.contains(&action);
                let confirmed = action == Action::Copy && toolbar.copied_until.is_some();
                if toolbar.hover == Some(action) && !confirmed && enabled {
                    brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.17));
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(left + 2.0, top + 5.0, left + 74.0, top + 59.0),
                            radiusX: 9.0,
                            radiusY: 9.0,
                        },
                        &brush,
                    );
                }
                brush.SetColor(&if confirmed {
                    rgba(0.65, 1.0, 0.80, 1.0)
                } else {
                    rgba(0.97, 0.98, 1.0, if enabled { 1.0 } else { 0.56 })
                });
                if toolbar.content != 2 {
                    for path in icon_paths(action, confirmed) {
                        for segment in path.windows(2) {
                            let point = |(x, y): (i32, i32)| Vector2 {
                                X: left + 28.0 + x as f32,
                                Y: top + if toolbar.content == 1 { 22.0 } else { 11.0 } + y as f32,
                            };
                            dc.DrawLine(point(segment[0]), point(segment[1]), &brush, 1.55, None);
                        }
                    }
                }
                if toolbar.content != 1 {
                    let label: Vec<_> = action.label(tr, confirmed).encode_utf16().collect();
                    dc.DrawText(
                        &label,
                        &self.format,
                        &rect(
                            left,
                            top + if toolbar.content == 2 { 0.0 } else { 34.0 },
                            left + 76.0,
                            top + if toolbar.content == 2 { 64.0 } else { 57.0 },
                        ),
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            for (row, label, left, top, width, enabled) in toolbar.panel_rows() {
                let (left, top, right) = (left as f32, top as f32, (left + width) as f32);
                let bottom = top + super::ROW_HEIGHT as f32;
                if toolbar
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.hover == Some(row))
                {
                    brush.SetColor(&rgba(1.0, 1.0, 1.0, 0.16));
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(left, top, right, bottom),
                            radiusX: 7.0,
                            radiusY: 7.0,
                        },
                        &brush,
                    );
                }
                brush.SetColor(&rgba(0.97, 0.98, 1.0, if enabled { 1.0 } else { 0.58 }));
                let label: Vec<_> = label.encode_utf16().collect();
                dc.DrawText(
                    &label,
                    &self.menu_format,
                    &rect(left + 9.0, top, right - 8.0, bottom),
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
        Ok(())
    }
}

pub(crate) fn transparency_enabled() -> bool {
    let mut value = 1_u32;
    let mut len = size_of::<u32>() as u32;
    // SAFETY: RegGetValueW only reads one DWORD into a correctly sized local buffer.
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut len),
        );
    }
    value != 0
}

unsafe fn set_redirection(hwnd: HWND, enable: bool) {
    // SAFETY: This changes styles only for the owned window on the current UI thread.
    unsafe {
        let old = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let new = if enable {
            old & !WS_EX_NOREDIRECTIONBITMAP.0
        } else {
            old | WS_EX_NOREDIRECTIONBITMAP.0
        };
        if old != new {
            SetWindowLongW(hwnd, GWL_EXSTYLE, new as i32);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

const fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

const fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a Windows desktop and a Direct3D device"]
    fn host_backdrop_accepts_a_rendered_toolbar_surface() -> Result<()> {
        // SAFETY: This test owns the hidden HWND and destroys it after releasing Composition.
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                w!("STATIC"),
                w!("Context Actions renderer test"),
                WS_POPUP,
                0,
                0,
                320,
                64,
                None,
                None,
                None,
                None,
            )?;
            let result = (|| {
                let mut surface = Glass::new(hwnd)?;
                let mut toolbar = Surface::new();
                toolbar.actions = vec![Action::Cut, Action::Copy, Action::Paste, Action::Delete];
                toolbar.enabled = vec![Action::Copy];
                let first = surface.draw(&toolbar, 320, 64, true);
                toolbar.panel = Some(super::super::Panel {
                    kind: 4,
                    items: vec![(2, "Düz metin olarak kopyala".into())],
                    page: 0,
                    page_size: 7,
                    hover: None,
                    pressed: None,
                    original: RECT::default(),
                    toolbar_y: 0,
                    list_y: 64,
                    width: 320,
                });
                let second = surface.draw(&toolbar, 320, 110, true);
                surface.detach(hwnd);
                first.and(second)
            })();
            let _ = DestroyWindow(hwnd);
            result
        }
    }
}
