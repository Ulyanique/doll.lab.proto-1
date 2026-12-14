//! Тёмный студийный интерфейс на `egui`, воссоздающий раскладку и инструменты DesignDoll 6.1.
//!
//! # Раскладка окна (соответствие `Data\layout\setting.lst` и `Interface.IniSettings`)
//! - **Верхняя панель**: Undo/Redo, режимы рендеринга (Шейдер / Шейд+Сетка / Каркас / Манекен / Скелет),
//!   переключатели (Силуэт, Зеркало, Пол, Тень, Белый фон, Вид с камеры) и индикатор роста (`см` и `головы`).
//! - **Левая панель (`~220 px`)**: Дерево объектов (`Модели` и `Коробки` с видимостью `В/П/Х` и блокировкой),
//!   выбор активного тега, быстрые ракурсы 3D-камеры и слоты быстрого сохранения поз `P1..P6`.
//! - **Правая панель (`~320 px`)**:
//!   - Сверху: живой 3D-вьюпорт **Вид с камеры** с направляющими и настройками (`FOV`, `Крен`, перспектива, `< > + 3D>К К>3D`).
//!   - Снизу: прокручиваемый **Инспектор свойств выбранного тега** (`Pose`, `Position`, `Scale`, `Morphing`, `Hand/Foot`, `Box`).
//! - **Нижняя панель**: 12 оригинальных пресетов материалов `.nef` с превью-сферами и статусная строка.
//! - **Центральный 3D-вьюпорт**: аппаратный OpenGL-рендер + 2D-маркеры IK-контроллеров, линия горизонта
//!   и интерактивная **Сфера света** в нижнем левом углу.

use crate::assets::StudioAssets;
use crate::camera::{CameraState, GuidesMode, PerspectiveType};
use crate::math3d::{Vec2, Vec3, ViewportRect};
use crate::renderer::{build_draw_packet, GlStudioRenderer};
use crate::rig::{bone, DollModel, MorphRegionFilter, PoseHandleId, PosePreset, VisibilityMode};
use crate::scene::{ActiveTag, BoxObject, PoseEditMode, RenderMode, SceneState, SelectedObject};
use crate::selftest::HudMetrics;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2 as EguiVec2};
use std::sync::{Arc, Mutex};

/// Состояние интерактивного перетаскивания в 3D-вьюпортах и на сфере света.
#[derive(Default)]
pub struct ViewportInteraction {
    pub dragging_handle: Option<PoseHandleId>,
    pub hovered_handle: Option<PoseHandleId>,
    pub dragging_light: bool,
    pub wasd_hold_time: f32,
    pub morph_tab: usize,
}

