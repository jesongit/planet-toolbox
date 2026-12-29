use super::{package, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use tauri::{LogicalSize, Manager, PhysicalPosition, WebviewWindow};

#[derive(Serialize, Deserialize, Clone, Copy)]
pub(super) struct Layout {
    pub x: i32,
    pub y: i32,
    pub width: f64,
    pub height: f64,
}

impl Layout {
    pub fn current(window: &WebviewWindow) -> Option<Self> {
        let p = window.outer_position().ok()?;
        let size = window
            .inner_size()
            .ok()?
            .to_logical::<f64>(window.scale_factor().ok()?);
        Some(Self {
            x: p.x,
            y: p.y,
            width: size.width,
            height: size.height,
        })
    }

    fn load() -> Option<Self> {
        let data = package::read(&package::directory()?.join("window.json"), 1024)?;
        serde_json::from_slice(&data).ok()
    }

    pub fn save(self) -> Option<()> {
        let dir = package::directory()?;
        let mut file = tempfile::NamedTempFile::new_in(&dir).ok()?;
        file.write_all(&serde_json::to_vec(&self).ok()?).ok()?;
        file.persist(dir.join("window.json")).ok()?;
        Some(())
    }

    pub fn initial(main: &WebviewWindow) -> Option<Self> {
        let previous = Self::load();
        let monitor = previous
            .and_then(|s| {
                main.monitor_from_point(s.x.into(), s.y.into())
                    .ok()
                    .flatten()
            })
            .or_else(|| main.current_monitor().ok().flatten())
            .or_else(|| main.app_handle().primary_monitor().ok().flatten())?;
        let rect = monitor.work_area();
        let scale = monitor.scale_factor();
        let x = rect.position.x;
        let y = rect.position.y;
        let right = x + rect.size.width as i32;
        let bottom = y + rect.size.height as i32;
        let main_pos = main.outer_position().ok()?;
        let main_width = main.outer_size().ok()?.width as i32;
        let mut layout = previous.unwrap_or(Self {
            x: main_pos.x + main_width + 8,
            y: main_pos.y,
            width: 360.,
            height: 690.,
        });
        layout.width = layout
            .width
            .clamp(320., (rect.size.width as f64 / scale).max(320.));
        layout.height = layout
            .height
            .clamp(400., (rect.size.height as f64 / scale).max(400.));
        let max_x = (right - (layout.width * scale).round() as i32).max(x);
        let max_y = (bottom - (layout.height * scale).round() as i32).max(y);
        if previous.is_none() && layout.x > max_x {
            layout.x = main_pos.x - (layout.width * scale) as i32 - 8;
        }
        layout.x = layout.x.clamp(x, max_x);
        layout.y = layout.y.clamp(y, max_y);
        Some(layout)
    }
    pub fn apply(self, window: &WebviewWindow) -> Result<()> {
        window
            .set_position(PhysicalPosition::new(self.x, self.y))
            .map_err(|_| "window")?;
        window
            .set_size(LogicalSize::new(self.width, self.height))
            .map_err(|_| "window")
    }
}

pub(super) fn resize(window: &WebviewWindow, height: f64) -> Result<()> {
    let current = Layout::current(window).ok_or("window")?;
    let max = window
        .current_monitor()
        .ok()
        .flatten()
        .map(|m| m.work_area().size.height as f64 / m.scale_factor())
        .unwrap_or(height);
    window
        .set_size(LogicalSize::new(current.width, height.min(max).max(400.)))
        .map_err(|_| "window")
}
