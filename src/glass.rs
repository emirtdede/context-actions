//! Windows Composition host backdrop and a transparent Direct2D foreground.
use super::{Action, Surface, icon_paths, solid_background};
use std::cell::{OnceCell, RefCell};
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
            Dxgi::{Common::*, *},
            Gdi::*,
        },
        System::{
            Com::*,
            Registry::*,
            WinRT::{Composition::*, *},
        },
    },
    core::{Interface, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

thread_local! {
    static QUEUE: OnceCell<DispatcherQueueController> = const { OnceCell::new() };
    static DC_PAINTER: RefCell<Option<DcPainter>> = const { RefCell::new(None) };
}

pub(super) struct Glass {
    hwnd: HWND,
    target: DesktopWindowTarget,
    compositor: Compositor,
    root: ContainerVisual,
    backdrop_layer: ContainerVisual,
    tint_brush: CompositionColorBrush,
    geometry: CompositionRoundedRectangleGeometry,
    surface: CompositionDrawingSurface,
    _graphics: CompositionGraphicsDevice,
    foreground: SpriteVisual,
    factory: ID2D1Factory1,
    stroke_round: ID2D1StrokeStyle,
    format: IDWriteTextFormat,
    hub_format: IDWriteTextFormat,
    subwheel_format: IDWriteTextFormat,
    subhub_sub_format: IDWriteTextFormat,
    menu_format: IDWriteTextFormat,
    pager_format: IDWriteTextFormat,
    dimensions: (i32, i32, bool),
    supports_host_backdrop: bool,
    host_backdrop_on: bool,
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
                        apartmentType: DQTAT_COM_NONE,
                    });
                    if queue.is_err() {
                        CoUninitialize();
                    }
                    let _ = cell.set(queue?);
                }
                Ok::<(), windows::core::Error>(())
            })?;
            let device = create_d3d11_device()?;
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let stroke_round: ID2D1StrokeStyle = factory
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES1 {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        dashCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        miterLimit: 10.0,
                        dashStyle: D2D1_DASH_STYLE_SOLID,
                        dashOffset: 0.0,
                        transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
                    },
                    None,
                )?
                .into();
            let d2d = factory.CreateDevice(&device.cast::<IDXGIDevice>()?)?;
            struct CompVisuals {
                root: ContainerVisual,
                backdrop_layer: ContainerVisual,
                tint_brush: CompositionColorBrush,
                geometry: CompositionRoundedRectangleGeometry,
                foreground: SpriteVisual,
                supports_host_backdrop: bool,
            }
            struct CompBundle {
                target: DesktopWindowTarget,
                visuals: CompVisuals,
                surface: CompositionDrawingSurface,
                graphics: CompositionGraphicsDevice,
            }
            struct TextFormats {
                format: IDWriteTextFormat,
                hub_format: IDWriteTextFormat,
                subwheel_format: IDWriteTextFormat,
                subhub_sub_format: IDWriteTextFormat,
                menu_format: IDWriteTextFormat,
                pager_format: IDWriteTextFormat,
            }
            let compositor = Compositor::new()?;
            let init = (|| -> Result<CompBundle> {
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
                let on = 1_i32;
                // DWMWA_USE_HOSTBACKDROPBRUSH is Windows 11 (22000+) only. Treat failure as
                // non-fatal so Windows 10 (19041+) still renders crisp DirectComposition surfaces.
                let dwm_backdrop_ok = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_HOSTBACKDROPBRUSH,
                    (&on as *const i32).cast(),
                    4,
                )
                .is_ok();
                let target = compositor
                    .cast::<ICompositorDesktopInterop>()?
                    .CreateDesktopWindowTarget(hwnd, true)?;
                let build_visuals = (|| -> Result<CompVisuals> {
                    let root = compositor.CreateContainerVisual()?;
                    let fill = Vector2 { X: 1.0, Y: 1.0 };
                    root.SetRelativeSizeAdjustment(fill)?;

                    let backdrop_layer = compositor.CreateContainerVisual()?;
                    backdrop_layer.SetRelativeSizeAdjustment(fill)?;
                    let geometry = compositor.CreateRoundedRectangleGeometry()?;
                    backdrop_layer
                        .SetClip(&compositor.CreateGeometricClipWithGeometry(&geometry)?)?;

                    let tint_brush = compositor.CreateColorBrushWithColor(Color {
                        A: 48,
                        R: 22,
                        G: 28,
                        B: 40,
                    })?;
                    let host_brush = dwm_backdrop_ok
                        .then(|| compositor.CreateHostBackdropBrush().ok())
                        .flatten();
                    let supports_host_backdrop = host_brush.is_some();
                    if let Some(brush) = host_brush {
                        let backdrop = compositor.CreateSpriteVisual()?;
                        backdrop.SetRelativeSizeAdjustment(fill)?;
                        backdrop.SetBrush(&brush)?;
                        let tint = compositor.CreateSpriteVisual()?;
                        tint.SetRelativeSizeAdjustment(fill)?;
                        tint.SetBrush(&tint_brush)?;
                        let bg_children = backdrop_layer.Children()?;
                        bg_children.InsertAtTop(&backdrop)?;
                        bg_children.InsertAtTop(&tint)?;
                    } else {
                        let _ = backdrop_layer.SetIsVisible(false);
                    }

                    let foreground = compositor.CreateSpriteVisual()?;
                    let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
                    brush.SetStretch(CompositionStretch::None)?;
                    brush.SetHorizontalAlignmentRatio(0.0)?;
                    brush.SetVerticalAlignmentRatio(0.0)?;
                    foreground.SetBrush(&brush)?;
                    let children = root.Children()?;
                    children.InsertAtTop(&backdrop_layer)?;
                    children.InsertAtTop(&foreground)?;
                    target.SetRoot(&root)?;
                    Ok(CompVisuals {
                        root,
                        backdrop_layer,
                        tint_brush,
                        geometry,
                        foreground,
                        supports_host_backdrop,
                    })
                })();
                match build_visuals {
                    Ok(visuals) => Ok(CompBundle {
                        target,
                        visuals,
                        surface,
                        graphics,
                    }),
                    Err(err) => {
                        let _ = target.SetRoot(None::<&Visual>);
                        let _ = target.Close();
                        Err(err)
                    }
                }
            })();
            let CompBundle {
                target,
                visuals:
                    CompVisuals {
                        root,
                        backdrop_layer,
                        tint_brush,
                        geometry,
                        foreground,
                        supports_host_backdrop,
                    },
                surface,
                graphics,
            } = match init {
                Ok(bundle) => bundle,
                Err(err) => {
                    let _ = compositor.Close();
                    return Err(err);
                }
            };
            let write_init = (|| -> Result<TextFormats> {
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
                let hub_format = write.CreateTextFormat(
                    w!("Segoe UI Variable"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    11.5,
                    w!(""),
                )?;
                hub_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                hub_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                hub_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let hub_ellipsis = write.CreateEllipsisTrimmingSign(&hub_format)?;
                hub_format.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    },
                    &hub_ellipsis,
                )?;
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
                let pager_format = write.CreateTextFormat(
                    w!("Segoe UI Variable"),
                    None,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    12.0,
                    w!(""),
                )?;
                pager_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                pager_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                pager_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let subwheel_format = create_subwheel_format(&write)?;
                let subhub_sub_format = create_subhub_sub_format(&write)?;
                Ok(TextFormats {
                    format,
                    hub_format,
                    subwheel_format,
                    subhub_sub_format,
                    menu_format,
                    pager_format,
                })
            })();
            let TextFormats {
                format,
                hub_format,
                subwheel_format,
                subhub_sub_format,
                menu_format,
                pager_format,
            } = match write_init {
                Ok(formats) => formats,
                Err(err) => {
                    let _ = target.SetRoot(None::<&Visual>);
                    let _ = target.Close();
                    let _ = compositor.Close();
                    return Err(err);
                }
            };
            Ok(Self {
                hwnd,
                target,
                compositor,
                root,
                backdrop_layer,
                tint_brush,
                geometry,
                surface,
                _graphics: graphics,
                foreground,
                factory,
                stroke_round,
                format,
                hub_format,
                subwheel_format,
                subhub_sub_format,
                menu_format,
                pager_format,
                dimensions: (1, 1, false),
                supports_host_backdrop,
                host_backdrop_on: supports_host_backdrop,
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

    pub(super) fn detach(self) {
        let _ = self.target.SetRoot(None::<&Visual>);
        let _ = self.target.Close();
        let _ = self.compositor.Close();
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
        let circular = toolbar.is_circular();
        let theme = super::menu::Preference::Theme.get();
        let use_backdrop = self.supports_host_backdrop
            && !toolbar.high_contrast
            && transparency_enabled()
            && matches!(theme, 0 | 3 | 4);
        if self.supports_host_backdrop && self.host_backdrop_on != use_backdrop {
            let flag = i32::from(use_backdrop);
            // SAFETY: Toggles DWM host backdrop attribute solely on our owned popup HWND.
            let _ = unsafe {
                DwmSetWindowAttribute(
                    self.hwnd,
                    DWMWA_USE_HOSTBACKDROPBRUSH,
                    (&flag as *const i32).cast(),
                    size_of::<i32>() as u32,
                )
            };
            self.host_backdrop_on = use_backdrop;
        }
        let _ = self.backdrop_layer.SetIsVisible(use_backdrop);
        if use_backdrop {
            let tint_color = backdrop_tint(theme, toolbar.light, circular);
            let _ = self.tint_brush.SetColor(tint_color);
        }
        if self.dimensions != (width, height, circular) {
            if self.dimensions.0 != width || self.dimensions.1 != height {
                self.surface.Resize(SizeInt32 {
                    Width: width,
                    Height: height,
                })?;
            }
            let size = Vector2 {
                X: width as f32,
                Y: height as f32,
            };
            self.foreground.SetSize(size)?;
            self.geometry.SetSize(size)?;
            self.geometry.SetCornerRadius(Vector2 {
                X: if circular {
                    width as f32 / 2.0
                } else {
                    14.0 * scale
                },
                Y: if circular {
                    height as f32 / 2.0
                } else {
                    14.0 * scale
                },
            })?;
            self.dimensions = (width, height, circular);
        }
        let interop: ICompositionDrawingSurfaceInterop = self.surface.cast()?;
        let mut offset = POINT::default();
        // SAFETY: BeginDraw owns the temporary device context until EndDraw.
        unsafe {
            let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut offset)?;
            let result = self.draw_contents(
                &dc,
                toolbar,
                scale,
                width as f32 / scale,
                height as f32 / scale,
                offset,
                tr,
                use_backdrop,
            );
            let finish = interop.EndDraw();
            result.and(finish)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_contents(
        &self,
        dc: &ID2D1DeviceContext,
        toolbar: &Surface,
        scale: f32,
        logical_w: f32,
        logical_h: f32,
        offset: POINT,
        tr: bool,
        use_backdrop: bool,
    ) -> Result<()> {
        let light = toolbar.light;
        let high_contrast = toolbar.high_contrast;
        let theme = super::menu::Preference::Theme.get();
        let hc_window = if high_contrast {
            // SAFETY: Reads standard Windows High Contrast system colors.
            colorref_to_d2d(COLORREF(unsafe { GetSysColor(COLOR_WINDOW) }), 1.0)
        } else {
            D2D1_COLOR_F::default()
        };
        let hc_highlight_text = if high_contrast {
            // SAFETY: Reads standard Windows High Contrast highlight text color.
            colorref_to_d2d(COLORREF(unsafe { GetSysColor(COLOR_HIGHLIGHTTEXT) }), 1.0)
        } else {
            D2D1_COLOR_F::default()
        };
        let ink_enabled = if high_contrast {
            // SAFETY: Reads standard Windows High Contrast text color.
            colorref_to_d2d(COLORREF(unsafe { GetSysColor(COLOR_WINDOWTEXT) }), 1.0)
        } else if light {
            rgba(0.08, 0.10, 0.14, 1.0)
        } else {
            rgba(0.98, 0.99, 1.0, 1.0)
        };
        let ink_disabled = if high_contrast {
            // SAFETY: Reads standard Windows High Contrast disabled text color.
            colorref_to_d2d(COLORREF(unsafe { GetSysColor(COLOR_GRAYTEXT) }), 1.0)
        } else if light {
            rgba(0.08, 0.10, 0.14, 0.44)
        } else {
            rgba(0.98, 0.99, 1.0, 0.46)
        };
        let confirmed_ink = if high_contrast {
            ink_enabled
        } else if light {
            rgba(0.0, 0.46, 0.28, 1.0)
        } else {
            rgba(0.62, 1.0, 0.78, 1.0)
        };
        let hover_fill = if high_contrast {
            // SAFETY: Reads standard Windows High Contrast selection highlight color.
            colorref_to_d2d(COLORREF(unsafe { GetSysColor(COLOR_HIGHLIGHT) }), 1.0)
        } else if use_backdrop {
            if light {
                rgba(0.0, 0.0, 0.0, 0.09)
            } else {
                rgba(1.0, 1.0, 1.0, 0.18)
            }
        } else if light {
            rgba(0.88, 0.91, 0.96, 1.0)
        } else if theme == 5 {
            rgba(0.24, 0.25, 0.29, 1.0)
        } else {
            rgba(0.14, 0.15, 0.19, 1.0)
        };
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
            let brush = dc.CreateSolidColorBrush(&ink_enabled, None)?;
            if toolbar.is_radial_subwheel() {
                draw_subwheel(
                    dc,
                    &self.factory,
                    &brush,
                    &self.stroke_round,
                    &self.subwheel_format,
                    &self.hub_format,
                    &self.subhub_sub_format,
                    toolbar,
                    logical_w,
                    logical_h,
                    tr,
                    use_backdrop,
                    high_contrast,
                );
                return Ok(());
            }
            let wheel_mode = toolbar.is_wheel();
            let wheel_only = toolbar.is_circular();
            if !wheel_only {
                let outer_box = D2D1_ROUNDED_RECT {
                    rect: rect(0.0, 0.0, logical_w.max(1.0), logical_h.max(1.0)),
                    radiusX: 14.0,
                    radiusY: 14.0,
                };
                if !use_backdrop {
                    let bg = if high_contrast {
                        hc_window
                    } else {
                        colorref_to_d2d(solid_background(theme, light), 1.0)
                    };
                    brush.SetColor(&bg);
                    dc.FillRoundedRectangle(&outer_box, &brush);
                }
                let rim_color = if high_contrast {
                    ink_enabled
                } else if use_backdrop {
                    if light {
                        rgba(1.0, 1.0, 1.0, 0.65)
                    } else {
                        rgba(1.0, 1.0, 1.0, 0.22)
                    }
                } else if light {
                    rgba(0.76, 0.79, 0.85, 1.0)
                } else if theme == 5 {
                    rgba(0.28, 0.29, 0.34, 1.0)
                } else {
                    rgba(0.20, 0.21, 0.26, 1.0)
                };
                brush.SetColor(&rim_color);
                dc.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(
                            0.5,
                            0.5,
                            (logical_w - 0.5).max(1.0),
                            (logical_h - 0.5).max(1.0),
                        ),
                        radiusX: 13.5,
                        radiusY: 13.5,
                    },
                    &brush,
                    1.0,
                    None,
                );
                if let Some(div_y) = toolbar.panel_divider_y() {
                    brush.SetColor(&if high_contrast {
                        ink_enabled
                    } else if light {
                        rgba(0.0, 0.0, 0.0, 0.10)
                    } else {
                        rgba(1.0, 1.0, 1.0, 0.12)
                    });
                    dc.DrawLine(
                        Vector2 { X: 10.0, Y: div_y },
                        Vector2 {
                            X: (logical_w - 10.0).max(10.0),
                            Y: div_y,
                        },
                        &brush,
                        1.0,
                        None,
                    );
                }
            }
            if wheel_mode {
                let (inner_r, outer_r_cfg) = toolbar.wheel_radii();
                let (center, outer_r) = if wheel_only {
                    (
                        Vector2 {
                            X: logical_w * 0.5,
                            Y: logical_h * 0.5,
                        },
                        (logical_w.min(logical_h) * 0.5).max(1.0),
                    )
                } else {
                    let (cx, cy) = toolbar.wheel_center();
                    (Vector2 { X: cx, Y: cy }, outer_r_cfg)
                };
                let count = toolbar.actions.len();
                let gap = 4.5_f32;
                let wedge_outer = (outer_r - 1.5).max(inner_r + 4.0);
                let wedge_inner = inner_r + 2.0;
                let opened_action = toolbar.panel_action();
                let base_wedge = if high_contrast {
                    hc_window
                } else if use_backdrop {
                    match (theme, light) {
                        (4, false) => rgba(1.0, 1.0, 1.0, 0.21),
                        (3, false) => rgba(0.92, 0.95, 1.0, 0.15),
                        (_, false) => rgba(1.0, 1.0, 1.0, 0.16),
                        (4, true) => rgba(1.0, 1.0, 1.0, 0.62),
                        (3, true) => rgba(0.97, 0.98, 1.0, 0.68),
                        (_, true) => rgba(1.0, 1.0, 1.0, 0.50),
                    }
                } else if light {
                    rgba(1.0, 1.0, 1.0, 1.0)
                } else if theme == 5 {
                    rgba(0.15, 0.155, 0.175, 1.0)
                } else {
                    rgba(0.02, 0.02, 0.03, 1.0)
                };
                for (index, action) in toolbar.actions.iter().copied().enumerate() {
                    let enabled = toolbar.enabled.contains(&action);
                    let confirmed = action == Action::Copy && toolbar.copied_until.is_some();
                    let hovered = toolbar.hover == Some(action) && enabled;
                    let selected_panel = opened_action == Some(action) && toolbar.hover.is_none();
                    let highlighted = hovered || selected_panel;
                    if let Ok(wedge) = create_wedge(
                        &self.factory,
                        center,
                        wedge_inner,
                        wedge_outer,
                        index,
                        count,
                        gap,
                    ) {
                        let fill = if high_contrast {
                            if highlighted { hover_fill } else { base_wedge }
                        } else if confirmed {
                            if use_backdrop {
                                rgba(0.24, 0.86, 0.56, 0.34)
                            } else if light {
                                rgba(0.84, 0.97, 0.90, 1.0)
                            } else {
                                rgba(0.10, 0.28, 0.20, 1.0)
                            }
                        } else if highlighted {
                            if use_backdrop {
                                if light {
                                    rgba(0.0, 0.47, 0.84, 0.24)
                                } else {
                                    rgba(0.24, 0.72, 1.0, 0.34)
                                }
                            } else if light {
                                rgba(0.87, 0.94, 1.0, 1.0)
                            } else {
                                rgba(0.11, 0.23, 0.37, 1.0)
                            }
                        } else {
                            base_wedge
                        };
                        brush.SetColor(&fill);
                        dc.FillGeometry(&wedge, &brush, None);
                        brush.SetColor(&if high_contrast {
                            ink_enabled
                        } else if use_backdrop {
                            if light {
                                if highlighted {
                                    rgba(0.0, 0.42, 0.78, 0.48)
                                } else {
                                    rgba(1.0, 1.0, 1.0, 0.78)
                                }
                            } else if highlighted {
                                rgba(1.0, 1.0, 1.0, 0.50)
                            } else {
                                rgba(1.0, 1.0, 1.0, 0.26)
                            }
                        } else if light {
                            rgba(0.76, 0.79, 0.85, 1.0)
                        } else if theme == 5 {
                            rgba(0.30, 0.32, 0.38, 1.0)
                        } else {
                            rgba(0.22, 0.23, 0.29, 1.0)
                        });
                        dc.DrawGeometry(&wedge, &brush, 1.0, None);
                    }
                    if (highlighted || confirmed)
                        && let Ok(arc) = create_outer_arc(
                            &self.factory,
                            center,
                            wedge_outer - 1.2,
                            index,
                            count,
                            gap,
                        )
                    {
                        brush.SetColor(&if high_contrast {
                            hover_fill
                        } else if confirmed {
                            rgba(0.38, 0.96, 0.66, 0.98)
                        } else if light {
                            rgba(0.0, 0.42, 0.78, 0.98)
                        } else {
                            rgba(0.36, 0.80, 1.0, 0.98)
                        });
                        dc.DrawGeometry(&arc, &brush, 2.8, Some(&self.stroke_round));
                    }
                }
                let hub_r = (inner_r - 2.5).max(8.0);
                let hub = D2D1_ELLIPSE {
                    point: center,
                    radiusX: hub_r,
                    radiusY: hub_r,
                };
                brush.SetColor(&if high_contrast {
                    hc_window
                } else if use_backdrop {
                    if light {
                        rgba(1.0, 1.0, 1.0, 0.56)
                    } else {
                        rgba(1.0, 1.0, 1.0, 0.13)
                    }
                } else if light {
                    rgba(0.96, 0.97, 0.99, 1.0)
                } else if theme == 5 {
                    rgba(0.12, 0.125, 0.145, 1.0)
                } else {
                    rgba(0.03, 0.03, 0.045, 1.0)
                });
                dc.FillEllipse(&hub, &brush);
                brush.SetColor(&if high_contrast {
                    ink_enabled
                } else if use_backdrop {
                    if light {
                        rgba(1.0, 1.0, 1.0, 0.76)
                    } else {
                        rgba(1.0, 1.0, 1.0, 0.28)
                    }
                } else if light {
                    rgba(0.76, 0.79, 0.85, 1.0)
                } else if theme == 5 {
                    rgba(0.30, 0.32, 0.38, 1.0)
                } else {
                    rgba(0.22, 0.23, 0.29, 1.0)
                });
                dc.DrawEllipse(&hub, &brush, 1.0, None);
                if let Some(active) = toolbar
                    .hover
                    .or_else(|| toolbar.copied_until.is_some().then_some(Action::Copy))
                    .or(opened_action)
                {
                    let confirmed = active == Action::Copy && toolbar.copied_until.is_some();
                    brush.SetColor(&if confirmed {
                        confirmed_ink
                    } else {
                        ink_enabled
                    });
                    let hub_label: Vec<_> = active.label(tr, confirmed).encode_utf16().collect();
                    dc.DrawText(
                        &hub_label,
                        &self.hub_format,
                        &rect(
                            center.X - hub_r + 5.0,
                            center.Y - hub_r + 4.0,
                            center.X + hub_r - 5.0,
                            center.Y + hub_r - 4.0,
                        ),
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                } else {
                    let emblem = if high_contrast {
                        ink_enabled
                    } else if light {
                        rgba(0.08, 0.10, 0.14, 0.44)
                    } else {
                        rgba(1.0, 1.0, 1.0, 0.50)
                    };
                    draw_hub_emblem(dc, &brush, &self.stroke_round, center, emblem);
                }
            }
            for (index, action) in toolbar.actions.iter().copied().enumerate() {
                let (left, top) = toolbar.cell(index);
                let (left, top) = (left as f32, top as f32);
                let enabled = toolbar.enabled.contains(&action);
                let confirmed = action == Action::Copy && toolbar.copied_until.is_some();
                let active_highlight = enabled
                    && (toolbar.hover == Some(action)
                        || (toolbar.panel_action() == Some(action) && toolbar.hover.is_none()));
                let item_highlight = !confirmed && active_highlight;
                let hc_on_highlight = high_contrast
                    && if wheel_mode {
                        active_highlight
                    } else {
                        item_highlight
                    };
                if !wheel_mode && item_highlight {
                    brush.SetColor(&hover_fill);
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(left + 2.0, top + 5.0, left + 74.0, top + 59.0),
                            radiusX: 9.0,
                            radiusY: 9.0,
                        },
                        &brush,
                    );
                }
                brush.SetColor(&if hc_on_highlight {
                    hc_highlight_text
                } else if confirmed {
                    confirmed_ink
                } else if enabled {
                    ink_enabled
                } else {
                    ink_disabled
                });
                let icon_y = if toolbar.content == 1 {
                    if wheel_mode { 21.0 } else { 22.0 }
                } else if wheel_mode {
                    9.0
                } else {
                    11.0
                };
                if toolbar.content != 2 {
                    for path in icon_paths(action, confirmed) {
                        for segment in path.windows(2) {
                            let point = |(x, y): (i32, i32)| Vector2 {
                                X: left + 28.0 + x as f32,
                                Y: top + icon_y + y as f32,
                            };
                            dc.DrawLine(
                                point(segment[0]),
                                point(segment[1]),
                                &brush,
                                1.55,
                                Some(&self.stroke_round),
                            );
                        }
                    }
                }
                if toolbar.content != 1 {
                    let label: Vec<_> = action.label(tr, confirmed).encode_utf16().collect();
                    let (text_top, text_bottom) = if toolbar.content == 2 {
                        if wheel_mode { (0.0, 62.0) } else { (0.0, 64.0) }
                    } else if wheel_mode {
                        (31.0, 53.0)
                    } else {
                        (34.0, 57.0)
                    };
                    dc.DrawText(
                        &label,
                        &self.format,
                        &rect(left, top + text_top, left + 76.0, top + text_bottom),
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            for (row, label, left, top, width, enabled) in toolbar.panel_rows() {
                let (left, top, right) = (left as f32, top as f32, (left + width) as f32);
                let bottom = top + super::ROW_HEIGHT as f32;
                let row_hovered = toolbar
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.hover == Some(row));
                if row_hovered {
                    brush.SetColor(&hover_fill);
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(left, top, right, bottom),
                            radiusX: 7.0,
                            radiusY: 7.0,
                        },
                        &brush,
                    );
                }
                brush.SetColor(&if high_contrast && row_hovered {
                    hc_highlight_text
                } else if enabled {
                    ink_enabled
                } else {
                    ink_disabled
                });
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
            if let Some(pager) = toolbar.panel_pagination() {
                let hovered_hit = toolbar.panel.as_ref().and_then(|panel| panel.hover);
                draw_pagination(
                    dc,
                    &brush,
                    &self.menu_format,
                    &self.pager_format,
                    &pager,
                    hovered_hit,
                    light,
                    high_contrast,
                );
            }
        }
        Ok(())
    }
}