/// Отрисовывает всю студию в `egui::Context` и возвращает метрики раскладки для `--self-test`.
pub fn draw_studio_frame(
    ctx: &egui::Context,
    scene: &mut SceneState,
    assets: &StudioAssets,
    gl_renderer: &Arc<Mutex<Option<GlStudioRenderer>>>,
    inter: &mut ViewportInteraction,
    allow_input: bool,
    dt: f32,
) -> HudMetrics {
    let mut metrics = HudMetrics::default();

    // 1. ВЕРХНЯЯ ПАНЕЛЬ ИНСТРУМЕНТОВ
    egui::TopBottomPanel::top("top_toolbar")
        .exact_height(34.0)
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(RichText::new("DOLL STUDIO").strong().color(Color32::from_rgb(130, 155, 255)));
                ui.separator();

                if ui.button("< Назад").on_hover_text("Отменить (Ctrl+Z)").clicked() {
                    scene.undo(assets);
                }
                if ui.button("Вперёд >").on_hover_text("Повторить (Ctrl+Y / Ctrl+Shift+Z)").clicked() {
                    scene.redo(assets);
                }
                ui.separator();

                for &rm in &RenderMode::ALL {
                    let sel = scene.render_mode == rm;
                    if ui.selectable_label(sel, rm.label_ru()).clicked() {
                        scene.render_mode = rm;
                        scene.set_status(format!("Режим рендера: {}", rm.label_ru()));
                    }
                }
                ui.separator();

                ui.toggle_value(&mut scene.silhouette_mode, "Силуэт")
                    .on_hover_text("Режим силуэта (Alt+S)");
                ui.toggle_value(&mut scene.mirror_view, "Зеркало");
                ui.toggle_value(&mut scene.draw_ground, "Пол");
                ui.toggle_value(&mut scene.draw_shadow, "Тень");
                ui.toggle_value(&mut scene.white_background, if scene.lang_en { "White BG" } else { "Бел.фон" });
                ui.toggle_value(&mut scene.show_camera_view, if scene.lang_en { "Cam View" } else { "Кам.вид" });
                if ui.button(if scene.lang_en { "Language" } else { "Язык" }).clicked() {
                    scene.show_language_dialog = !scene.show_language_dialog;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(m) = scene.selected_model() {
                        ui.label(
                            RichText::new(format!(
                                "{:.0} см  |  {:.1} гол.",
                                m.scale.height_cm,
                                m.scale.heads_tall()
                            ))
                            .strong()
                            .color(Color32::from_rgb(235, 180, 45)),
                        );
                    }
                });
            });
        });

    // 2. ЛЕВАЯ ПАНЕЛЬ (Дерево объектов, Теги, Ракурсы, Слоты поз)
    let left_resp = egui::SidePanel::left("left_panel")
        .default_width(218.0)
        .min_width(195.0)
        .max_width(260.0)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.label(RichText::new("Объекты сцены").strong().color(Color32::from_rgb(180, 190, 210)));
                ui.horizontal(|ui| {
                    if ui.button("+Модель").clicked() {
                        scene.add_model(assets);
                    }
                    if ui.button("+Коробка").clicked() {
                        scene.add_box();
                    }
                    if ui.button("Удал.").clicked() {
                        scene.delete_selected();
                    }
                });
                ui.add_space(4.0);

                // Список моделей
                for i in 0..scene.models.len() {
                    let is_sel = scene.selected == SelectedObject::Model(i);
                    ui.horizontal(|ui| {
                        let name = scene.models[i].name.clone();
                        if ui.selectable_label(is_sel, name).clicked() {
                            scene.selected = SelectedObject::Model(i);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let l_lbl = if scene.models[i].locked { "З" } else { "О" };
                            if ui.small_button(l_lbl).on_hover_text("Блокировка (З=Закрыт / О=Открыт)").clicked() {
                                scene.push_undo();
                                scene.models[i].locked = !scene.models[i].locked;
                            }
                            let v_lbl = match scene.models[i].visibility {
                                VisibilityMode::Visible => "В",
                                VisibilityMode::Alpha => "П",
                                VisibilityMode::Hidden => "Х",
                            };
                            if ui.small_button(v_lbl).on_hover_text("Видимость: Вид / Полупрозр. / Скрыт").clicked() {
                                scene.push_undo();
                                scene.models[i].visibility = match scene.models[i].visibility {
                                    VisibilityMode::Visible => VisibilityMode::Alpha,
                                    VisibilityMode::Alpha => VisibilityMode::Hidden,
                                    VisibilityMode::Hidden => VisibilityMode::Visible,
                                };
                            }
                        });
                    });
                }

                // Список коробок
                for i in 0..scene.boxes.len() {
                    let is_sel = scene.selected == SelectedObject::Box(i);
                    ui.horizontal(|ui| {
                        let name = scene.boxes[i].name.clone();
                        if ui.selectable_label(is_sel, format!("[B] {name}")).clicked() {
                            scene.selected = SelectedObject::Box(i);
                            scene.active_tag = ActiveTag::BoxTool;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let v_lbl = match scene.boxes[i].visibility {
                                VisibilityMode::Visible => "В",
                                VisibilityMode::Alpha => "П",
                                VisibilityMode::Hidden => "Х",
                            };
                            if ui.small_button(v_lbl).clicked() {
                                scene.push_undo();
                                scene.boxes[i].visibility = match scene.boxes[i].visibility {
                                    VisibilityMode::Visible => VisibilityMode::Alpha,
                                    VisibilityMode::Alpha => VisibilityMode::Hidden,
                                    VisibilityMode::Hidden => VisibilityMode::Visible,
                                };
                            }
                        });
                    });
                }

                ui.separator();
                ui.label(RichText::new("Теги модели (1–6)").strong().color(Color32::from_rgb(180, 190, 210)));
                egui::Grid::new("tag_grid").num_columns(2).spacing([4.0, 4.0]).show(ui, |ui| {
                    for (idx, &tag) in ActiveTag::ALL.iter().enumerate() {
                        let sel = scene.active_tag == tag;
                        if ui.add_sized([94.0, 24.0], egui::SelectableLabel::new(sel, tag.label_ru())).clicked() {
                            scene.active_tag = tag;
                        }
                        if idx % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });

                ui.separator();
                ui.label(RichText::new("Ракурсы 3D вида").strong().color(Color32::from_rgb(180, 190, 210)));
                let views = [
                    ("Фронт", 0.0, 4.0),
                    ("Спина", 180.0, 4.0),
                    ("Слева", -90.0, 4.0),
                    ("Справа", 90.0, 4.0),
                    ("Сверху", 0.0, 82.0),
                    ("Снизу", 0.0, -78.0),
                ];
                egui::Grid::new("cam_preset_grid").num_columns(2).spacing([4.0, 4.0]).show(ui, |ui| {
                    for (idx, &(lbl, aw, ah)) in views.iter().enumerate() {
                        if ui.add_sized([94.0, 22.0], egui::Button::new(lbl)).clicked() {
                            scene.working_camera.set_preset_view(aw, ah);
                        }
                        if idx % 2 == 1 {
                            ui.end_row();
                        }
                    }
                    if ui.add_sized([94.0, 22.0], egui::Button::new("Фокус (F)")).clicked() {
                        if let Some(m) = scene.selected_model() {
                            scene.working_camera.eye = m.world_bone_pos[bone::ROOT];
                        }
                    }
                    if ui.add_sized([94.0, 22.0], egui::Button::new("Сброс вида")).clicked() {
                        scene.working_camera = CameraState::default_working();
                    }
                    ui.end_row();
                });

                ui.separator();
                ui.label(RichText::new("Слоты поз (Shift=Сохр.)").strong().color(Color32::from_rgb(180, 190, 210)));
                let shift = ui.input(|i| i.modifiers.shift);
                egui::Grid::new("pose_slots_grid").num_columns(3).spacing([4.0, 4.0]).show(ui, |ui| {
                    for s in 0..6 {
                        let has = scene.pose_slots[s].is_some();
                        let txt = if has { format!("*P{}", s + 1) } else { format!("P{}", s + 1) };
                        if ui.add_sized([60.0, 22.0], egui::SelectableLabel::new(has, txt)).clicked() {
                            if shift || !has {
                                if let Some(m) = scene.selected_model() {
                                    scene.pose_slots[s] = Some(m.pose.clone());
                                    scene.set_status(format!("Поза сохранена в слот P{}", s + 1));
                                }
                            } else if !scene.selected_model().map_or(false, |model| model.locked) {
                                if let Some(saved) = scene.pose_slots[s].clone() {
                                    scene.push_undo();
                                    if let Some(m) = scene.selected_model_mut() {
                                        m.pose = saved;
                                        m.dirty = true;
                                        m.rebuild(assets);
                                    }
                                    scene.set_status(format!("Загружена поза из слота P{}", s + 1));
                                }
                            }
                        }
                        if s % 3 == 2 {
                            ui.end_row();
                        }
                    }
                });

                ui.separator();
                ui.label(
                    RichText::new("ПКМ / Alt+ЛКМ: орбита\nСКМ / Пробел: панорама\nКолесо: зум | ПКМ+WASD: полёт\nЛКМ по маркеру: поза | Ctrl+G: пол")
                        .small()
                        .color(Color32::from_rgb(145, 150, 162)),
                );
            });
        });
    metrics.left_panel_w = left_resp.response.rect.width();

    // 3. ПРАВАЯ ПАНЕЛЬ (Вид с камеры сверху + Инспектор свойств тега снизу)
    let right_resp = egui::SidePanel::right("right_panel")
        .default_width(325.0)
        .min_width(280.0)
        .max_width(400.0)
        .show(ctx, |ui| {
            if scene.show_camera_view {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Вид с камеры: {}", scene.active_camera().name))
                            .strong()
                            .color(Color32::from_rgb(180, 190, 210)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let locked = scene.active_camera().locked;
                        if ui.selectable_label(locked, "Блок").clicked() {
                            scene.active_camera_mut().locked = !locked;
                        }
                    });
                });

                // 3D-превью окна «Вид с камеры»
                let cam_h = (ui.available_height() * 0.31).clamp(130.0, 210.0);
                let (cam_rect, cam_resp) =
                    ui.allocate_exact_size(EguiVec2::new(ui.available_width(), cam_h), Sense::click_and_drag());
                metrics.camera_viewport = ViewportRect::from_egui(cam_rect);

                let cam_aspect = (cam_rect.width() / cam_rect.height().max(1.0)).max(0.05);
                let cam_pkt = Arc::new(build_draw_packet(
                    scene,
                    assets,
                    scene.active_camera(),
                    cam_aspect,
                    false,
                ));
                let gl_r = Arc::clone(gl_renderer);
                ui.painter().add(egui::PaintCallback {
                    rect: cam_rect,
                    callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                        let mut guard = gl_r.lock().unwrap();
                        let gl = painter.gl();
                        let r = guard.get_or_insert_with(|| unsafe { GlStudioRenderer::new(gl) });
                        unsafe { r.paint(gl, &cam_pkt); }
                    })),
                });

                // Композиционные направляющие и рамка
                let cam_guides = scene.active_camera().guides;
                let cam_g_op = scene.active_camera().guides_opacity;
                draw_guides_egui(ui.painter(), cam_rect, cam_guides, cam_g_op);
                ui.painter().rect_stroke(
                    cam_rect,
                    0.0,
                    Stroke::new(1.0, Color32::from_rgb(78, 82, 92)),
                    egui::StrokeKind::Inside,
                );

                // Независимое управление камерой прямо внутри окна «Вид с камеры»
                if allow_input && cam_resp.hovered() {
                    let delta = cam_resp.drag_delta();
                    if cam_resp.dragged_by(egui::PointerButton::Secondary)
                        || (ui.input(|i| i.modifiers.alt) && cam_resp.dragged_by(egui::PointerButton::Primary))
                    {
                        scene.active_camera_mut().orbit(delta.x, delta.y);
                    }
                    if cam_resp.dragged_by(egui::PointerButton::Middle) {
                        scene.active_camera_mut().pan(delta.x, delta.y);
                    }
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll.abs() > 0.1 {
                        scene.active_camera_mut().zoom(scroll * 0.025);
                    }
                }

                // Панель управления камерой
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    if ui.small_button("<").clicked() {
                        if scene.active_camera_idx == 0 {
                            scene.active_camera_idx = scene.cameras.len() - 1;
                        } else {
                            scene.active_camera_idx -= 1;
                        }
                    }
                    if ui.small_button(">").clicked() {
                        scene.active_camera_idx = (scene.active_camera_idx + 1) % scene.cameras.len();
                    }
                    if ui.small_button("+Кам").clicked() {
                        scene.add_camera_from_3d();
                    }
                    if ui.small_button("3D→Кам").on_hover_text("Копировать 3D вид в Вид с камеры (←)").clicked() {
                        let wc = scene.working_camera.clone();
                        scene.active_camera_mut().copy_view_from(&wc, false);
                    }
                    if ui.small_button("Кам→3D").on_hover_text("Копировать Вид с камеры в 3D вид (→)").clicked() {
                        let ac = scene.active_camera().clone();
                        scene.working_camera.copy_view_from(&ac, false);
                    }
                });

                ui.horizontal(|ui| {
                    let cur_g = scene.active_camera().guides;
                    for &gm in &GuidesMode::ALL {
                        if ui.selectable_label(cur_g == gm, gm.label_ru()).clicked() {
                            scene.active_camera_mut().guides = gm;
                        }
                    }
                });
                let camera_controls_enabled = !scene.active_camera().locked;
                ui.add_enabled_ui(camera_controls_enabled, |ui| {
                    ui.horizontal(|ui| {
                        let cur_p = scene.active_camera().perspective;
                        for &pt in &PerspectiveType::ALL {
                            if ui.selectable_label(cur_p == pt, pt.label_ru()).clicked() {
                                scene.active_camera_mut().perspective = pt;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        let cam = scene.active_camera_mut();
                        ui.label("FOV:");
                        ui.add(egui::Slider::new(&mut cam.fov, 5.0..=120.0).suffix("°").max_decimals(0));
                    });
                    ui.horizontal(|ui| {
                        let cam = scene.active_camera_mut();
                        ui.label("Крен:");
                        ui.add(egui::Slider::new(&mut cam.roll, -180.0..=180.0).suffix("°").max_decimals(0));
                    });
                });
                ui.separator();
            }

            // Инспектор свойств активного тега
            ui.label(
                RichText::new(format!("Свойства: {}", scene.active_tag.label_ru()))
                    .strong()
                    .color(Color32::from_rgb(130, 155, 255)),
            );
            ui.add_space(2.0);
            let selected_locked = match scene.selected {
                SelectedObject::Model(i) => scene.models.get(i).is_some_and(|m| m.locked),
                SelectedObject::Box(i) => scene.boxes.get(i).is_some_and(|b| b.locked),
            };
            if selected_locked {
                ui.label(RichText::new("Объект заблокирован").small().weak());
            }
            ui.add_enabled_ui(!selected_locked, |ui| {
                egui::ScrollArea::vertical().id_salt("inspector_scroll").show(ui, |ui| {
                    match scene.active_tag {
                        ActiveTag::Pose => draw_pose_inspector(ui, scene, assets),
                        ActiveTag::Position => draw_position_inspector(ui, scene, assets),
                        ActiveTag::Scale => draw_scale_inspector(ui, scene, assets),
                        ActiveTag::Morphing => draw_morph_inspector(ui, scene, assets, &mut inter.morph_tab),
                        ActiveTag::HandFoot => draw_hand_foot_inspector(ui, scene, assets),
                        ActiveTag::BoxTool => draw_box_inspector(ui, scene),
                    }
                });
            });
        });
    metrics.right_panel_w = right_resp.response.rect.width();

    // 4. НИЖНЯЯ ПАНЕЛЬ МАТЕРИАЛОВ И ЭФФЕКТОВ (.nef)
    let bot_resp = egui::TopBottomPanel::bottom("effect_bar")
        .exact_height(66.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for i in 0..scene.materials.len() {
                    let active = scene.active_material_idx == i;
                    let m = &scene.materials[i];
                    let (rect, resp) = ui.allocate_exact_size(EguiVec2::new(56.0, 42.0), Sense::click());
                    let bg = if active {
                        Color32::from_rgb(56, 64, 118)
                    } else if resp.hovered() {
                        Color32::from_rgb(54, 58, 66)
                    } else {
                        Color32::from_rgb(40, 42, 48)
                    };
                    let p = ui.painter();
                    p.rect_filled(rect, 3.0, bg);
                    p.rect_stroke(
                        rect,
                        3.0,
                        Stroke::new(
                            if active { 1.8 } else { 1.0 },
                            if active { Color32::from_rgb(110, 130, 255) } else { Color32::from_rgb(68, 72, 82) },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    let sc = Pos2::new(rect.center().x, rect.min.y + 14.0);
                    p.circle_filled(sc, 10.0, vec3_to_c32(m.shadow_color));
                    p.circle_filled(Pos2::new(sc.x - 2.0, sc.y - 2.0), 7.2, vec3_to_c32(m.base_color));
                    p.circle_filled(Pos2::new(sc.x - 4.2, sc.y - 4.2), 2.4, vec3_to_c32(m.specular_color));
                    p.text(
                        Pos2::new(rect.center().x, rect.max.y - 7.0),
                        egui::Align2::CENTER_CENTER,
                        m.name,
                        egui::FontId::proportional(10.0),
                        if active { Color32::WHITE } else { Color32::from_rgb(195, 200, 210) },
                    );
                    if resp.clicked() {
                        scene.active_material_idx = i;
                        scene.set_status(format!("Материал: {}", scene.materials[i].name));
                    }
                }
            });
            ui.label(RichText::new(&scene.status_message).small().color(Color32::from_rgb(165, 170, 182)));
        });
    metrics.effect_bar_h = bot_resp.response.rect.height();

    // 5. ЦЕНТРАЛЬНЫЙ ГЛАВНЫЙ 3D-ВЬЮПОРТ
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
            let vp_rect = ViewportRect::from_egui(rect);
            metrics.main_viewport = vp_rect;

            let aspect = (rect.width() / rect.height().max(1.0)).max(0.05);
            let main_pkt = Arc::new(build_draw_packet(
                scene,
                assets,
                &scene.working_camera,
                aspect,
                true,
            ));
            let gl_r = Arc::clone(gl_renderer);
            ui.painter().add(egui::PaintCallback {
                rect,
                callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                    let mut guard = gl_r.lock().unwrap();
                    let gl = painter.gl();
                    let r = guard.get_or_insert_with(|| unsafe { GlStudioRenderer::new(gl) });
                    unsafe { r.paint(gl, &main_pkt); }
                })),
            });

            // Сфера света в нижнем левом углу 3D-вьюпорта
            let light_r = 24.0_f32;
            let light_c = Pos2::new(rect.min.x + 38.0, rect.max.y - 38.0);

            // 2D-оверлеи поверх 3D-вьюпорта (линия горизонта, контроллеры позы, сфера света, бейдж)
            let painter = ui.painter_at(rect);
            if scene.draw_eye_level {
                draw_eye_level_egui(&painter, &scene.working_camera, vp_rect, scene.white_background);
            }
            if scene.draw_controllers {
                if let Some(m) = scene.selected_model() {
                    if m.visibility != VisibilityMode::Hidden {
                        draw_pose_handles_egui(
                            &painter,
                            m,
                            &scene.working_camera,
                            vp_rect,
                            scene.mirror_view,
                            scene.selected_handle,
                            inter.hovered_handle,
                            inter.dragging_handle,
                        );
                    }
                }
            }

            // Бейдж вьюпорта (верхний левый угол)
            let badge = format!(
                "3D Вид  |  FOV {:.0}°  |  {}",
                scene.working_camera.fov,
                scene.active_tag.label_ru()
            );
            let badge_rect = Rect::from_min_size(Pos2::new(rect.min.x + 8.0, rect.min.y + 8.0), EguiVec2::new(220.0, 22.0));
            painter.rect_filled(badge_rect, 3.0, Color32::from_rgba_unmultiplied(18, 20, 26, 185));
            painter.text(
                Pos2::new(badge_rect.min.x + 8.0, badge_rect.center().y),
                egui::Align2::LEFT_CENTER,
                badge,
                egui::FontId::proportional(12.0),
                Color32::from_rgb(230, 234, 242),
            );

            let mp_egui = ui.input(|i| i.pointer.hover_pos());
            let light_hov = mp_egui.map(|p| p.distance(light_c) <= light_r + 4.0).unwrap_or(false);
            draw_light_sphere_egui(&painter, light_c, light_r, scene.light_dir, light_hov || inter.dragging_light, scene.white_background);

            // Ввод в 3D-вьюпорте (сфера света, перетаскивание IK-маркеров, орбита/панорама/зум/WASD)
            if allow_input {
                handle_main_viewport_input(
                    ui,
                    &resp,
                    scene,
                    assets,
                    vp_rect,
                    light_c,
                    light_r,
                    inter,
                    dt,
                );
            }
        });

    // 6. Модальное окно выбора языка (аналог LanguageWindow из оригинала, без чужих торговых марок)
    if scene.show_language_dialog {
        let mut open = scene.show_language_dialog;
        egui::Window::new("Set Language / Выбор языка")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Выберите язык интерфейса / Select interface language:");
                ui.add_space(6.0);
                egui::ComboBox::from_label("Language")
                    .selected_text(if scene.lang_en { "English" } else { "Русский" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut scene.lang_en, false, "Русский");
                        ui.selectable_value(&mut scene.lang_en, true, "English");
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("ОК").clicked() {
                        scene.show_language_dialog = false;
                        scene.set_status(if scene.lang_en {
                            "Language set: English"
                        } else {
                            "Язык интерфейса: Русский"
                        });
                    }
                });
            });
        if !open {
            scene.show_language_dialog = false;
        }
    }

    metrics
}

