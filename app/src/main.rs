#![allow(dead_code)]
//! Главная точка входа 3D-студии Doll Studio (Rust + eframe/egui + аппаратный OpenGL 3.3 glow).
//!
//! # Возможности запуска (CLI)
//! - Обычный запуск: открывает интерактивную 3D-студию `1280x760`.
//! - `--screenshot <file.png>`: открывает окно без перехвата фокуса (`with_active(false)`, на Windows
//!   `WindowLevel::AlwaysOnBottom`), отрисовывает 120 кадров, считывает OpenGL framebuffer через
//!   `gl.read_pixels`, сохраняет PNG и завершается с кодом `0`.
//! - `--self-test <file.json>`: выполняет пошаговую проверку камеры, IK-позирования, морфинга,
//!   масштабирования, коробок, Undo и 3-колоночного HUD, сохраняет JSON-отчёт и завершается.

mod assets;
mod camera;
mod math3d;
mod platform;
mod renderer;
mod rig;
mod scene;
mod selftest;
mod ui;

use assets::StudioAssets;
use glow::HasContext;
use platform::{configure_egui_style_and_fonts, save_rgba_gl_png, CliOptions};
use renderer::GlStudioRenderer;
use rig::{bone, PosePreset};
use scene::{ActiveTag, SceneState};
use selftest::{write_self_test_report, SelfTestRunner};
use std::sync::{Arc, Mutex};
use ui::{draw_studio_frame, ViewportInteraction};

struct DollStudioApp {
    cli: CliOptions,
    assets: StudioAssets,
    scene: SceneState,
    gl_renderer: Arc<Mutex<Option<GlStudioRenderer>>>,
    inter: ViewportInteraction,
    self_test: Option<SelfTestRunner>,
    frame_count: u32,
    screenshot_saved: Arc<Mutex<bool>>,
}

impl DollStudioApp {
    fn new(cc: &eframe::CreationContext<'_>, cli: CliOptions) -> Self {
        configure_egui_style_and_fonts(&cc.egui_ctx);
        let assets = StudioAssets::load_embedded();
        let mut scene = SceneState::new(&assets);
        scene.apply_pose_preset(PosePreset::Contrapposto, &assets);
        scene.set_status("Готово: ПКМ — вращение, СКМ/Пробел — панорама, ЛКМ по маркеру — поза");
        let self_test = cli.self_test_path.as_ref().map(|_| SelfTestRunner::new(&scene));
        Self {
            cli,
            assets,
            scene,
            gl_renderer: Arc::new(Mutex::new(None)),
            inter: ViewportInteraction::default(),
            self_test,
            frame_count: 0,
            screenshot_saved: Arc::new(Mutex::new(false)),
        }
    }

    fn handle_hotkeys(&mut self, ctx: &egui::Context) {
        // Do not steal editing shortcuts from text fields (e.g. labels or numeric editors).
        if ctx.wants_keyboard_input() {
            return;
        }
        ctx.input(|i| {
            let ctrl = i.modifiers.ctrl || i.modifiers.command;
            let alt = i.modifiers.alt;
            if ctrl && i.key_pressed(egui::Key::Z) {
                if i.modifiers.shift {
                    self.scene.redo(&self.assets);
                } else {
                    self.scene.undo(&self.assets);
                }
            }
            if ctrl && i.key_pressed(egui::Key::Y) {
                self.scene.redo(&self.assets);
            }
            if ctrl && i.key_pressed(egui::Key::S) {
                if let Err(e) = self.scene.save_scene_to_file(std::path::Path::new("saves/scene_slot1.dds")) {
                    self.scene.set_status(format!("Ошибка сохранения: {e}"));
                }
            }
            if ctrl && i.key_pressed(egui::Key::D) {
                self.scene.duplicate_selected_model(&self.assets);
            }
            if ctrl && i.key_pressed(egui::Key::G) {
                if self.scene.selected_model().map_or(false, |model| !model.locked) {
                    self.scene.push_undo();
                    if let Some(m) = self.scene.selected_model_mut() {
                        m.snap_to_ground(&self.assets);
                    }
                    self.scene.set_status("Модель поставлена на пол (Ctrl+G)");
                }
            }
            if alt && i.key_pressed(egui::Key::S) {
                self.scene.silhouette_mode = !self.scene.silhouette_mode;
            }
            if !ctrl && !alt && i.key_pressed(egui::Key::F) {
                if let Some(m) = self.scene.selected_model() {
                    self.scene.working_camera.eye = m.world_bone_pos[bone::ROOT];
                }
            }
            if !ctrl && i.key_pressed(egui::Key::ArrowLeft) {
                let wc = self.scene.working_camera.clone();
                self.scene.active_camera_mut().copy_view_from(&wc, false);
                self.scene.set_status("3D Вид → Вид с камеры");
            }
            if !ctrl && i.key_pressed(egui::Key::ArrowRight) {
                let ac = self.scene.active_camera().clone();
                self.scene.working_camera.copy_view_from(&ac, false);
                self.scene.set_status("Вид с камеры → 3D Вид");
            }
            if !ctrl && !alt {
                if i.key_pressed(egui::Key::Num1) { self.scene.active_tag = ActiveTag::Pose; }
                if i.key_pressed(egui::Key::Num2) { self.scene.active_tag = ActiveTag::Position; }
                if i.key_pressed(egui::Key::Num3) { self.scene.active_tag = ActiveTag::Scale; }
                if i.key_pressed(egui::Key::Num4) { self.scene.active_tag = ActiveTag::Morphing; }
                if i.key_pressed(egui::Key::Num5) { self.scene.active_tag = ActiveTag::HandFoot; }
                if i.key_pressed(egui::Key::Num6) { self.scene.active_tag = ActiveTag::Synthesis; }
                if i.key_pressed(egui::Key::Num7) { self.scene.active_tag = ActiveTag::BoxTool; }
                if i.key_pressed(egui::Key::Num8) { self.scene.active_tag = ActiveTag::Sketch; }
                if i.key_pressed(egui::Key::Num9) { self.scene.active_tag = ActiveTag::Effect; }
                if i.key_pressed(egui::Key::Num0) { self.scene.active_tag = ActiveTag::Library; }
                if i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals) {
                    self.scene.working_camera.zoom(1.0);
                }
                if i.key_pressed(egui::Key::Minus) {
                    self.scene.working_camera.zoom(-1.0);
                }
            }
        });
    }
}