fn create_d3d11_device() -> Result<ID3D11Device> {
    // SAFETY: Creates a BGRA-capable D3D11 device on the UI thread, falling back to WARP if needed.
    unsafe {
        if let Ok(adapters) = CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0))
            && let Ok(adapter) = adapters
                .EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)
        {
            let mut device = None;
            if D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .is_ok()
                && let Some(device) = device
            {
                return Ok(device);
            }
        }
        let mut device = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        device.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))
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

fn sector_angles(index: usize, count: usize, radius: f32, gap: f32) -> (f64, f64) {
    let step = std::f64::consts::TAU / count.max(2) as f64;
    let mid = -std::f64::consts::FRAC_PI_2 + index as f64 * step;
    let delta = ((gap * 0.5) / radius.max(1.0)).clamp(0.0, 0.45) as f64;
    let half_gap = delta.asin().min(step * 0.42);
    (mid - step * 0.5 + half_gap, mid + step * 0.5 - half_gap)
}

fn on_circle(center: Vector2, radius: f32, angle: f64) -> Vector2 {
    let (sin, cos) = angle.sin_cos();
    Vector2 {
        X: center.X + cos as f32 * radius,
        Y: center.Y + sin as f32 * radius,
    }
}

fn create_wedge(
    factory: &ID2D1Factory1,
    center: Vector2,
    inner_r: f32,
    outer_r: f32,
    index: usize,
    count: usize,
    gap: f32,
) -> Result<ID2D1PathGeometry> {
    let (a0_out, a1_out) = sector_angles(index, count, outer_r, gap);
    let (a0_in, a1_in) = sector_angles(index, count, inner_r, gap);
    let large_out = if (a1_out - a0_out) > std::f64::consts::PI {
        D2D1_ARC_SIZE_LARGE
    } else {
        D2D1_ARC_SIZE_SMALL
    };
    let large_in = if (a1_in - a0_in) > std::f64::consts::PI {
        D2D1_ARC_SIZE_LARGE
    } else {
        D2D1_ARC_SIZE_SMALL
    };
    // SAFETY: PathGeometry and sink stay confined to this Direct2D factory on the UI thread.
    unsafe {
        let geometry = factory.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        sink.BeginFigure(on_circle(center, outer_r, a0_out), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: on_circle(center, outer_r, a1_out),
            size: D2D_SIZE_F {
                width: outer_r,
                height: outer_r,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: large_out,
        });
        sink.AddLine(on_circle(center, inner_r, a1_in));
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: on_circle(center, inner_r, a0_in),
            size: D2D_SIZE_F {
                width: inner_r,
                height: inner_r,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
            arcSize: large_in,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(geometry.into())
    }
}

fn create_outer_arc(
    factory: &ID2D1Factory1,
    center: Vector2,
    radius: f32,
    index: usize,
    count: usize,
    gap: f32,
) -> Result<ID2D1PathGeometry> {
    let (a0, a1) = sector_angles(index, count, radius, gap);
    let large = if (a1 - a0) > std::f64::consts::PI {
        D2D1_ARC_SIZE_LARGE
    } else {
        D2D1_ARC_SIZE_SMALL
    };
    // SAFETY: PathGeometry and sink stay confined to this Direct2D factory on the UI thread.
    unsafe {
        let geometry = factory.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        sink.BeginFigure(on_circle(center, radius, a0), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: on_circle(center, radius, a1),
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: large,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        Ok(geometry.into())
    }
}

struct DcPainter {
    factory: ID2D1Factory1,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    stroke_round: ID2D1StrokeStyle,
    format: IDWriteTextFormat,
    hub_format: IDWriteTextFormat,
    subwheel_format: IDWriteTextFormat,
    subhub_sub_format: IDWriteTextFormat,
    menu_format: IDWriteTextFormat,
    pager_format: IDWriteTextFormat,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    buf_size: (i32, i32),
}

impl Drop for DcPainter {
    fn drop(&mut self) {
        // SAFETY: All GDI handles belong exclusively to this painter on the UI thread.
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_bitmap.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_bitmap);
                }
                if !self.bitmap.is_invalid() {
                    let _ = DeleteObject(self.bitmap.into());
                }
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

impl DcPainter {
    fn new() -> Result<Self> {
        // SAFETY: Direct2D, DirectWrite, and scratch GDI DC stay on the UI thread.
        unsafe {
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = Self::create_target(&factory)?;
            let brush = target.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)?;
            let stroke_round: ID2D1StrokeStyle = factory
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES1 {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        dashCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        miterLimit: 10.0,
                        dashStyle: D2D1_DASH_STYLE_SOLID,
                        dashOffset: 0.0,
                        transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
                    },
                    None,
                )?
                .into();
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
            let hub_format = write.CreateTextFormat(
                w!("Segoe UI Variable"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                11.5,
                w!(""),
            )?;
            hub_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            hub_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            hub_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let ellipsis = write.CreateEllipsisTrimmingSign(&hub_format)?;
            hub_format.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                },
                &ellipsis,
            )?;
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
            let pager_format = write.CreateTextFormat(
                w!("Segoe UI Variable"),
                None,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                12.0,
                w!(""),
            )?;
            pager_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            pager_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            pager_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let subwheel_format = create_subwheel_format(&write)?;
            let subhub_sub_format = create_subhub_sub_format(&write)?;
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            Ok(Self {
                factory,
                target,
                brush,
                stroke_round,
                format,
                hub_format,
                subwheel_format,
                subhub_sub_format,
                menu_format,
                pager_format,
                mem_dc,
                bitmap: HBITMAP::default(),
                old_bitmap: HGDIOBJ::default(),
                buf_size: (0, 0),
            })
        }
    }

    fn create_target(factory: &ID2D1Factory1) -> Result<ID2D1DCRenderTarget> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        // SAFETY: Factory is valid and properties specify a 32-bit BGRA premultiplied DC target.
        unsafe { factory.CreateDCRenderTarget(&props) }
    }

    fn ensure_buffer(&mut self, width: i32, height: i32) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        if self.buf_size.0 >= width && self.buf_size.1 >= height && !self.bitmap.is_invalid() {
            return true;
        }
        let target_w = self.buf_size.0.max(width);
        let target_h = self.buf_size.1.max(height);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: target_w,
                biHeight: -target_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: Allocate a 32-bit top-down DIBSection owned by this painter.
        unsafe {
            let mut bits = std::ptr::null_mut();
            let Ok(next) =
                CreateDIBSection(Some(self.mem_dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                return false;
            };
            if next.is_invalid() {
                return false;
            }
            let prev = SelectObject(self.mem_dc, next.into());
            if self.old_bitmap.is_invalid() {
                self.old_bitmap = prev;
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
            self.bitmap = next;
            self.buf_size = (target_w, target_h);
            true
        }
    }

    fn paint(&mut self, dc: HDC, toolbar: &Surface, bounds: RECT, tr: bool) -> bool {
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        if !self.ensure_buffer(width, height) {
            return false;
        }
        let local = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let scale = toolbar.dpi as f32 / 96.0;
        let light = toolbar.light;
        let theme = super::menu::Preference::Theme.get();
        // SAFETY: mem_dc holds a valid 32-bit DIBSection of at least width x height pixels.
        unsafe {
            if self.target.BindDC(self.mem_dc, &local).is_err() {
                return false;
            }
            self.target.BeginDraw();
            self.target.SetTransform(&Matrix3x2 {
                M11: scale,
                M22: scale,
                ..Default::default()
            });
            self.target
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let clear = if toolbar.system_backdrop {
                rgba(0.0, 0.0, 0.0, 0.0)
            } else if toolbar.high_contrast {
                colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOW)), 1.0)
            } else {
                colorref_to_d2d(solid_background(theme, light), 1.0)
            };
            self.target.Clear(Some(&clear));

            let ink_enabled = if toolbar.high_contrast {
                colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOWTEXT)), 1.0)
            } else if light {
                rgba(0.08, 0.09, 0.12, 1.0)
            } else {
                rgba(0.97, 0.98, 1.0, 1.0)
            };
            let ink_disabled = if toolbar.high_contrast {
                colorref_to_d2d(COLORREF(GetSysColor(COLOR_GRAYTEXT)), 1.0)
            } else if light {
                rgba(0.08, 0.09, 0.12, 0.45)
            } else {
                rgba(0.97, 0.98, 1.0, 0.48)
            };
            let confirmed_ink = if toolbar.high_contrast {
                ink_enabled
            } else if light {
                rgba(0.0, 0.44, 0.28, 1.0)
            } else {
                rgba(0.55, 0.96, 0.74, 1.0)
            };

            if toolbar.is_radial_subwheel() {
                draw_subwheel(
                    &self.target,
                    &self.factory,
                    &self.brush,
                    &self.stroke_round,
                    &self.subwheel_format,
                    &self.hub_format,
                    &self.subhub_sub_format,
                    toolbar,
                    width as f32 / scale,
                    height as f32 / scale,
                    tr,
                    toolbar.system_backdrop,
                    toolbar.high_contrast,
                );
                let finish = self.target.EndDraw(None, None);
                if let Err(err) = finish {
                    if err.code() == D2DERR_RECREATE_TARGET
                        && let Ok(target) = Self::create_target(&self.factory)
                        && let Ok(brush) =
                            target.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)
                    {
                        self.target = target;
                        self.brush = brush;
                    }
                    return false;
                }
                return BitBlt(
                    dc,
                    bounds.left,
                    bounds.top,
                    width,
                    height,
                    Some(self.mem_dc),
                    0,
                    0,
                    SRCCOPY,
                )
                .is_ok();
            }

            let wheel_mode = toolbar.is_wheel();
            let opened_action = toolbar.panel_action();
            if let Some(div_y) = toolbar.panel_divider_y() {
                let div_color = if toolbar.high_contrast {
                    colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOWTEXT)), 1.0)
                } else if light {
                    rgba(0.0, 0.0, 0.0, 0.12)
                } else {
                    rgba(1.0, 1.0, 1.0, 0.14)
                };
                self.brush.SetColor(&div_color);
                self.target.DrawLine(
                    Vector2 { X: 10.0, Y: div_y },
                    Vector2 {
                        X: ((width as f32 / scale) - 10.0).max(10.0),
                        Y: div_y,
                    },
                    &self.brush,
                    1.0,
                    None,
                );
            }
            if wheel_mode {
                let (inner_r, outer_r) = toolbar.wheel_radii();
                let (cx, cy) = toolbar.wheel_center();
                let center = Vector2 { X: cx, Y: cy };
                let count = toolbar.actions.len();
                let gap = 4.5_f32;
                let wedge_outer = outer_r - 2.0;
                let wedge_inner = inner_r + 2.0;
                for (index, action) in toolbar.actions.iter().copied().enumerate() {
                    let enabled = toolbar.enabled.contains(&action);
                    let confirmed = action == Action::Copy && toolbar.copied_until.is_some();
                    let hovered = (toolbar.hover == Some(action)
                        || (opened_action == Some(action) && toolbar.hover.is_none()))
                        && enabled;
                    if let Ok(wedge) = create_wedge(
                        &self.factory,
                        center,
                        wedge_inner,
                        wedge_outer,
                        index,
                        count,
                        gap,
                    ) {
                        let fill = if toolbar.high_contrast {
                            if hovered {
                                colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHT)), 1.0)
                            } else {
                                colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOW)), 1.0)
                            }
                        } else if toolbar.system_backdrop {
                            if confirmed {
                                rgba(0.24, 0.84, 0.56, 0.30)
                            } else if hovered {
                                if light {
                                    rgba(0.0, 0.47, 0.84, 0.24)
                                } else {
                                    rgba(0.26, 0.72, 1.0, 0.34)
                                }
                            } else if light {
                                rgba(1.0, 1.0, 1.0, 0.48)
                            } else {
                                rgba(1.0, 1.0, 1.0, 0.14)
                            }
                        } else if confirmed {
                            if light {
                                rgba(0.84, 0.97, 0.90, 1.0)
                            } else {
                                rgba(0.10, 0.28, 0.20, 1.0)
                            }
                        } else if hovered {
                            if light {
                                rgba(0.88, 0.94, 1.0, 1.0)
                            } else {
                                rgba(0.14, 0.26, 0.40, 1.0)
                            }
                        } else if light {
                            rgba(0.96, 0.97, 0.99, 1.0)
                        } else if theme == 5 {
                            rgba(0.16, 0.16, 0.18, 1.0)
                        } else {
                            rgba(0.06, 0.06, 0.08, 1.0)
                        };
                        let rim = if toolbar.high_contrast {
                            colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOWTEXT)), 1.0)
                        } else if toolbar.system_backdrop {
                            if light {
                                rgba(1.0, 1.0, 1.0, 0.78)
                            } else {
                                rgba(1.0, 1.0, 1.0, 0.28)
                            }
                        } else if light {
                            rgba(0.78, 0.80, 0.85, 1.0)
                        } else {
                            rgba(0.26, 0.28, 0.34, 1.0)
                        };
                        self.brush.SetColor(&fill);
                        self.target.FillGeometry(&wedge, &self.brush, None);
                        self.brush.SetColor(&rim);
                        self.target.DrawGeometry(&wedge, &self.brush, 1.0, None);
                    }
                    if (hovered || confirmed)
                        && let Ok(arc) = create_outer_arc(
                            &self.factory,
                            center,
                            wedge_outer - 1.2,
                            index,
                            count,
                            gap,
                        )
                    {
                        let arc_color = if toolbar.high_contrast {
                            colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHT)), 1.0)
                        } else if confirmed {
                            rgba(0.35, 0.92, 0.64, 1.0)
                        } else if light {
                            rgba(0.0, 0.40, 0.75, 1.0)
                        } else {
                            rgba(0.36, 0.80, 1.0, 1.0)
                        };
                        self.brush.SetColor(&arc_color);
                        self.target
                            .DrawGeometry(&arc, &self.brush, 2.8, Some(&self.stroke_round));
                    }
                }
                let hub_r = (inner_r - 2.5).max(8.0);
                let hub = D2D1_ELLIPSE {
                    point: center,
                    radiusX: hub_r,
                    radiusY: hub_r,
                };
                let hub_fill = if toolbar.high_contrast {
                    colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOW)), 1.0)
                } else if toolbar.system_backdrop {
                    if light {
                        rgba(1.0, 1.0, 1.0, 0.56)
                    } else {
                        rgba(1.0, 1.0, 1.0, 0.12)
                    }
                } else if light {
                    rgba(0.95, 0.96, 0.98, 1.0)
                } else {
                    rgba(0.08, 0.09, 0.11, 1.0)
                };
                let hub_rim = if toolbar.high_contrast {
                    colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOWTEXT)), 1.0)
                } else if toolbar.system_backdrop && !light {
                    rgba(1.0, 1.0, 1.0, 0.30)
                } else if light {
                    rgba(0.76, 0.79, 0.85, 1.0)
                } else {
                    rgba(0.28, 0.30, 0.36, 1.0)
                };
                self.brush.SetColor(&hub_fill);
                self.target.FillEllipse(&hub, &self.brush);
                self.brush.SetColor(&hub_rim);
                self.target.DrawEllipse(&hub, &self.brush, 1.1, None);
                if let Some(active) = toolbar
                    .hover
                    .or_else(|| toolbar.copied_until.is_some().then_some(Action::Copy))
                    .or(opened_action)
                {
                    let confirmed = active == Action::Copy && toolbar.copied_until.is_some();
                    self.brush.SetColor(&if confirmed {
                        confirmed_ink
                    } else {
                        ink_enabled
                    });
                    let hub_label: Vec<_> = active.label(tr, confirmed).encode_utf16().collect();
                    self.target.DrawText(
                        &hub_label,
                        &self.hub_format,
                        &rect(
                            center.X - hub_r + 5.0,
                            center.Y - hub_r + 4.0,
                            center.X + hub_r - 5.0,
                            center.Y + hub_r - 4.0,
                        ),
                        &self.brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                } else {
                    let emblem = if toolbar.high_contrast {
                        ink_enabled
                    } else if light {
                        rgba(0.08, 0.10, 0.14, 0.42)
                    } else {
                        rgba(1.0, 1.0, 1.0, 0.48)
                    };
                    draw_hub_emblem(
                        &self.target,
                        &self.brush,
                        &self.stroke_round,
                        center,
                        emblem,
                    );
                }
            }

            for (index, action) in toolbar.actions.iter().copied().enumerate() {
                let (left, top) = toolbar.cell(index);
                let (left, top) = (left as f32, top as f32);
                let enabled = toolbar.enabled.contains(&action);
                let confirmed = action == Action::Copy && toolbar.copied_until.is_some();
                let wheel_highlighted = (toolbar.hover == Some(action)
                    || (opened_action == Some(action) && toolbar.hover.is_none()))
                    && enabled;
                let hovered = toolbar.hover == Some(action) && !confirmed && enabled;
                let hc_on_highlight = toolbar.high_contrast
                    && if wheel_mode {
                        wheel_highlighted
                    } else {
                        hovered
                    };
                if !wheel_mode && hovered {
                    let pill = if toolbar.high_contrast {
                        colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHT)), 1.0)
                    } else if toolbar.system_backdrop {
                        if light {
                            rgba(0.0, 0.0, 0.0, 0.08)
                        } else {
                            rgba(1.0, 1.0, 1.0, 0.18)
                        }
                    } else if light {
                        rgba(0.88, 0.90, 0.93, 1.0)
                    } else {
                        rgba(0.21, 0.22, 0.26, 1.0)
                    };
                    self.brush.SetColor(&pill);
                    self.target.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(left + 2.0, top + 5.0, left + 74.0, top + 59.0),
                            radiusX: 9.0,
                            radiusY: 9.0,
                        },
                        &self.brush,
                    );
                }
                let ink = if hc_on_highlight {
                    colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)), 1.0)
                } else if confirmed {
                    confirmed_ink
                } else if enabled {
                    ink_enabled
                } else {
                    ink_disabled
                };
                self.brush.SetColor(&ink);
                let icon_y = if toolbar.content == 1 {
                    if wheel_mode { 21.0 } else { 22.0 }
                } else if wheel_mode {
                    9.0
                } else {
                    11.0
                };
                if toolbar.content != 2 {
                    for path in icon_paths(action, confirmed) {
                        for segment in path.windows(2) {
                            let point = |(x, y): (i32, i32)| Vector2 {
                                X: left + 28.0 + x as f32,
                                Y: top + icon_y + y as f32,
                            };
                            self.target.DrawLine(
                                point(segment[0]),
                                point(segment[1]),
                                &self.brush,
                                1.55,
                                Some(&self.stroke_round),
                            );
                        }
                    }
                }
                if toolbar.content != 1 {
                    let label: Vec<_> = action.label(tr, confirmed).encode_utf16().collect();
                    let (text_top, text_bottom) = if toolbar.content == 2 {
                        if wheel_mode { (0.0, 62.0) } else { (0.0, 64.0) }
                    } else if wheel_mode {
                        (31.0, 53.0)
                    } else {
                        (34.0, 57.0)
                    };
                    self.target.DrawText(
                        &label,
                        &self.format,
                        &rect(left, top + text_top, left + 76.0, top + text_bottom),
                        &self.brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            for (row, label, left, top, row_w, enabled) in toolbar.panel_rows() {
                let (left, top, right) = (left as f32, top as f32, (left + row_w) as f32);
                let bottom = top + super::ROW_HEIGHT as f32;
                let row_hovered = toolbar
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.hover == Some(row));
                if row_hovered {
                    let hover_bg = if toolbar.high_contrast {
                        colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHT)), 1.0)
                    } else if toolbar.system_backdrop {
                        if light {
                            rgba(0.0, 0.0, 0.0, 0.08)
                        } else {
                            rgba(1.0, 1.0, 1.0, 0.16)
                        }
                    } else if light {
                        rgba(0.88, 0.91, 0.95, 1.0)
                    } else {
                        rgba(0.20, 0.23, 0.28, 1.0)
                    };
                    self.brush.SetColor(&hover_bg);
                    self.target.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(left, top, right, bottom),
                            radiusX: 7.0,
                            radiusY: 7.0,
                        },
                        &self.brush,
                    );
                }
                let row_ink = if toolbar.high_contrast && row_hovered {
                    colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)), 1.0)
                } else if enabled {
                    ink_enabled
                } else {
                    ink_disabled
                };
                self.brush.SetColor(&row_ink);
                let label: Vec<_> = label.encode_utf16().collect();
                self.target.DrawText(
                    &label,
                    &self.menu_format,
                    &rect(left + 9.0, top, right - 8.0, bottom),
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Some(pager) = toolbar.panel_pagination() {
                let hovered_hit = toolbar.panel.as_ref().and_then(|panel| panel.hover);
                draw_pagination(
                    &self.target,
                    &self.brush,
                    &self.menu_format,
                    &self.pager_format,
                    &pager,
                    hovered_hit,
                    light,
                    toolbar.high_contrast,
                );
            }

            let finish = self.target.EndDraw(None, None);
            if let Err(err) = finish {
                if err.code() == D2DERR_RECREATE_TARGET
                    && let Ok(target) = Self::create_target(&self.factory)
                    && let Ok(brush) = target.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)
                {
                    self.target = target;
                    self.brush = brush;
                }
                return false;
            }
            BitBlt(
                dc,
                bounds.left,
                bounds.top,
                width,
                height,
                Some(self.mem_dc),
                0,
                0,
                SRCCOPY,
            )
            .is_ok()
        }
    }
}