#[allow(clippy::too_many_arguments)]
fn handle_main_viewport_input(
    ui: &egui::Ui,
    resp: &egui::Response,
    scene: &mut SceneState,
    assets: &StudioAssets,
    vp_rect: ViewportRect,
    light_c: Pos2,
    light_r: f32,
    inter: &mut ViewportInteraction,
    dt: f32,
) {
    let hover_pos = ui.input(|i| i.pointer.hover_pos());
    let lmb_pressed = ui.input(|i| i.pointer.primary_pressed());
    let lmb_down = ui.input(|i| i.pointer.primary_down());
    let rmb_pressed = ui.input(|i| i.pointer.secondary_pressed());
    let rmb_down = ui.input(|i| i.pointer.secondary_down());
    let alt = ui.input(|i| i.modifiers.alt);
    let space = ui.input(|i| i.key_down(egui::Key::Space));

    // 1. Сфера света
    if let Some(hp) = hover_pos {
        let on_light = hp.distance(light_c) <= light_r + 5.0;
        if on_light && lmb_pressed {
            inter.dragging_light = true;
        }
        if on_light && rmb_pressed {
            scene.light_dir.z = -scene.light_dir.z;
            scene.set_status("Источник света перенесён (фронт / контровой)");
        }
    }
    if !lmb_down {
        inter.dragging_light = false;
    }
    if inter.dragging_light {
        if let Some(hp) = hover_pos {
            let nx = ((hp.x - light_c.x) / light_r).clamp(-0.98, 0.98);
            let ny = (-(hp.y - light_c.y) / light_r).clamp(-0.98, 0.98);
            let z2 = (1.0 - nx * nx - ny * ny).max(0.02);
            let sz = if scene.light_dir.z >= 0.0 { 1.0 } else { -1.0 };
            scene.light_dir = Vec3::new(nx, ny, sz * z2.sqrt()).normalize();
        }
        return;
    }

    // 2. Поиск наведения на IK-маркер
    inter.hovered_handle = None;
    if resp.hovered()
        && scene.draw_controllers
        && !alt
        && !space
        && !rmb_down
        && !scene.selected_model().map_or(false, |model| model.locked)
    {
        if let (Some(hp), Some(m)) = (hover_pos, scene.selected_model()) {
            let mp = Vec2::new(hp.x, hp.y);
            let mut best = 15.0_f32;
            for &id in &PoseHandleId::ALL {
                if let Some((sp, _)) = scene
                    .working_camera
                    .world_to_screen(m.handle_world_pos(id), vp_rect, scene.mirror_view)
                {
                    let d = sp.distance(mp);
                    if d < best {
                        best = d;
                        inter.hovered_handle = Some(id);
                    }
                }
            }
        }
    }

    // 3. Перетаскивание IK-маркера по ЛКМ
    if lmb_pressed && !alt && !space {
        if let Some(hid) = inter.hovered_handle {
            scene.push_undo();
            scene.selected_handle = Some(hid);
            inter.dragging_handle = Some(hid);
            scene.set_status(format!("Позирование: {}", hid.label_ru()));
        }
    }
    if !lmb_down {
        inter.dragging_handle = None;
    }
    if let Some(hid) = inter.dragging_handle {
        if let (Some(hp), Some(cur_pos)) = (hover_pos, scene.selected_model().map(|m| m.handle_world_pos(hid))) {
            let mp = Vec2::new(hp.x, hp.y);
            if let Some(new_world) = scene
                .working_camera
                .drag_on_view_plane(mp, vp_rect, cur_pos, scene.mirror_view)
            {
                if let Some(m) = scene.selected_model_mut() {
                    m.drag_handle_to(hid, new_world);
                    m.rebuild(assets);
                }
            }
        }
        return;
    }

    // 4. Орбита, панорама, зум и WASD-полёт 3D-камеры
    let delta = resp.drag_delta();
    let sign = if scene.mirror_view { -1.0 } else { 1.0 };

    if resp.dragged_by(egui::PointerButton::Secondary)
        || (alt && resp.dragged_by(egui::PointerButton::Primary))
    {
        scene.working_camera.orbit(delta.x * sign, delta.y);

        // ПКМ + WASD полёт камеры
        let (right, up, forward) = scene.working_camera.basis();
        let mut mv = Vec3::ZERO;
        ui.input(|i| {
            if i.key_down(egui::Key::W) { mv += forward; }
            if i.key_down(egui::Key::S) { mv -= forward; }
            if i.key_down(egui::Key::D) { mv += right; }
            if i.key_down(egui::Key::A) { mv -= right; }
            if i.key_down(egui::Key::E) { mv += up; }
            if i.key_down(egui::Key::Q) { mv -= up; }
        });
        if mv.length_squared() > 1e-4 {
            inter.wasd_hold_time = (inter.wasd_hold_time + dt).min(3.0);
            let spd = 55.0 * (1.0 + inter.wasd_hold_time * 0.75);
            scene.working_camera.eye += mv.normalize() * (spd * dt);
        }
    } else {
        inter.wasd_hold_time = 0.0;
    }

    if resp.dragged_by(egui::PointerButton::Middle)
        || (space && resp.dragged_by(egui::PointerButton::Primary))
    {
        scene.working_camera.pan(delta.x * sign, delta.y);
    }

    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.1 {
            scene.working_camera.zoom(scroll * 0.025);
        }
    }
}

