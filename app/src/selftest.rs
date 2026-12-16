//! Автоматический сценарий самопроверки (`--self-test <file.json>`).
//!
//! # Назначение модуля
//! Пошагово тестирует базовый цикл работы 3D-студии (навигация камеры, IK-позирование,
//! пресеты поз, морфинг, масштабирование, материалы, 3D-коробки, Undo и 3-колоночный HUD)
//! и формирует отчёт JSON в формате Craft Anything (`version: 1`, `steps: [move, act, hud]`).

use crate::assets::StudioAssets;
use crate::math3d::{Vec3, ViewportRect};
use crate::rig::{bone, PoseHandleId, PosePreset};
use crate::scene::SceneState;
use std::path::Path;

/// Результат проверки одного шага самотеста.
#[derive(Debug, Clone)]
pub struct TestStepResult {
    pub step: &'static str,
    pub passed: bool,
    pub detail: String,
}

/// Метрики отрисованной раскладки интерфейса для проверки шага `hud`.
#[derive(Debug, Clone, Copy, Default)]
pub struct HudMetrics {
    pub main_viewport: ViewportRect,
    pub camera_viewport: ViewportRect,
    pub left_panel_w: f32,
    pub right_panel_w: f32,
    pub effect_bar_h: f32,
}

/// Состояние пошаговой машины самотестирования.
pub struct SelfTestRunner {
    frame: u32,
    initial_cam_pos: Vec3,
    initial_wrist_pos: Vec3,
    cam_moved_dist: f32,
    wrist_moved_dist: f32,
    morph_vertex_delta: f32,
    height_growth_units: f32,
    undo_restored: bool,
    boxes_created: usize,
    sketch_hits: usize,
    obj_exported_tris: usize,
    save_load_ok: bool,
    hud_visible_handles: usize,
    hud_layout_valid: bool,
}

impl SelfTestRunner {
    /// Инициализирует самотест и фиксирует исходные координаты камеры и правой кисти.
    pub fn new(scene: &SceneState) -> Self {
        let wrist = scene
            .selected_model()
            .map(|m| m.world_bone_pos[bone::R_WRIST])
            .unwrap_or(Vec3::ZERO);
        Self {
            frame: 0,
            initial_cam_pos: scene.working_camera.position(),
            initial_wrist_pos: wrist,
            cam_moved_dist: 0.0,
            wrist_moved_dist: 0.0,
            morph_vertex_delta: 0.0,
            height_growth_units: 0.0,
            undo_restored: false,
            boxes_created: 0,
            sketch_hits: 0,
            obj_exported_tris: 0,
            save_load_ok: false,
            hud_visible_handles: 0,
            hud_layout_valid: false,
        }
    }