pub(super) fn draw_dc(dc: HDC, toolbar: &Surface, bounds: RECT, tr: bool) -> bool {
    DC_PAINTER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = DcPainter::new().ok();
        }
        if let Some(painter) = slot.as_mut() {
            painter.paint(dc, toolbar, bounds, tr)
        } else {
            false
        }
    })
}

fn backdrop_tint(theme: usize, light: bool, wheel_only: bool) -> Color {
    // Keep the full-disk backdrop tint clear on standalone wheels so gaps between wedges stay crisp;
    // each glass material's distinct frosted tint lives inside the individual wedges and center hub.
    if wheel_only {
        return Color {
            A: 0,
            R: 0,
            G: 0,
            B: 0,
        };
    }
    match (theme, light) {
        (0, false) => Color {
            A: 48,
            R: 22,
            G: 28,
            B: 40,
        },
        (0, true) => Color {
            A: 145,
            R: 242,
            G: 247,
            B: 255,
        },
        (4, false) => Color {
            A: 102,
            R: 24,
            G: 30,
            B: 44,
        },
        (4, true) => Color {
            A: 182,
            R: 244,
            G: 247,
            B: 252,
        },
        (_, false) => Color {
            A: 168,
            R: 26,
            G: 30,
            B: 40,
        },
        (_, true) => Color {
            A: 215,
            R: 242,
            G: 244,
            B: 248,
        },
    }
}