fn capture_edit_before(ui: &egui::Ui, scene: &SceneState) -> Option<(usize, Arc<DollModel>)> {
    const PENDING_ID: &str = "doll-studio-pending-undo-model";
    let key_started = ui.input(|i| {
        !i.modifiers.ctrl && !i.modifiers.alt
            && [egui::Key::ArrowLeft, egui::Key::ArrowRight, egui::Key::ArrowUp,
                egui::Key::ArrowDown, egui::Key::Enter, egui::Key::Space]
                .iter().any(|key| i.key_pressed(*key))
    });
    let pointer_pressed = ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
    let pointer_down = ui.input(|i| i.pointer.button_down(egui::PointerButton::Primary));
    let pointer_released = ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
    if !pointer_down && !pointer_released && !pointer_pressed {
        ui.data_mut(|data| data.remove_temp::<(usize, Arc<DollModel>)>(egui::Id::new(PENDING_ID)));
    }
    if pointer_pressed {
        let index = scene.selected_model_index()?;
        let model = Arc::new(scene.models.get(index)?.clone());
        ui.data_mut(|data| data.insert_temp(egui::Id::new(PENDING_ID), (index, Arc::clone(&model))));
        return Some((index, model));
    }
    if key_started {
        let index = scene.selected_model_index()?;
        return Some((index, Arc::new(scene.models.get(index)?.clone())));
    }
    ui.data(|data| data.get_temp::<(usize, Arc<DollModel>)>(egui::Id::new(PENDING_ID)))
}

