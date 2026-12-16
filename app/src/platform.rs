//! Системные утилиты: разбор CLI (`--screenshot`, `--self-test`) и загрузка кириллического шрифта в egui.
//!
//! # Назначение модуля
//! - Парсит аргументы командной строки `--screenshot <file.png>` и `--self-test <file.json>`.
//! - Загружает системный TTF-шрифт (`Segoe UI` / `Arial` / `Tahoma` / `DejaVu Sans`) в `egui::FontDefinitions`,
//!   обеспечивая чёткий антиалиасинг кириллицы, латиницы и символов `°`, `↔`, `→`.
//! - Сохраняет RGBA-буфер OpenGL в валидный PNG с вертикальным отражением (OpenGL bottom-up -> PNG top-down).

use std::path::{Path, PathBuf};

/// Разобранные параметры командной строки приложения.
#[derive(Debug, Clone, Default)]
pub struct CliOptions {
    /// Путь для сохранения скриншота по флагу `--screenshot <file.png>`.
    pub screenshot_path: Option<PathBuf>,
    /// Путь для сохранения JSON-отчёта самотеста по флагу `--self-test <file.json>`.
    pub self_test_path: Option<PathBuf>,
}

impl CliOptions {
    /// Разбирает `std::env::args()` в структуру `CliOptions`.
    pub fn parse_from_env() -> Self {
        let mut opts = Self::default();
        let args: Vec<String> = std::env::args().collect();
        let mut i = 1;
        while i < args.len() {
            let a = &args[i];
            if a == "--screenshot" {
                if let Some(val) = args.get(i + 1) {
                    opts.screenshot_path = Some(PathBuf::from(val));
                    i += 2;
                    continue;
                }
            } else if let Some(val) = a.strip_prefix("--screenshot=") {
                opts.screenshot_path = Some(PathBuf::from(val));
            } else if a == "--self-test" {
                if let Some(val) = args.get(i + 1) {
                    opts.self_test_path = Some(PathBuf::from(val));
                    i += 2;
                    continue;
                }
            } else if let Some(val) = a.strip_prefix("--self-test=") {
                opts.self_test_path = Some(PathBuf::from(val));
            }
            i += 1;
        }
        opts
    }

    /// Возвращает `true`, если приложение запущено в автоматическом режиме (`--screenshot` или `--self-test`).
    pub fn is_headless_check(&self) -> bool {
        self.screenshot_path.is_some() || self.self_test_path.is_some()
    }
}

/// Устанавливает системный шрифт с поддержкой кириллицы в `egui::Context` и применяет тёмную тему DesignDoll.
pub fn configure_egui_style_and_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\tahoma.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "studio_cyrillic".to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "studio_cyrillic".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("studio_cyrillic".to_owned());
            break;
        }
    }
    ctx.set_fonts(fonts);

    // Тёмная студийная палитра DesignDoll 6.1 (графитово-угольный WPF-стиль с чёткими границами 1px)
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = egui::Color32::from_rgb(34, 36, 40);
    visuals.panel_fill = egui::Color32::from_rgb(32, 34, 38);
    visuals.faint_bg_color = egui::Color32::from_rgb(42, 45, 51);
    visuals.extreme_bg_color = egui::Color32::from_rgb(22, 24, 28);
    visuals.selection.bg_fill = egui::Color32::from_rgb(72, 108, 224);
    visuals.selection.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(138, 168, 255));
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(56, 60, 68));
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(224, 228, 235));
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(46, 49, 56);
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(62, 66, 76));
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(62, 67, 78);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(112, 138, 220));
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(72, 108, 224);
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(232, 158, 56));
    visuals.window_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(64, 68, 78));
    visuals.window_corner_radius = egui::CornerRadius::same(4);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(5.0, 4.0);
    style.spacing.button_padding = egui::vec2(6.0, 2.5);
    ctx.set_style(style);
}

/// Сохраняет сырой RGBA-буфер OpenGL (`bottom-up`) в PNG-файл (`top-down`).
///
/// # Инварианты
/// - Создаёт родительские каталоги при необходимости.
/// - Переворачивает строки по вертикали, так как `glReadPixels` читает снизу вверх.
/// - Принудительно устанавливает альфа-канал = `255`, чтобы прозрачность окна не портила скриншот.
pub fn save_rgba_gl_png(path: &Path, width: u32, height: u32, bottom_up_rgba: &[u8]) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("Zero-sized screenshot framebuffer".to_string());
    }
    let row_bytes = (width as usize) * 4;
    if bottom_up_rgba.len() < row_bytes * (height as usize) {
        return Err("Screenshot buffer smaller than width*height*4".to_string());
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
        }
    }
    let mut top_down = vec![0u8; row_bytes * (height as usize)];
    for y in 0..(height as usize) {
        let src_y = (height as usize - 1) - y;
        let src = &bottom_up_rgba[src_y * row_bytes..(src_y + 1) * row_bytes];
        let dst = &mut top_down[y * row_bytes..(y + 1) * row_bytes];
        dst.copy_from_slice(src);
        for px in dst.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }
    let file = std::fs::File::create(path).map_err(|e| format!("create png: {e}"))?;
    let w = std::io::BufWriter::new(file);
    let mut encoder = png::Encoder::new(w, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| format!("png header: {e}"))?;
    writer.write_image_data(&top_down).map_err(|e| format!("png data: {e}"))?;
    Ok(())
}