    /// Выполняет очередной кадр самотеста. Возвращает `Some(results)` после завершения всех фаз.
    pub fn tick(
        &mut self,
        scene: &mut SceneState,
        assets: &StudioAssets,
        hud: &HudMetrics,
    ) -> Option<Vec<TestStepResult>> {
        self.frame += 1;

        match self.frame {
            1..=20 => {
                scene.working_camera.orbit(6.0, -2.5);
                scene.working_camera.zoom(0.15);
                if let Some(m) = scene.selected_model_mut() {
                    m.drag_handle_to(PoseHandleId::RightHand, Vec3::new(-18.0, 62.0, 12.0));
                    m.rebuild(assets);
                }
                if self.frame == 20 {
                    self.cam_moved_dist = scene.working_camera.position().distance(self.initial_cam_pos);
                    if let Some(m) = scene.selected_model() {
                        self.wrist_moved_dist = m.world_bone_pos[bone::R_WRIST].distance(self.initial_wrist_pos);
                    }
                }
            }
            25 => {
                scene.apply_pose_preset(PosePreset::Contrapposto, assets);
            }
            30 => {
                let before_v = scene
                    .selected_model()
                    .map(|m| m.skinned_positions.clone())
                    .unwrap_or_default();
                if let Some(m) = scene.selected_model_mut() {
                    if m.morph.weights.len() > 2 {
                        m.morph.weights[2] = 0.9;
                        m.dirty = true;
                        m.rebuild(assets);
                    }
                    let mut max_d = 0.0_f32;
                    for (a, b) in before_v.iter().zip(m.skinned_positions.iter()) {
                        max_d = max_d.max(a.distance(*b));
                    }
                    self.morph_vertex_delta = max_d;
                }
            }
            35 => {
                let h0 = scene
                    .selected_model()
                    .map(|m| m.max_world_y - m.min_world_y)
                    .unwrap_or(0.0);
                if let Some(m) = scene.selected_model_mut() {
                    m.scale.height_cm = 185.0;
                    m.dirty = true;
                    m.rebuild(assets);
                    m.snap_to_ground(assets);
                    self.height_growth_units = (m.max_world_y - m.min_world_y) - h0;
                }
            }
            40 => {
                scene.active_material_idx = 7.min(scene.materials.len() - 1);
                scene.add_box();
                self.boxes_created = scene.boxes.len();
                let before_undo = scene.boxes.len();
                let ok = scene.undo(assets);
                self.undo_restored = ok && scene.boxes.len() < before_undo;

                // Проверяем SketchTag raycast, экспорт OBJ и сохранение/загрузку сцены
                let ray_o = Vec3::new(0.0, 52.0, 120.0);
                let ray_d = Vec3::new(0.0, 0.0, -1.0);
                if let Some(m) = scene.selected_model() {
                    self.sketch_hits = m.raycast_surface_for_sketch(ray_o, ray_d, assets, true).len();
                }
                let obj_p = std::path::Path::new("shots/selftest_export.obj");
                if let Ok(tris) = scene.export_selected_obj(assets, obj_p) {
                    self.obj_exported_tris = tris;
                }
                let save_p = std::path::Path::new("shots/selftest_scene.dds");
                self.save_load_ok = scene.save_scene_to_file(save_p).is_ok()
                    && scene.load_scene_from_file(save_p, assets).is_ok();

                scene.active_material_idx = 0;
                scene.working_camera = crate::camera::CameraState::default_working();
                scene.apply_pose_preset(PosePreset::Contrapposto, assets);
            }
            50 => {
                self.hud_layout_valid = hud.left_panel_w > 150.0
                    && hud.right_panel_w > 220.0
                    && hud.main_viewport.w > 200.0
                    && hud.main_viewport.h > 150.0
                    && hud.camera_viewport.w > 140.0
                    && hud.camera_viewport.h > 80.0
                    && hud.effect_bar_h > 40.0;

                if let Some(m) = scene.selected_model() {
                    let mut vis = 0;
                    for &h in &PoseHandleId::ALL {
                        if let Some((sp, _)) = scene.working_camera.world_to_screen(
                            m.handle_world_pos(h),
                            hud.main_viewport,
                            false,
                        ) {
                            if hud.main_viewport.contains(sp) {
                                vis += 1;
                            }
                        }
                    }
                    self.hud_visible_handles = vis;
                }
            }
            55 => {
                let move_ok = self.cam_moved_dist > 10.0 && self.wrist_moved_dist > 8.0;
                let act_ok = self.morph_vertex_delta > 0.5
                    && self.height_growth_units > 6.0
                    && self.boxes_created >= 1
                    && self.undo_restored
                    && self.sketch_hits >= 1
                    && self.obj_exported_tris >= 25000
                    && self.save_load_ok;
                let hud_ok = self.hud_layout_valid && self.hud_visible_handles >= 8;

                return Some(vec![
                    TestStepResult {
                        step: "move",
                        passed: move_ok,
                        detail: format!(
                            "camera orbited/zoomed {:.1} units, IK right wrist moved {:.1} units",
                            self.cam_moved_dist, self.wrist_moved_dist
                        ),
                    },
                    TestStepResult {
                        step: "act",
                        passed: act_ok,
                        detail: format!(
                            "pose preset applied, morph delta {:.2}, height grew {:.1}, {} box, undo={}, sketch_hits={}, obj_tris={}, save_load={}",
                            self.morph_vertex_delta, self.height_growth_units, self.boxes_created, self.undo_restored, self.sketch_hits, self.obj_exported_tris, self.save_load_ok
                        ),
                    },
                    TestStepResult {
                        step: "hud",
                        passed: hud_ok,
                        detail: format!(
                            "3-column studio layout valid={}, {}/11 IK controllers projected inside main 3D viewport, camera view & effect bar rendered",
                            self.hud_layout_valid, self.hud_visible_handles
                        ),
                    },
                ]);
            }
            _ => {}
        }
        None
    }
}

/// Сохраняет результаты самотеста в JSON-файл в формате Craft Anything.
pub fn write_self_test_report(path: &Path, steps: &[TestStepResult]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut out = String::from("{\n  \"version\": 1,\n  \"steps\": [\n");
    for (i, s) in steps.iter().enumerate() {
        let escaped = s.detail.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(
            "    {{\"step\": \"{}\", \"passed\": {}, \"detail\": \"{}\"}}{}\n",
            s.step,
            if s.passed { "true" } else { "false" },
            escaped,
            if i + 1 < steps.len() { "," } else { "" }
        ));
    }
    out.push_str("  ]\n}\n");
    std::fs::write(path, out)
}