fn commit_edit_before(ui: &egui::Ui, scene: &mut SceneState, before: Option<(usize, Arc<DollModel>)>) {
    const PENDING_ID: &str = "doll-studio-pending-undo-model";
    let pointer_down = ui.input(|i| i.pointer.button_down(egui::PointerButton::Primary));
    let pointer_released = ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
    if pointer_down && !pointer_released {
        return;
    }
    let pending = if pointer_released {
        ui.data_mut(|data| data.remove_temp::<(usize, Arc<DollModel>)>(egui::Id::new(PENDING_ID)))
    } else {
        None
    };
    if let Some((index, model)) = pending.or(before) {
        scene.push_undo_with_model_before(index, (*model).clone());
    }
}

fn capture_box_edit_before(ui: &egui::Ui, scene: &SceneState, index: usize) -> Option<(usize, Arc<BoxObject>)> {
    const PENDING_ID: &str = "doll-studio-pending-undo-box";
    let pressed = ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
    let key_started = ui.input(|i| {
        !i.modifiers.ctrl && !i.modifiers.alt
            && [egui::Key::ArrowLeft, egui::Key::ArrowRight, egui::Key::ArrowUp,
                egui::Key::ArrowDown, egui::Key::Enter, egui::Key::Space]
                .iter().any(|key| i.key_pressed(*key))
    });
    let down = ui.input(|i| i.pointer.button_down(egui::PointerButton::Primary));
    let released = ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
    if !down && !released && !pressed {
        ui.data_mut(|data| data.remove_temp::<(usize, Arc<BoxObject>)>(egui::Id::new(PENDING_ID)));
    }
    if pressed {
        let object = Arc::new(scene.boxes.get(index)?.clone());
        ui.data_mut(|data| data.insert_temp(egui::Id::new(PENDING_ID), (index, Arc::clone(&object))));
        return Some((index, object));
    }
    if key_started {
        return Some((index, Arc::new(scene.boxes.get(index)?.clone())));
    }
    ui.data(|data| data.get_temp::<(usize, Arc<BoxObject>)>(egui::Id::new(PENDING_ID)))
}

fn commit_box_edit_before(ui: &egui::Ui, scene: &mut SceneState, before: Option<(usize, Arc<BoxObject>)>) {
    const PENDING_ID: &str = "doll-studio-pending-undo-box";
    let down = ui.input(|i| i.pointer.button_down(egui::PointerButton::Primary));
    let released = ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
    if down && !released {
        return;
    }
    let pending = if released {
        ui.data_mut(|data| data.remove_temp::<(usize, Arc<BoxObject>)>(egui::Id::new(PENDING_ID)))
    } else {
        None
    };
    if let Some((index, object)) = pending.or(before) {
        scene.push_undo_with_box_before(index, (*object).clone());
    }
}