unsafe fn draw_hub_emblem(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    center: Vector2,
    color: D2D1_COLOR_F,
) {
    // SAFETY: Called only inside BeginDraw..EndDraw on a live render target.
    unsafe {
        brush.SetColor(&color);
        let pill = D2D1_ROUNDED_RECT {
            rect: rect(
                center.X - 10.0,
                center.Y - 7.5,
                center.X + 10.0,
                center.Y + 3.5,
            ),
            radiusX: 4.5,
            radiusY: 4.5,
        };
        target.DrawRoundedRectangle(&pill, brush, 1.5, Some(stroke));
        for dx in [-4.8_f32, 0.0, 4.8] {
            target.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        X: center.X + dx,
                        Y: center.Y - 2.0,
                    },
                    radiusX: 1.35,
                    radiusY: 1.35,
                },
                brush,
            );
        }
        target.DrawLine(
            Vector2 {
                X: center.X - 5.5,
                Y: center.Y + 8.0,
            },
            Vector2 {
                X: center.X + 5.5,
                Y: center.Y + 8.0,
            },
            brush,
            1.5,
            Some(stroke),
        );
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_pagination(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    left_format: &IDWriteTextFormat,
    center_format: &IDWriteTextFormat,
    pager: &super::PanelPagination,
    hovered: Option<super::PanelHit>,
    light: bool,
    high_contrast: bool,
) {
    // SAFETY: Called only inside BeginDraw..EndDraw on a live render target.
    unsafe {
        let count_color = if high_contrast {
            colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOWTEXT)), 1.0)
        } else if light {
            rgba(0.10, 0.12, 0.16, 0.56)
        } else {
            rgba(0.95, 0.97, 1.0, 0.54)
        };
        brush.SetColor(&count_color);
        let page_text: Vec<u16> = pager.page_text.encode_utf16().collect();
        target.DrawText(
            &page_text,
            left_format,
            &rect(
                pager.label_left as f32,
                pager.label_top as f32,
                pager.label_right as f32,
                (pager.label_top + pager.label_height) as f32,
            ),
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );

        for button in [pager.previous, pager.next] {
            let is_hover = button.enabled && hovered == Some(button.hit);
            let box_rect = rect(
                button.left as f32,
                button.top as f32,
                (button.left + button.width) as f32,
                (button.top + button.height) as f32,
            );
            let rounded = D2D1_ROUNDED_RECT {
                rect: box_rect,
                radiusX: 11.0,
                radiusY: 11.0,
            };
            let fill = if high_contrast {
                if is_hover {
                    colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHT)), 1.0)
                } else {
                    colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOW)), 1.0)
                }
            } else if !button.enabled {
                if light {
                    rgba(0.0, 0.0, 0.0, 0.025)
                } else {
                    rgba(1.0, 1.0, 1.0, 0.03)
                }
            } else if is_hover {
                if light {
                    rgba(0.0, 0.0, 0.0, 0.11)
                } else {
                    rgba(1.0, 1.0, 1.0, 0.18)
                }
            } else if light {
                rgba(0.0, 0.0, 0.0, 0.045)
            } else {
                rgba(1.0, 1.0, 1.0, 0.07)
            };
            let border = if high_contrast {
                colorref_to_d2d(
                    COLORREF(GetSysColor(if button.enabled {
                        COLOR_WINDOWTEXT
                    } else {
                        COLOR_GRAYTEXT
                    })),
                    1.0,
                )
            } else if !button.enabled {
                if light {
                    rgba(0.0, 0.0, 0.0, 0.07)
                } else {
                    rgba(1.0, 1.0, 1.0, 0.09)
                }
            } else if is_hover {
                if light {
                    rgba(0.0, 0.0, 0.0, 0.22)
                } else {
                    rgba(1.0, 1.0, 1.0, 0.28)
                }
            } else if light {
                rgba(0.0, 0.0, 0.0, 0.13)
            } else {
                rgba(1.0, 1.0, 1.0, 0.17)
            };
            let text_color = if high_contrast {
                if is_hover {
                    colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)), 1.0)
                } else {
                    colorref_to_d2d(
                        COLORREF(GetSysColor(if button.enabled {
                            COLOR_WINDOWTEXT
                        } else {
                            COLOR_GRAYTEXT
                        })),
                        1.0,
                    )
                }
            } else if !button.enabled {
                if light {
                    rgba(0.10, 0.12, 0.16, 0.34)
                } else {
                    rgba(0.96, 0.98, 1.0, 0.34)
                }
            } else if light {
                rgba(0.08, 0.10, 0.14, 0.96)
            } else {
                rgba(0.98, 0.99, 1.0, 0.96)
            };
            brush.SetColor(&fill);
            target.FillRoundedRectangle(&rounded, brush);
            brush.SetColor(&border);
            target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(
                        box_rect.left + 0.5,
                        box_rect.top + 0.5,
                        box_rect.right - 0.5,
                        box_rect.bottom - 0.5,
                    ),
                    radiusX: 10.5,
                    radiusY: 10.5,
                },
                brush,
                1.0,
                None,
            );
            brush.SetColor(&text_color);
            let label: Vec<u16> = button.label.encode_utf16().collect();
            target.DrawText(
                &label,
                center_format,
                &box_rect,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

unsafe fn create_subwheel_format(write: &IDWriteFactory) -> Result<IDWriteTextFormat> {
    // SAFETY: DirectWrite factory and static strings stay valid across format setup.
    unsafe {
        let fmt = write.CreateTextFormat(
            w!("Segoe UI Variable"),
            None,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            11.0,
            w!(""),
        )?;
        fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
        let ellipsis = write.CreateEllipsisTrimmingSign(&fmt)?;
        fmt.SetTrimming(
            &DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            },
            &ellipsis,
        )?;
        Ok(fmt)
    }
}

