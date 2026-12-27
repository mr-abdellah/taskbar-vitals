//! Drawing. Uses Direct2D's software target: it redraws once a second, and this way
//! the GPU driver is never loaded and the monitor does not show up in its own numbers.
use crate::claude::Usage;
use std::collections::VecDeque;
use windows::core::{w, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::Graphics::DirectWrite::*;
use windows_numerics::Vector2;

pub const WIDTH: f32 = 280.0;
/// Height of the panel, with this many Claude limits.
pub fn height(limits: usize) -> f32 {
    TOP * 2.0 + ROW * 3.0 + GAP * 2.0 + (GAP + LIMIT) * limits as f32
}
/// Points in a graph, one per second.
pub const HISTORY: usize = 60;

const TOP: f32 = 14.0;
const SIDE: f32 = 18.0;
const ROW: f32 = 58.0;
/// A Claude limit: the same text line, with a bar instead of a graph.
const LIMIT: f32 = 35.0;
const BAR: f32 = 4.0;
const GAP: f32 = 12.0;
const TEXT_H: f32 = 26.0;

const BACKGROUND: u32 = 0x16181d;
const TEXT: u32 = 0xf2f4f7;
const MUTED: u32 = 0x8d94a3;
pub const ACCENT: u32 = 0x7dd3b0;
pub const HOT: u32 = 0xf0a868;
pub const HOT_FROM: f32 = 90.0;

pub struct Row {
    pub label: &'static str,
    pub detail: String,
    /// None = no reading (for example no NVIDIA GPU).
    pub value: Option<f32>,
    pub history: VecDeque<f32>,
}

impl Row {
    pub fn new(label: &'static str) -> Self {
        Self {
            label,
            detail: String::new(),
            value: None,
            history: VecDeque::with_capacity(HISTORY),
        }
    }

    pub fn push(&mut self, value: Option<f32>, detail: String) {
        self.value = value;
        self.detail = detail;
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(value.unwrap_or(0.0).clamp(0.0, 100.0));
    }
}

pub struct Painter {
    factory: ID2D1Factory,
    label: IDWriteTextFormat,
    detail: IDWriteTextFormat,
    value: IDWriteTextFormat,
    target: Option<ID2D1HwndRenderTarget>,
}

impl Painter {
    pub fn new() -> Result<Self> {
        unsafe {
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = |size, weight, align| -> Result<IDWriteTextFormat> {
                let f = dw.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-us"),
                )?;
                f.SetTextAlignment(align)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_FAR)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(f)
            };
            Ok(Self {
                factory: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                label: format(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING)?,
                detail: format(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING)?,
                value: format(19.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
                target: None,
            })
        }
    }

    /// Forget the target, so the next paint creates one with the current size and DPI.
    pub fn reset(&mut self) {
        self.target = None;
    }

    pub fn paint(
        &mut self,
        hwnd: HWND,
        size: (u32, u32),
        dpi: f32,
        rows: &[Row; 3],
        usage: &[Usage],
    ) -> Result<()> {
        if self.target.is_none() {
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };
            let window = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U { width: size.0, height: size.1 },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            self.target = Some(unsafe { self.factory.CreateHwndRenderTarget(&props, &window)? });
        }
        let target = self.target.clone().unwrap();
        let drawn = unsafe {
            target.BeginDraw();
            target.Clear(Some(&color(BACKGROUND, 1.0)));
            let rows = rows
                .iter()
                .enumerate()
                .try_for_each(|(i, row)| self.row(&target, TOP + i as f32 * (ROW + GAP), row));
            let limits = usage.iter().enumerate().try_for_each(|(i, limit)| {
                let y = TOP + (ROW + GAP) * 3.0 + i as f32 * (LIMIT + GAP);
                self.limit(&target, y, limit)
            });
            target.EndDraw(None, None).and(rows).and(limits)
        };
        if drawn.is_err() {
            self.reset();
        }
        drawn
    }

    unsafe fn row(&self, t: &ID2D1HwndRenderTarget, y: f32, row: &Row) -> Result<()> {
        let right = WIDTH - SIDE;
        let accent = self.line(t, y, 40.0, (row.label, &row.detail, row.value))?;

        let (top, bottom) = (y + TEXT_H + 5.0, y + ROW);
        let line = t.CreateSolidColorBrush(&color(MUTED, 0.25), None)?;
        t.DrawLine(
            Vector2 { X: SIDE, Y: bottom },
            Vector2 { X: right, Y: bottom },
            &line,
            1.0,
            None,
        );
        if row.history.len() < 2 {
            return Ok(());
        }
        let step = (right - SIDE) / (HISTORY - 1) as f32;
        let first = right - step * (row.history.len() - 1) as f32;
        let points: Vec<Vector2> = row
            .history
            .iter()
            .enumerate()
            .map(|(i, v)| Vector2 {
                X: first + i as f32 * step,
                Y: bottom - 0.75 - v / 100.0 * (bottom - top - 1.5),
            })
            .collect();

        let fill = t.CreateSolidColorBrush(&color(accent, 0.13), None)?;
        let floor = [Vector2 { X: right, Y: bottom }, Vector2 { X: first, Y: bottom }];
        t.FillGeometry(&self.shape(&points, Some(&floor))?, &fill, None);
        let stroke = t.CreateSolidColorBrush(&color(accent, 1.0), None)?;
        t.DrawGeometry(&self.shape(&points, None)?, &stroke, 1.5, None);
        Ok(())
    }

    /// Label, detail and percentage on one line. Returns the colour that goes with the value.
    unsafe fn line(
        &self,
        t: &ID2D1HwndRenderTarget,
        y: f32,
        indent: f32,
        (label, detail, value): (&str, &str, Option<f32>),
    ) -> Result<u32> {
        let hot = value.is_some_and(|v| v >= HOT_FROM);
        let number = value.map_or("–".into(), |v| format!("{v:.0}%"));
        let text = |s: &str, f: &IDWriteTextFormat, x: f32, bottom: f32, rgb: u32| -> Result<()> {
            let s: Vec<u16> = s.encode_utf16().collect();
            let area = D2D_RECT_F { left: x, top: y, right: WIDTH - SIDE, bottom: y + bottom };
            let brush = t.CreateSolidColorBrush(&color(rgb, 1.0), None)?;
            t.DrawText(&s, f, &area, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            Ok(())
        };
        // The bottoms differ so the three font sizes share one baseline.
        text(label, &self.label, SIDE, TEXT_H - 3.0, TEXT)?;
        text(detail, &self.detail, SIDE + indent, TEXT_H - 3.2, MUTED)?;
        text(&number, &self.value, SIDE, TEXT_H - 1.5, if hot { HOT } else { TEXT })?;
        Ok(if hot { HOT } else { ACCENT })
    }

    unsafe fn limit(&self, t: &ID2D1HwndRenderTarget, y: f32, limit: &Usage) -> Result<()> {
        let accent = self.line(t, y, 74.0, (limit.label, &limit.detail, Some(limit.used)))?;
        let bar = |share: f32, rgb: u32, a: f32| -> Result<()> {
            let right = SIDE + (WIDTH - SIDE * 2.0) * share;
            let rect = D2D_RECT_F { left: SIDE, top: y + LIMIT - BAR, right, bottom: y + LIMIT };
            let shape = D2D1_ROUNDED_RECT { rect, radiusX: BAR / 2.0, radiusY: BAR / 2.0 };
            t.FillRoundedRectangle(&shape, &t.CreateSolidColorBrush(&color(rgb, a), None)?);
            Ok(())
        };
        bar(1.0, MUTED, 0.25)?;
        let share = limit.used.clamp(0.0, 100.0) / 100.0;
        if share > 0.0 {
            bar(share, accent, 1.0)?;
        }
        Ok(())
    }

    /// The graph as an open line, or closed along `floor` for the area below it.
    unsafe fn shape(&self, points: &[Vector2], floor: Option<&[Vector2]>) -> Result<ID2D1PathGeometry> {
        let path = self.factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        let (begin, end) = match floor {
            Some(_) => (D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED),
            None => (D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN),
        };
        sink.BeginFigure(points[0], begin);
        sink.AddLines(&points[1..]);
        if let Some(floor) = floor {
            sink.AddLines(floor);
        }
        sink.EndFigure(end);
        sink.Close()?;
        Ok(path)
    }
}

fn color(rgb: u32, a: f32) -> D2D1_COLOR_F {
    let c = |shift: u32| (rgb >> shift & 0xff) as f32 / 255.0;
    D2D1_COLOR_F { r: c(16), g: c(8), b: c(0), a }
}