fn draw_pose_inspector(ui: &mut egui::Ui, scene: &mut SceneState, assets: &StudioAssets) {
    let undo_before = capture_edit_before(ui, scene);
    ui.horizontal(|ui| {
        ui.selectable_value(&mut scene.pose_edit_mode, PoseEditMode::IkControllers, "IK Маркеры");
        ui.selectable_value(&mut scene.pose_edit_mode, PoseEditMode::FkBones, "FK Кости");
    });
    ui.add_space(4.0);

    ui.label(RichText::new("Пресеты поз:").small().color(Color32::from_rgb(175, 182, 196)));
    egui::Grid::new("pose_presets").num_columns(4).spacing([3.0, 3.0]).show(ui, |ui| {
        for (i, &pr) in PosePreset::ALL.iter().enumerate() {
            if ui.add_sized([68.0, 22.0], egui::Button::new(pr.label_ru())).clicked() {
                scene.apply_pose_preset_without_undo(pr, assets);
            }
            if i % 4 == 3 {
                ui.end_row();
            }
        }
    });
    ui.add_space(4.0);

    ui.horizontal(|ui| {
        if ui.button("Зерк L→R").clicked() {
            if let Some(m) = scene.selected_model_mut() {
                m.pose.mirror_left_to_right();
                m.dirty = true;
            }
        }
        if ui.button("Зерк R→L").clicked() {
            if let Some(m) = scene.selected_model_mut() {
                m.pose.mirror_right_to_left();
                m.dirty = true;
            }
        }
        if ui.button("Обмен L↔R").clicked() {
            if let Some(m) = scene.selected_model_mut() {
                m.pose.swap_left_right();
                m.dirty = true;
            }
        }
    });
    ui.horizontal(|ui| {
        if ui.button("Лицо→Кам").clicked() {
            let cp = scene.working_camera.position();
            if let Some(m) = scene.selected_model_mut() {
                m.look_at_camera(cp);
            }
        }
        if ui.button("На пол").clicked() {
            if let Some(m) = scene.selected_model_mut() {
                m.snap_to_ground(assets);
            }
        }
        if ui.button("Сброс позы").clicked() {
            scene.apply_pose_preset_without_undo(PosePreset::Standing, assets);
        }
    });

    ui.separator();
    if let Some(m) = scene.selected_model_mut() {
        let mut d = false;
        ui.horizontal(|ui| {
            d |= ui.checkbox(&mut m.pose.shoulder_link, "Подд. плеч").changed();
            d |= ui.checkbox(&mut m.pose.auto_foot, "Авто-стопа").changed();
        });
        if d {
            m.dirty = true;
        }
    }
    ui.horizontal(|ui| {
        ui.checkbox(&mut scene.draw_controllers, "Маркеры IK");
        ui.checkbox(&mut scene.draw_cog, "Центр тяж.");
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut scene.draw_spine_helper, "Линия спины");
        ui.checkbox(&mut scene.draw_eye_level, "Горизонт");
    });

    ui.separator();
    if scene.pose_edit_mode == PoseEditMode::IkControllers {
        if let Some(m) = scene.selected_model_mut() {
            let mut d = false;
            d |= ui.add(egui::Slider::new(&mut m.pose.spine_twist_deg, -65.0..=65.0).text("Скруч. спины").suffix("°")).changed();
            d |= ui.add(egui::Slider::new(&mut m.pose.chest_rot_deg.x, -55.0..=65.0).text("Наклон груди").suffix("°")).changed();
            d |= ui.add(egui::Slider::new(&mut m.pose.chest_rot_deg.z, -45.0..=45.0).text("Бок. наклон").suffix("°")).changed();
            d |= ui.add(egui::Slider::new(&mut m.pose.head_rot_deg.y, -70.0..=70.0).text("Поворот гол.").suffix("°")).changed();
            d |= ui.add(egui::Slider::new(&mut m.pose.head_rot_deg.x, -30.0..=60.0).text("Наклон гол.").suffix("°")).changed();
            d |= ui.add(egui::Slider::new(&mut m.pose.pelvis_offset.y, -28.0..=18.0).text("Высота таза")).changed();
            if d {
                m.dirty = true;
            }
        }
    } else {
        let fk_bones: &[(usize, &str)] = &[
            (bone::HEAD, "Голова"),
            (bone::NECK, "Шея"),
            (bone::SPINE4, "Грудь"),
            (bone::SPINE2, "Талия"),
            (bone::L_SHOULDER, "Л.Плечо"),
            (bone::R_SHOULDER, "П.Плечо"),
            (bone::L_ELBOW, "Л.Локоть"),
            (bone::R_ELBOW, "П.Локоть"),
            (bone::L_HIP, "Л.Бедро"),
            (bone::R_HIP, "П.Бедро"),
            (bone::L_KNEE, "Л.Колено"),
            (bone::R_KNEE, "П.Колено"),
        ];
        egui::Grid::new("fk_bones").num_columns(3).spacing([3.0, 3.0]).show(ui, |ui| {
            for (i, &(bi, lbl)) in fk_bones.iter().enumerate() {
                if ui.selectable_label(scene.selected_fk_bone == bi, lbl).clicked() {
                    scene.selected_fk_bone = bi;
                }
                if i % 3 == 2 {
                    ui.end_row();
                }
            }
        });
        let bi = scene.selected_fk_bone;
        if let Some(m) = scene.selected_model_mut() {
            let mut d = false;
            d |= ui.add(egui::Slider::new(&mut m.pose.fk_euler_deg[bi].x, -120.0..=120.0).text("FK Ось X").suffix("°")).changed();
            d |= ui.add(egui::Slider::new(&mut m.pose.fk_euler_deg[bi].y, -120.0..=120.0).text("FK Ось Y").suffix("°")).changed();
            d |= ui.add(egui::Slider::new(&mut m.pose.fk_euler_deg[bi].z, -120.0..=120.0).text("FK Ось Z").suffix("°")).changed();
            if d {
                m.dirty = true;
            }
        }
    }
    commit_edit_before(ui, scene, undo_before);
}

fn draw_position_inspector(ui: &mut egui::Ui, scene: &mut SceneState, assets: &StudioAssets) {
    let undo_before = capture_edit_before(ui, scene);
    let Some(m) = scene.selected_model_mut() else { return; };
    let mut d = false;
    d |= ui.add(egui::Slider::new(&mut m.position.position.x, -120.0..=120.0).text("Позиция X")).changed();
    d |= ui.add(egui::Slider::new(&mut m.position.position.y, -40.0..=120.0).text("Высота Y")).changed();
    d |= ui.add(egui::Slider::new(&mut m.position.position.z, -120.0..=120.0).text("Позиция Z")).changed();
    ui.separator();
    d |= ui.add(egui::Slider::new(&mut m.position.rotation_deg.y, -180.0..=180.0).text("Поворот Y").suffix("°")).changed();
    d |= ui.add(egui::Slider::new(&mut m.position.rotation_deg.x, -90.0..=90.0).text("Наклон X").suffix("°")).changed();
    d |= ui.add(egui::Slider::new(&mut m.position.rotation_deg.z, -90.0..=90.0).text("Крен Z").suffix("°")).changed();
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.button("Повернуть -90°").clicked() { m.position.rotation_deg.y -= 90.0; d = true; }
        if ui.button("Повернуть +90°").clicked() { m.position.rotation_deg.y += 90.0; d = true; }
    });
    ui.horizontal(|ui| {
        if ui.button("На пол (Ctrl+G)").clicked() { m.snap_to_ground(assets); }
        if ui.button("Сброс позиции").clicked() {
            m.position = Default::default();
            m.dirty = true;
            m.snap_to_ground(assets);
        }
    });
    if d {
        m.dirty = true;
    }
    commit_edit_before(ui, scene, undo_before);
}