unsafe fn create_subhub_sub_format(write: &IDWriteFactory) -> Result<IDWriteTextFormat> {
    // SAFETY: DirectWrite factory and static strings stay valid across format setup.
    unsafe {
        let fmt = write.CreateTextFormat(
            w!("Segoe UI Variable"),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            9.5,
            w!(""),
        )?;
        fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        Ok(fmt)
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_subwheel(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory1,
    brush: &ID2D1SolidColorBrush,
    stroke_round: &ID2D1StrokeStyle,
    slot_format: &IDWriteTextFormat,
    hub_format: &IDWriteTextFormat,
    sub_format: &IDWriteTextFormat,
    toolbar: &Surface,
    logical_w: f32,
    logical_h: f32,
    tr: bool,
    use_backdrop: bool,
    high_contrast: bool,
) {
    let slots = toolbar.subwheel_slots();
    if slots.is_empty() {
        return;
    }
    let light = toolbar.light;
    let theme = super::menu::Preference::Theme.get();
    let hovered_hit = toolbar.panel.as_ref().and_then(|panel| panel.hover);
    let center = Vector2 {
        X: logical_w * 0.5,
        Y: logical_h * 0.5,
    };
    let outer_r = (logical_w.min(logical_h) * 0.5).max(1.0);
    let inner_r = (outer_r * 0.33).round();
    let count = slots.len();
    let gap = 4.5_f32;
    let wedge_outer = (outer_r - 1.5).max(inner_r + 4.0);
    let wedge_inner = inner_r + 2.0;
    let label_r = inner_r + (outer_r - inner_r) * 0.54;
    let chord = (2.0 * label_r * (std::f32::consts::PI / count.max(2) as f32).sin() - 10.0)
        .clamp(52.0, 96.0);
    let box_h = ((outer_r - inner_r) * 0.58).clamp(32.0, 52.0);
    let base_wedge = if high_contrast {
        // SAFETY: Reads standard Windows High Contrast window background color.
        colorref_to_d2d(COLORREF(unsafe { GetSysColor(COLOR_WINDOW) }), 1.0)
    } else if use_backdrop {
        match (theme, light) {
            (4, false) => rgba(1.0, 1.0, 1.0, 0.21),
            (3, false) => rgba(0.92, 0.95, 1.0, 0.15),
            (_, false) => rgba(1.0, 1.0, 1.0, 0.16),
            (4, true) => rgba(1.0, 1.0, 1.0, 0.62),
            (3, true) => rgba(0.97, 0.98, 1.0, 0.68),
            (_, true) => rgba(1.0, 1.0, 1.0, 0.50),
        }
    } else if light {
        rgba(1.0, 1.0, 1.0, 1.0)
    } else if theme == 5 {
        rgba(0.15, 0.155, 0.175, 1.0)
    } else {
        rgba(0.02, 0.02, 0.03, 1.0)
    };
    let ink_enabled = if high_contrast {
        // SAFETY: Reads standard Windows High Contrast text color.
        colorref_to_d2d(COLORREF(unsafe { GetSysColor(COLOR_WINDOWTEXT) }), 1.0)
    } else if light {
        rgba(0.08, 0.10, 0.14, 1.0)
    } else {
        rgba(0.98, 0.99, 1.0, 1.0)
    };
    let ink_disabled = if high_contrast {
        // SAFETY: Reads standard Windows High Contrast gray text color.
        colorref_to_d2d(COLORREF(unsafe { GetSysColor(COLOR_GRAYTEXT) }), 1.0)
    } else if light {
        rgba(0.08, 0.10, 0.14, 0.36)
    } else {
        rgba(0.98, 0.99, 1.0, 0.36)
    };
    let ink_info = if high_contrast {
        ink_enabled
    } else if light {
        rgba(0.10, 0.12, 0.16, 0.72)
    } else {
        rgba(0.92, 0.94, 0.98, 0.78)
    };
    // SAFETY: Called only inside BeginDraw..EndDraw on a live Direct2D render target.
    unsafe {
        for (index, slot) in slots.iter().enumerate() {
            let hovered = slot.enabled && hovered_hit == Some(slot.hit);
            let is_empty = slot.label.is_empty();
            if let Ok(wedge) =
                create_wedge(factory, center, wedge_inner, wedge_outer, index, count, gap)
            {
                let fill = if high_contrast {
                    if hovered {
                        colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHT)), 1.0)
                    } else {
                        base_wedge
                    }
                } else if hovered {
                    if use_backdrop {
                        if light {
                            rgba(0.0, 0.47, 0.84, 0.24)
                        } else {
                            rgba(0.24, 0.72, 1.0, 0.34)
                        }
                    } else if light {
                        rgba(0.87, 0.94, 1.0, 1.0)
                    } else {
                        rgba(0.11, 0.23, 0.37, 1.0)
                    }
                } else if is_empty {
                    if use_backdrop {
                        if light {
                            rgba(1.0, 1.0, 1.0, 0.26)
                        } else {
                            rgba(1.0, 1.0, 1.0, 0.06)
                        }
                    } else if light {
                        rgba(0.95, 0.96, 0.98, 0.72)
                    } else if theme == 5 {
                        rgba(0.11, 0.115, 0.13, 0.82)
                    } else {
                        rgba(0.02, 0.02, 0.03, 0.78)
                    }
                } else {
                    base_wedge
                };
                let rim = if high_contrast {
                    ink_enabled
                } else if use_backdrop {
                    if light {
                        if hovered {
                            rgba(0.0, 0.42, 0.78, 0.48)
                        } else {
                            rgba(1.0, 1.0, 1.0, 0.78)
                        }
                    } else if hovered {
                        rgba(1.0, 1.0, 1.0, 0.50)
                    } else {
                        rgba(1.0, 1.0, 1.0, 0.26)
                    }
                } else if light {
                    rgba(0.76, 0.79, 0.85, 1.0)
                } else if theme == 5 {
                    rgba(0.30, 0.32, 0.38, 1.0)
                } else {
                    rgba(0.22, 0.23, 0.29, 1.0)
                };
                brush.SetColor(&fill);
                target.FillGeometry(&wedge, brush, None);
                brush.SetColor(&rim);
                target.DrawGeometry(&wedge, brush, 1.0, None);
            }
            if hovered
                && let Ok(arc) =
                    create_outer_arc(factory, center, wedge_outer - 1.2, index, count, gap)
            {
                let arc_color = if high_contrast {
                    colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHT)), 1.0)
                } else if light {
                    rgba(0.0, 0.42, 0.78, 0.98)
                } else {
                    rgba(0.36, 0.80, 1.0, 0.98)
                };
                brush.SetColor(&arc_color);
                target.DrawGeometry(&arc, brush, 2.8, Some(stroke_round));
            }
            if !is_empty {
                let angle = std::f64::consts::TAU * index as f64 / count as f64;
                let (sin, cos) = angle.sin_cos();
                let x = center.X + sin as f32 * label_r;
                let y = center.Y - cos as f32 * label_r;
                let is_pager =
                    matches!(slot.hit, super::PanelHit::Previous | super::PanelHit::Next);
                let text_color = if high_contrast && hovered {
                    colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)), 1.0)
                } else if slot.enabled {
                    ink_enabled
                } else if is_pager {
                    ink_disabled
                } else {
                    ink_info
                };
                brush.SetColor(&text_color);
                let wide: Vec<u16> = slot.label.encode_utf16().collect();
                target.DrawText(
                    &wide,
                    slot_format,
                    &rect(
                        x - chord * 0.5,
                        y - box_h * 0.5,
                        x + chord * 0.5,
                        y + box_h * 0.5,
                    ),
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
        // Center hub = clickable Back button (‹ Geri / ‹ Back) with optional page count below.
        let hub_r = (inner_r - 2.5).max(8.0);
        let back_hovered = hovered_hit == Some(super::PanelHit::Back);
        let hub = D2D1_ELLIPSE {
            point: center,
            radiusX: hub_r,
            radiusY: hub_r,
        };
        let hub_fill = if high_contrast {
            if back_hovered {
                colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHT)), 1.0)
            } else {
                base_wedge
            }
        } else if back_hovered {
            if use_backdrop {
                if light {
                    rgba(0.0, 0.47, 0.84, 0.28)
                } else {
                    rgba(0.24, 0.72, 1.0, 0.36)
                }
            } else if light {
                rgba(0.87, 0.94, 1.0, 1.0)
            } else {
                rgba(0.11, 0.23, 0.37, 1.0)
            }
        } else if use_backdrop {
            if light {
                rgba(1.0, 1.0, 1.0, 0.56)
            } else {
                rgba(1.0, 1.0, 1.0, 0.13)
            }
        } else if light {
            rgba(0.96, 0.97, 0.99, 1.0)
        } else if theme == 5 {
            rgba(0.12, 0.125, 0.145, 1.0)
        } else {
            rgba(0.03, 0.03, 0.045, 1.0)
        };
        let hub_rim = if high_contrast {
            ink_enabled
        } else if back_hovered {
            if light {
                rgba(0.0, 0.42, 0.78, 0.95)
            } else {
                rgba(0.36, 0.80, 1.0, 0.95)
            }
        } else if use_backdrop {
            if light {
                rgba(1.0, 1.0, 1.0, 0.76)
            } else {
                rgba(1.0, 1.0, 1.0, 0.28)
            }
        } else if light {
            rgba(0.76, 0.79, 0.85, 1.0)
        } else if theme == 5 {
            rgba(0.30, 0.32, 0.38, 1.0)
        } else {
            rgba(0.22, 0.23, 0.29, 1.0)
        };
        brush.SetColor(&hub_fill);
        target.FillEllipse(&hub, brush);
        brush.SetColor(&hub_rim);
        target.DrawEllipse(&hub, brush, if back_hovered { 1.6 } else { 1.0 }, None);

        let back_label: Vec<u16> = if tr { "‹ Geri" } else { "‹ Back" }
            .encode_utf16()
            .collect();
        let back_color = if high_contrast && back_hovered {
            colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)), 1.0)
        } else {
            ink_enabled
        };
        if let Some(page_text) = toolbar.subwheel_page_text() {
            brush.SetColor(&back_color);
            target.DrawText(
                &back_label,
                hub_format,
                &rect(
                    center.X - hub_r + 5.0,
                    center.Y - hub_r + 6.0,
                    center.X + hub_r - 5.0,
                    center.Y + 4.0,
                ),
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            brush.SetColor(&if high_contrast && back_hovered {
                back_color
            } else {
                ink_info
            });
            let page_wide: Vec<u16> = page_text.encode_utf16().collect();
            target.DrawText(
                &page_wide,
                sub_format,
                &rect(
                    center.X - hub_r + 6.0,
                    center.Y + 4.0,
                    center.X + hub_r - 6.0,
                    center.Y + hub_r - 6.0,
                ),
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        } else {
            brush.SetColor(&back_color);
            target.DrawText(
                &back_label,
                hub_format,
                &rect(
                    center.X - hub_r + 5.0,
                    center.Y - hub_r + 4.0,
                    center.X + hub_r - 5.0,
                    center.Y + hub_r - 4.0,
                ),
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

fn colorref_to_d2d(color: COLORREF, alpha: f32) -> D2D1_COLOR_F {
    let v = color.0;
    D2D1_COLOR_F {
        r: (v & 0xFF) as f32 / 255.0,
        g: ((v >> 8) & 0xFF) as f32 / 255.0,
        b: ((v >> 16) & 0xFF) as f32 / 255.0,
        a: alpha,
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
    use windows::Win32::UI::WindowsAndMessaging::*;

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
                    radial_subwheel: false,
                });
                let second = surface.draw(&toolbar, 320, 110, true);
                toolbar.radial = true;
                toolbar.panel = None;
                let small_wheel = surface.draw(&toolbar, 183, 183, true);
                let large_wheel = surface.draw(&toolbar, 239, 239, true);
                toolbar.high_contrast = true;
                let high_contrast_wheel = surface.draw(&toolbar, 239, 239, true);
                toolbar.high_contrast = false;
                toolbar.panel = Some(super::super::Panel {
                    kind: 4,
                    items: vec![(2, "Düz metin olarak kopyala".into())],
                    page: 0,
                    page_size: 7,
                    hover: None,
                    pressed: None,
                    original: RECT::default(),
                    toolbar_y: 0,
                    list_y: 0,
                    width: 260,
                    radial_subwheel: true,
                });
                let subwheel = surface.draw(&toolbar, 260, 260, true);
                surface.detach();
                first
                    .and(second)
                    .and(small_wheel)
                    .and(large_wheel)
                    .and(high_contrast_wheel)
                    .and(subwheel)
            })();
            let _ = DestroyWindow(hwnd);
            result
        }
    }
}