impl eframe::App for DollStudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame_count += 1;
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.05);

        if *self.screenshot_saved.lock().unwrap() {
            std::process::exit(0);
        }

        // Постоянный repaint в автоматических режимах, чтобы окно гарантированно дорисовывало 120 кадров без фокуса
        if self.cli.is_headless_check() {
            ctx.request_repaint();
        }

        if self.self_test.is_none() {
            self.handle_hotkeys(ctx);
        }

        self.scene.update_dirty_models(&self.assets);

        let metrics = draw_studio_frame(
            ctx,
            &mut self.scene,
            &self.assets,
            &self.gl_renderer,
            &mut self.inter,
            self.self_test.is_none(),
            dt,
        );

        // Аппаратный экспорт чистого PNG без интерфейса по кнопке «PNG»
        if let Some(export_path) = self.scene.pending_export_png.take() {
            let export_cam = if self.scene.show_camera_view {
                self.scene.active_camera().clone()
            } else {
                self.scene.working_camera.clone()
            };
            let pkt = Arc::new(renderer::build_draw_packet(
                &self.scene,
                &self.assets,
                &export_cam,
                1280.0 / 960.0,
                false,
            ));
            let gl_r = Arc::clone(&self.gl_renderer);
            let screen_rect = ctx.screen_rect();
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Debug,
                egui::Id::new("offscreen_png_export"),
            ))
            .add(egui::PaintCallback {
                rect: screen_rect,
                callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                    let mut guard = gl_r.lock().unwrap();
                    let gl = painter.gl();
                    let r = guard.get_or_insert_with(|| unsafe { GlStudioRenderer::new(gl) });
                    if let Err(e) = unsafe { r.render_offscreen_png(gl, &pkt, 1280, 960, &export_path) } {
                        eprintln!("Offscreen PNG export error: {e}");
                    }
                })),
            });
            self.scene.set_status("Чистый PNG сохранён: exports/render.png");
        }

        // Выполнение самотеста `--self-test`
        if let Some(runner) = self.self_test.as_mut() {
            if let Some(results) = runner.tick(&mut self.scene, &self.assets, &metrics) {
                if let Some(path) = &self.cli.self_test_path {
                    if let Err(e) = write_self_test_report(path, &results) {
                        eprintln!("Self-test report write error: {e}");
                        std::process::exit(1);
                    }
                }
                let ok = results.iter().all(|r| r.passed);
                std::process::exit(if ok { 0 } else { 2 });
            }
        }

        // Захват скриншота `--screenshot` на 120-м кадре через финальный OpenGL callback на переднем слое
        if let Some(shot_path) = &self.cli.screenshot_path {
            if self.frame_count >= 120 {
                let path = shot_path.clone();
                let flag = Arc::clone(&self.screenshot_saved);
                let screen_rect = ctx.screen_rect();
                ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Debug,
                    egui::Id::new("screenshot_capture"),
                ))
                .add(egui::PaintCallback {
                    rect: screen_rect,
                    callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                        let gl = painter.gl();
                        let [w, h] = info.screen_size_px;
                        if w > 0 && h > 0 {
                            let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
                            unsafe {
                                gl.finish();
                                gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
                                gl.read_pixels(
                                    0,
                                    0,
                                    w as i32,
                                    h as i32,
                                    glow::RGBA,
                                    glow::UNSIGNED_BYTE,
                                    glow::PixelPackData::Slice(Some(&mut buf)),
                                );
                            }
                            if let Err(e) = save_rgba_gl_png(&path, w, h, &buf) {
                                eprintln!("Screenshot error: {e}");
                            }
                            *flag.lock().unwrap() = true;
                        }
                    })),
                });
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    let cli = CliOptions::parse_from_env();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Doll Studio 3D")
        .with_inner_size([1280.0, 760.0])
        .with_min_inner_size([860.0, 560.0]);

    if cli.is_headless_check() {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    let options = eframe::NativeOptions {
        viewport,
        depth_buffer: 24,
        multisampling: 4,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "Doll Studio 3D",
        options,
        Box::new(move |cc| Ok(Box::new(DollStudioApp::new(cc, cli)))),
    )
}