fn draw_scale_inspector(ui: &mut egui::Ui, scene: &mut SceneState, assets: &StudioAssets) {
    let undo_before = capture_edit_before(ui, scene);
    let Some(m) = scene.selected_model_mut() else { return; };
    let mut d = false;
    ui.label(
        RichText::new(format!("Пропорции: {:.1} голов (стандарт 158 см)", m.scale.heads_tall()))
            .color(Color32::from_rgb(235, 180, 45)),
    );
    d |= ui.add(egui::Slider::new(&mut m.scale.height_cm, 95.0..=215.0).text("Рост").suffix(" см")).changed();
    d |= ui.add(egui::Slider::new(&mut m.scale.head_scale, 0.65..=1.55).text("Голова")).changed();
    d |= ui.add(egui::Slider::new(&mut m.scale.shoulder_width, 0.65..=1.45).text("Плечи")).changed();
    d |= ui.add(egui::Slider::new(&mut m.scale.torso_length, 0.75..=1.35).text("Торс")).changed();
    d |= ui.add(egui::Slider::new(&mut m.scale.arm_length, 0.72..=1.35).text("Руки")).changed();
    d |= ui.add(egui::Slider::new(&mut m.scale.leg_length, 0.72..=1.35).text("Ноги")).changed();
    d |= ui.add(egui::Slider::new(&mut m.scale.body_thickness, 0.72..=1.42).text("Толщина")).changed();
    ui.label(RichText::new("Параметры масштаба применяются симметрично к обеим сторонам.").small().weak());
    ui.horizontal(|ui| {
        if ui.button("Чиби (110 см)").clicked() {
            m.scale.height_cm = 110.0;
            m.scale.head_scale = 1.45;
            m.scale.leg_length = 0.80;
            d = true;
        }
        if ui.button("Сброс масштаба").clicked() {
            m.scale = Default::default();
            d = true;
        }
    });
    if d {
        m.dirty = true;
        m.rebuild(assets);
        m.snap_to_ground(assets);
    }
    commit_edit_before(ui, scene, undo_before);
}

fn draw_morph_inspector(ui: &mut egui::Ui, scene: &mut SceneState, assets: &StudioAssets, morph_tab: &mut usize) {
    let undo_before = capture_edit_before(ui, scene);
    let Some(m) = scene.selected_model_mut() else { return; };
    let mut dirty = false;

    ui.horizontal_wrapped(|ui| {
        for &rf in &MorphRegionFilter::ALL {
            if ui.selectable_label(m.morph.region_filter == rf, rf.label_ru()).clicked() {
                m.morph.region_filter = rf;
                dirty = true;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.selectable_value(morph_tab, 0, "Тело (1–11)");
        ui.selectable_value(morph_tab, 1, "Лицо (12–18)");
        if ui.button("Сброс").clicked() {
            m.morph.reset();
            dirty = true;
        }
    });
    ui.separator();

    let range = if *morph_tab == 0 {
        0..assets.morphs.len().min(11)
    } else {
        11.min(assets.morphs.len())..assets.morphs.len()
    };

    for idx in range {
        let target = &assets.morphs[idx];
        if let Some(w) = m.morph.weights.get_mut(idx) {
            let mut pct = *w * 100.0;
            if ui.add(egui::Slider::new(&mut pct, 0.0..=120.0).text(&target.name_ru).suffix("%").max_decimals(0)).changed() {
                *w = pct * 0.01;
                dirty = true;
            }
        }
    }
    if dirty {
        m.dirty = true;
    }
    commit_edit_before(ui, scene, undo_before);
}

fn draw_hand_foot_inspector(ui: &mut egui::Ui, scene: &mut SceneState, assets: &StudioAssets) {
    let undo_before = capture_edit_before(ui, scene);
    let Some(m) = scene.selected_model_mut() else { return; };
    let mut d = false;
    ui.label(RichText::new("Кисти рук (HandTag):").strong());
    ui.label(RichText::new("Общая форма кисти; отдельные пальцы не представлены в скелете.").small().weak());
    d |= ui.add(egui::Slider::new(&mut m.pose.left_hand_curl, 0.0..=1.0).text("Лев. сжатие")).changed();
    d |= ui.add(egui::Slider::new(&mut m.pose.right_hand_curl, 0.0..=1.0).text("Прав. сжатие")).changed();
    d |= ui.add(egui::Slider::new(&mut m.pose.left_hand_spread, 0.0..=1.0).text("Лев. раскрытие")).changed();
    d |= ui.add(egui::Slider::new(&mut m.pose.right_hand_spread, 0.0..=1.0).text("Прав. раскрытие")).changed();
    ui.horizontal(|ui| {
        if ui.button("Открыта").clicked() { m.pose.left_hand_curl = 0.0; m.pose.right_hand_curl = 0.0; d = true; }
        if ui.button("Расслабл.").clicked() { m.pose.left_hand_curl = 0.25; m.pose.right_hand_curl = 0.25; d = true; }
        if ui.button("Кулак").clicked() { m.pose.left_hand_curl = 1.0; m.pose.right_hand_curl = 1.0; d = true; }
    });
    ui.separator();
    ui.label(RichText::new("Стопы (FootTag):").strong());
    d |= ui.add(egui::Slider::new(&mut m.pose.left_foot_pitch_deg, -65.0..=70.0).text("Лев. стопа").suffix("°")).changed();
    d |= ui.add(egui::Slider::new(&mut m.pose.right_foot_pitch_deg, -65.0..=70.0).text("Прав. стопа").suffix("°")).changed();
    if d {
        m.dirty = true;
        m.rebuild(assets);
    }
    commit_edit_before(ui, scene, undo_before);
}

fn draw_box_inspector(ui: &mut egui::Ui, scene: &mut SceneState) {
    ui.horizontal(|ui| {
        if ui.button("+ Новая коробка").clicked() { scene.add_box(); }
        if ui.button("Удалить").clicked() { scene.delete_selected(); }
    });
    ui.checkbox(&mut scene.box_grid_snap, "Привязка к сетке пола");
    let sel_box = match scene.selected {
        SelectedObject::Box(i) if i < scene.boxes.len() => Some(i),
        _ => if !scene.boxes.is_empty() { Some(0) } else { None },
    };
    if let Some(bi) = sel_box {
        let undo_before = capture_box_edit_before(ui, scene, bi);
        let bx = &mut scene.boxes[bi];
        ui.add(egui::Slider::new(&mut bx.position.x, -120.0..=120.0).text("Позиция X"));
        ui.add(egui::Slider::new(&mut bx.position.y, 0.0..=80.0).text("Высота Y"));
        ui.add(egui::Slider::new(&mut bx.position.z, -120.0..=120.0).text("Позиция Z"));
        ui.separator();
        ui.add(egui::Slider::new(&mut bx.size.x, 4.0..=80.0).text("Ширина W"));
        ui.add(egui::Slider::new(&mut bx.size.y, 4.0..=80.0).text("Высота H"));
        ui.add(egui::Slider::new(&mut bx.size.z, 4.0..=80.0).text("Глубина D"));
        ui.add(egui::Slider::new(&mut bx.yaw_deg, -180.0..=180.0).text("Поворот Y").suffix("°"));
        if scene.box_grid_snap {
            bx.position.x = (bx.position.x / 5.0).round() * 5.0;
            bx.position.z = (bx.position.z / 5.0).round() * 5.0;
        }
        commit_box_edit_before(ui, scene, undo_before);
    } else {
        ui.label("Нажмите «+ Новая коробка» для создания 3D-ориентира.");
    }
}

fn vec3_to_c32(v: Vec3) -> Color32 {
    Color32::from_rgb(
        (v.x.clamp(0.0, 1.0) * 255.0) as u8,
        (v.y.clamp(0.0, 1.0) * 255.0) as u8,
        (v.z.clamp(0.0, 1.0) * 255.0) as u8,
    )
}

fn draw_eye_level_egui(p: &egui::Painter, cam: &CameraState, vp: ViewportRect, white_bg: bool) {
    let pos = cam.position();
    let (_, _, fwd) = cam.basis();
    let horiz = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
    if horiz.length_squared() < 1e-4 {
        return;
    }
    if let Some((sp, _)) = cam.world_to_screen(pos + horiz * 4000.0, vp, false) {
        if sp.y >= vp.y + 4.0 && sp.y <= vp.y + vp.h - 4.0 {
            let col = if white_bg {
                Color32::from_rgba_unmultiplied(80, 130, 210, 125)
            } else {
                Color32::from_rgba_unmultiplied(125, 180, 255, 95)
            };
            let mut x = vp.x + 6.0;
            while x < vp.x + vp.w - 6.0 {
                let x2 = (x + 12.0).min(vp.x + vp.w - 6.0);
                p.line_segment([Pos2::new(x, sp.y), Pos2::new(x2, sp.y)], Stroke::new(1.0, col));
                x += 20.0;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pose_handles_egui(
    p: &egui::Painter,
    model: &crate::rig::DollModel,
    cam: &CameraState,
    vp: ViewportRect,
    mirror_x: bool,
    selected: Option<PoseHandleId>,
    hovered: Option<PoseHandleId>,
    dragging: Option<PoseHandleId>,
) {
    for &id in &PoseHandleId::ALL {
        let Some((sp, _)) = cam.world_to_screen(model.handle_world_pos(id), vp, mirror_x) else {
            continue;
        };
        if !vp.contains(sp) {
            continue;
        }
        let c = Pos2::new(sp.x, sp.y);
        let is_drag = dragging == Some(id);
        let is_hov = hovered == Some(id);
        let is_sel = selected == Some(id);

        let fill = if is_drag || is_hov {
            Color32::from_rgba_unmultiplied(255, 95, 80, 235)
        } else if is_sel {
            Color32::from_rgba_unmultiplied(80, 105, 255, 235)
        } else if id.is_pole() {
            Color32::from_rgba_unmultiplied(175, 235, 255, 200)
        } else {
            Color32::from_rgba_unmultiplied(248, 248, 252, 215)
        };
        let border = Color32::from_rgba_unmultiplied(18, 20, 26, 235);

        if id.is_pole() {
            let r = if is_drag || is_hov { 6.5 } else { 5.0 };
            let pts = vec![
                Pos2::new(c.x, c.y - r),
                Pos2::new(c.x + r, c.y),
                Pos2::new(c.x, c.y + r),
                Pos2::new(c.x - r, c.y),
            ];
            p.add(egui::Shape::convex_polygon(pts, fill, Stroke::new(1.5, border)));
        } else {
            let r = if is_drag || is_hov { 7.5 } else if is_sel { 7.0 } else { 5.8 };
            p.circle(c, r, fill, Stroke::new(1.6, border));
            p.circle_filled(c, 2.0, border);
        }
    }
}

fn draw_light_sphere_egui(p: &egui::Painter, center: Pos2, radius: f32, light_dir: Vec3, hovered: bool, white_bg: bool) {
    let border_col = if hovered {
        Color32::from_rgb(110, 140, 255)
    } else {
        Color32::from_rgb(28, 32, 40)
    };
    p.circle(center, radius, Color32::from_rgb(44, 48, 56), Stroke::new(2.0, border_col));
    let l = light_dir.normalize_or_zero();
    let is_front = l.z >= 0.0;
    let hl = Pos2::new(center.x + l.x * radius * 0.62, center.y - l.y * radius * 0.62);
    for i in (1..=6).rev() {
        let t = i as f32 / 6.0;
        let cc = Pos2::new(center.x + (hl.x - center.x) * (1.0 - t), center.y + (hl.y - center.y) * (1.0 - t));
        let r = radius * (0.18 + 0.78 * t);
        let v = if is_front { 0.30 + 0.66 * (1.0 - t) } else { 0.18 + 0.28 * (1.0 - t) };
        let b = (v * 255.0) as u8;
        p.circle_filled(cc, r, Color32::from_rgba_unmultiplied(b, b, (b as f32 * 0.96) as u8, 220));
    }
    let dot = if is_front { Color32::from_rgb(255, 235, 130) } else { Color32::from_rgb(120, 180, 255) };
    p.circle(hl, 3.2, dot, Stroke::new(1.2, Color32::BLACK));
    p.text(
        Pos2::new(center.x, center.y - radius - 10.0),
        egui::Align2::CENTER_CENTER,
        "Свет",
        egui::FontId::proportional(11.0),
        if white_bg { Color32::from_rgb(40, 44, 52) } else { Color32::from_rgb(200, 206, 218) },
    );
}

fn draw_guides_egui(p: &egui::Painter, r: Rect, mode: GuidesMode, opacity: f32) {
    let a = (opacity.clamp(0.05, 1.0) * 200.0) as u8;
    let st = Stroke::new(1.0, Color32::from_rgba_unmultiplied(235, 240, 255, a));
    match mode {
        GuidesMode::None => {}
        GuidesMode::RuleOfThirds => {
            for k in [1.0 / 3.0, 2.0 / 3.0] {
                let x = r.min.x + r.width() * k;
                let y = r.min.y + r.height() * k;
                p.line_segment([Pos2::new(x, r.min.y), Pos2::new(x, r.max.y)], st);
                p.line_segment([Pos2::new(r.min.x, y), Pos2::new(r.max.x, y)], st);
            }
        }
        GuidesMode::Cross => {
            let c = r.center();
            p.line_segment([Pos2::new(c.x, r.min.y), Pos2::new(c.x, r.max.y)], st);
            p.line_segment([Pos2::new(r.min.x, c.y), Pos2::new(r.max.x, c.y)], st);
        }
        GuidesMode::GoldenRatio => {
            for k in [0.382, 0.618] {
                let x = r.min.x + r.width() * k;
                let y = r.min.y + r.height() * k;
                p.line_segment([Pos2::new(x, r.min.y), Pos2::new(x, r.max.y)], st);
                p.line_segment([Pos2::new(r.min.x, y), Pos2::new(r.max.x, y)], st);
            }
        }
        GuidesMode::GoldenTriangles => {
            p.line_segment([Pos2::new(r.min.x, r.max.y), Pos2::new(r.max.x, r.min.y)], st);
            let dx = r.width();
            let dy = -r.height();
            let d2 = dx * dx + dy * dy;
            let t1 = (-r.height() * dy) / d2;
            let p1 = Pos2::new(r.min.x + dx * t1, r.max.y + dy * t1);
            p.line_segment([r.min, p1], st);
            let t2 = (r.width() * dx) / d2;
            let p2 = Pos2::new(r.min.x + dx * t2, r.max.y + dy * t2);
            p.line_segment([r.max, p2], st);
        }
    }
}
