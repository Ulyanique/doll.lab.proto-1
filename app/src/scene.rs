//! Полное состояние 3D-сцены студии: модели, коробки, камеры, материалы `.nef`, свет и Undo/Redo.
//!
//! # Архитектура сцены (соответствие `DesignDoll`)
//! - **Модели (`DollModel`)**: одна или несколько 3D-фигур со своими `PoseTag`, `PositionTag`, `ScaleTag`, `MorphingTag`.
//! - **Коробки (`BoxObject` / `BoxTag`)**: вспомогательные 3D-кубы/параллелепипеды для перспективных
//!   направляющих, интерьера и масштаба (цвета из `Interface.IniSettings`: `BoxColor`, `SelectBoxColor`).
//! - **Камеры (`CameraState`)**: рабочая 3D-камера (`working_camera`) + список сохранённых камер
//!   для окна «Вид с камеры» (`cameras`).
//! - **Эффекты и материалы (`MaterialPreset`)**: 12 точных пресетов из `Data\effect\*.nef`
//!   (`Skin1`, `Skin2`, `Skin4`, `Skin5`, `Simple`, `mat1`, `Bronze`, `Gold`, `Metal1`, `Metal3`, `Plastic1`, `Glass`).
//! - **История (Undo/Redo)**: стек снимков сцен глубиной до 30 шагов (в оригинале минимум 10).

use crate::assets::StudioAssets;
use crate::camera::CameraState;
use crate::math3d::Vec3;
use crate::rig::{DollModel, PoseHandleId, PosePreset, PoseState, VisibilityMode};

/// Активный инструмент / инспектор тега в правой панели (`DesignDoll.PropertyWindowType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTag {
    Pose,
    Position,
    Scale,
    Morphing,
    HandFoot,
    BoxTool,
}

impl ActiveTag {
    pub const ALL: [Self; 6] = [
        Self::Pose,
        Self::Position,
        Self::Scale,
        Self::Morphing,
        Self::HandFoot,
        Self::BoxTool,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Pose => "Поза",
            Self::Position => "Позиция",
            Self::Scale => "Масштаб",
            Self::Morphing => "Морфинг",
            Self::HandFoot => "Кисти/Стопы",
            Self::BoxTool => "Коробки",
        }
    }
}

/// Режим отрисовки фигур (`Interface.IniSettings.EffectMode` + SimpleMode + BoneModelMode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    /// Высокое качество (студийный шейдинг из `.nef`).
    High,
    /// Высокое качество + сетка каркаса.
    HighWire,
    /// Только каркас (Wireframe).
    Wireframe,
    /// Упрощённый деревянный манекен (`SimpleModel.xnb`).
    SimpleMannequin,
    /// Костная модель (`BoneModelMode`, цветные кости и суставы).
    BoneSkeleton,
}

impl RenderMode {
    pub const ALL: [Self; 5] = [
        Self::High,
        Self::HighWire,
        Self::Wireframe,
        Self::SimpleMannequin,
        Self::BoneSkeleton,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::High => "Шейдер",
            Self::HighWire => "Шейд+Сетка",
            Self::Wireframe => "Каркас",
            Self::SimpleMannequin => "Манекен",
            Self::BoneSkeleton => "Скелет",
        }
    }
}

/// Режим управления в PoseTag: перетаскивание IK-контроллеров или ручное вращение FK-костей.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoseEditMode {
    IkControllers,
    FkBones,
}

/// Пресет шейдинга материала, точно перенесённый из `Data\effect\*.nef` (`DesignDoll.EffectSetting`).
#[derive(Debug, Clone)]
pub struct MaterialPreset {
    pub name: &'static str,
    pub base_color: Vec3,
    pub light_len_color: Vec3,
    pub camera_len_color: Vec3,
    pub shadow_color: Vec3,
    pub rim_color: Vec3,
    pub rim_intensity: f32,
    pub rim_size: f32,
    pub specular_color: Vec3,
    pub specular_intensity: f32,
    pub specular_size: f32,
    pub edge_color: Vec3,
    pub edge_intensity: f32,
    pub edge_width: f32,
    pub ao_intensity: f32,
}

impl MaterialPreset {
    /// Возвращает 12 оригинальных пресетов DesignDoll 6.1.0.1 из `Data\effect\*.nef`.
    pub fn presets() -> Vec<Self> {
        vec![
            // По умолчанию: матовый светлый манекен mat1 / Skin4 (близко к студийному виду DesignDoll)
            Self {
                name: "Studio",
                base_color: Vec3::new(0.95, 0.94, 0.92),
                light_len_color: Vec3::new(0.88, 0.89, 0.93),
                camera_len_color: Vec3::new(0.82, 0.84, 0.88),
                shadow_color: Vec3::new(0.32, 0.35, 0.42),
                rim_color: Vec3::new(0.96, 0.98, 1.0),
                rim_intensity: 0.42,
                rim_size: 0.82,
                specular_color: Vec3::new(0.95, 0.97, 1.0),
                specular_intensity: 0.28,
                specular_size: 0.85,
                edge_color: Vec3::new(0.22, 0.24, 0.28),
                edge_intensity: 0.30,
                edge_width: 0.36,
                ao_intensity: 0.65,
            },
            // Skin1.nef
            Self {
                name: "Skin 1",
                base_color: Vec3::new(1.0, 0.95, 0.89),
                light_len_color: Vec3::new(1.0, 0.94, 0.88),
                camera_len_color: Vec3::new(0.98, 0.88, 0.83),
                shadow_color: Vec3::new(0.82, 0.60, 0.54),
                rim_color: Vec3::new(0.95, 0.72, 0.68),
                rim_intensity: 0.25,
                rim_size: 0.61,
                specular_color: Vec3::ONE,
                specular_intensity: 0.30,
                specular_size: 0.70,
                edge_color: Vec3::new(0.75, 0.48, 0.38),
                edge_intensity: 0.35,
                edge_width: 0.49,
                ao_intensity: 0.75,
            },
            // Skin2.nef
            Self {
                name: "Skin 2",
                base_color: Vec3::new(0.98, 0.92, 0.84),
                light_len_color: Vec3::new(1.0, 0.86, 0.74),
                camera_len_color: Vec3::new(0.96, 0.80, 0.71),
                shadow_color: Vec3::new(0.76, 0.42, 0.37),
                rim_color: Vec3::new(0.85, 0.45, 0.35),
                rim_intensity: 0.22,
                rim_size: 0.35,
                specular_color: Vec3::new(0.99, 0.99, 0.99),
                specular_intensity: 0.35,
                specular_size: 0.84,
                edge_color: Vec3::new(0.32, 0.16, 0.08),
                edge_intensity: 0.28,
                edge_width: 0.36,
                ao_intensity: 0.53,
            },
            // Skin4.nef
            Self {
                name: "Skin 4",
                base_color: Vec3::new(0.99, 0.92, 0.86),
                light_len_color: Vec3::new(0.99, 1.0, 0.96),
                camera_len_color: Vec3::new(0.99, 0.90, 0.87),
                shadow_color: Vec3::new(0.74, 0.56, 0.46),
                rim_color: Vec3::new(1.0, 0.98, 0.91),
                rim_intensity: 0.31,
                rim_size: 0.56,
                specular_color: Vec3::ONE,
                specular_intensity: 0.32,
                specular_size: 0.90,
                edge_color: Vec3::new(0.66, 0.47, 0.38),
                edge_intensity: 0.23,
                edge_width: 0.36,
                ao_intensity: 0.70,
            },
            // Skin5.nef
            Self {
                name: "Skin 5",
                base_color: Vec3::new(0.90, 0.73, 0.57),
                light_len_color: Vec3::new(0.98, 0.93, 0.89),
                camera_len_color: Vec3::new(0.80, 0.58, 0.53),
                shadow_color: Vec3::new(0.62, 0.40, 0.31),
                rim_color: Vec3::new(0.85, 0.55, 0.55),
                rim_intensity: 0.29,
                rim_size: 0.85,
                specular_color: Vec3::new(1.0, 0.90, 0.85),
                specular_intensity: 0.40,
                specular_size: 0.92,
                edge_color: Vec3::new(0.46, 0.26, 0.26),
                edge_intensity: 0.32,
                edge_width: 0.43,
                ao_intensity: 0.75,
            },
            // mat1.nef
            Self {
                name: "Mat 1",
                base_color: Vec3::new(1.0, 1.0, 1.0),
                light_len_color: Vec3::new(0.82, 0.85, 0.90),
                camera_len_color: Vec3::new(0.87, 0.88, 0.91),
                shadow_color: Vec3::new(0.38, 0.41, 0.48),
                rim_color: Vec3::new(0.75, 0.80, 0.95),
                rim_intensity: 0.26,
                rim_size: 0.95,
                specular_color: Vec3::new(0.91, 0.93, 0.98),
                specular_intensity: 0.33,
                specular_size: 0.95,
                edge_color: Vec3::new(0.35, 0.35, 0.35),
                edge_intensity: 0.34,
                edge_width: 0.36,
                ao_intensity: 0.71,
            },
            // Simple.nef (красно-глиняный скульпт)
            Self {
                name: "Clay",
                base_color: Vec3::new(0.88, 0.36, 0.22),
                light_len_color: Vec3::new(0.66, 0.16, 0.12),
                camera_len_color: Vec3::new(0.55, 0.22, 0.18),
                shadow_color: Vec3::new(0.24, 0.06, 0.05),
                rim_color: Vec3::new(0.93, 0.84, 0.85),
                rim_intensity: 0.65,
                rim_size: 0.77,
                specular_color: Vec3::new(0.99, 0.99, 0.99),
                specular_intensity: 0.45,
                specular_size: 0.92,
                edge_color: Vec3::new(0.10, 0.05, 0.01),
                edge_intensity: 0.28,
                edge_width: 0.36,
                ao_intensity: 0.80,
            },
            // Bronze.nef
            Self {
                name: "Bronze",
                base_color: Vec3::new(0.70, 0.47, 0.40),
                light_len_color: Vec3::new(0.42, 0.24, 0.15),
                camera_len_color: Vec3::new(0.35, 0.20, 0.12),
                shadow_color: Vec3::new(0.16, 0.09, 0.06),
                rim_color: Vec3::new(0.82, 0.56, 0.36),
                rim_intensity: 0.72,
                rim_size: 0.88,
                specular_color: Vec3::new(0.97, 0.72, 0.43),
                specular_intensity: 0.68,
                specular_size: 0.89,
                edge_color: Vec3::new(0.90, 0.75, 0.62),
                edge_intensity: 0.24,
                edge_width: 0.36,
                ao_intensity: 0.85,
            },
            // Gold.nef
            Self {
                name: "Gold",
                base_color: Vec3::new(0.98, 0.82, 0.38),
                light_len_color: Vec3::new(0.75, 0.58, 0.25),
                camera_len_color: Vec3::new(0.73, 0.48, 0.19),
                shadow_color: Vec3::new(0.28, 0.18, 0.05),
                rim_color: Vec3::new(1.0, 0.88, 0.52),
                rim_intensity: 0.78,
                rim_size: 0.90,
                specular_color: Vec3::new(1.0, 0.98, 0.88),
                specular_intensity: 0.85,
                specular_size: 0.85,
                edge_color: Vec3::new(0.25, 0.16, 0.04),
                edge_intensity: 0.18,
                edge_width: 0.42,
                ao_intensity: 0.75,
            },
            // Metal1.nef
            Self {
                name: "Metal 1",
                base_color: Vec3::new(0.38, 0.40, 0.44),
                light_len_color: Vec3::new(0.85, 0.88, 0.92),
                camera_len_color: Vec3::new(0.28, 0.31, 0.36),
                shadow_color: Vec3::new(0.10, 0.11, 0.14),
                rim_color: Vec3::ONE,
                rim_intensity: 0.65,
                rim_size: 0.92,
                specular_color: Vec3::ONE,
                specular_intensity: 0.90,
                specular_size: 0.78,
                edge_color: Vec3::new(0.08, 0.08, 0.10),
                edge_intensity: 0.20,
                edge_width: 0.41,
                ao_intensity: 0.55,
            },
            // Plastic1.nef
            Self {
                name: "Plastic",
                base_color: Vec3::new(0.92, 0.22, 0.22),
                light_len_color: Vec3::new(0.65, 0.20, 0.18),
                camera_len_color: Vec3::new(0.55, 0.22, 0.18),
                shadow_color: Vec3::new(0.28, 0.06, 0.08),
                rim_color: Vec3::new(0.73, 0.73, 1.0),
                rim_intensity: 0.28,
                rim_size: 0.92,
                specular_color: Vec3::new(0.85, 0.88, 0.96),
                specular_intensity: 0.62,
                specular_size: 0.92,
                edge_color: Vec3::new(0.35, 0.25, 0.25),
                edge_intensity: 0.30,
                edge_width: 0.36,
                ao_intensity: 0.45,
            },
            // Glass.nef
            Self {
                name: "Glass",
                base_color: Vec3::new(0.45, 0.62, 0.68),
                light_len_color: Vec3::new(0.57, 0.76, 0.72),
                camera_len_color: Vec3::new(0.38, 0.51, 0.58),
                shadow_color: Vec3::new(0.18, 0.28, 0.34),
                rim_color: Vec3::new(0.94, 0.98, 1.0),
                rim_intensity: 0.95,
                rim_size: 0.95,
                specular_color: Vec3::ONE,
                specular_intensity: 0.95,
                specular_size: 0.96,
                edge_color: Vec3::ONE,
                edge_intensity: 0.40,
                edge_width: 0.46,
                ao_intensity: 0.38,
            },
        ]
    }
}

/// Вспомогательный 3D-объект «Коробка» (`DesignDoll.BoxTagData`), служит ориентиром перспективы и реквизитом.
#[derive(Debug, Clone)]
pub struct BoxObject {
    pub id: u32,
    pub name: String,
    /// Позиция центра основания коробки на полу (`Y = 0` по умолчанию).
    pub position: Vec3,
    /// Размеры `(ширина X, высота Y, глубина Z)` в единицах сцены.
    pub size: Vec3,
    /// Поворот вокруг оси Y (градусы).
    pub yaw_deg: f32,
    pub visibility: VisibilityMode,
    pub locked: bool,
    /// Цвет коробки RGB 0..1 (по умолчанию `Interface.IniSettings.BoxColor = RGB(67, 78, 77)`).
    pub color: Vec3,
}

impl BoxObject {
    pub fn new(id: u32, name: impl Into<String>, position: Vec3, size: Vec3) -> Self {
        Self {
            id,
            name: name.into(),
            position,
            size,
            yaw_deg: 0.0,
            visibility: VisibilityMode::Visible,
            locked: false,
            color: Vec3::new(67.0 / 255.0, 78.0 / 255.0, 77.0 / 255.0),
        }
    }
}

/// Выбранный объект в дереве сцены.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectedObject {
    Model(usize),
    Box(usize),
}

/// Снимок состояния для истории Undo/Redo.
#[derive(Debug, Clone)]
struct UndoSnapshot {
    models: Vec<DollModel>,
    boxes: Vec<BoxObject>,
    selected: SelectedObject,
}

/// Центральное состояние 3D-студии Doll Studio.
pub struct SceneState {
    pub models: Vec<DollModel>,
    pub boxes: Vec<BoxObject>,
    pub selected: SelectedObject,
    pub active_tag: ActiveTag,
    pub pose_edit_mode: PoseEditMode,
    pub selected_handle: Option<PoseHandleId>,
    pub selected_fk_bone: usize,

    /// Рабочая 3D-камера центрального вьюпорта.
    pub working_camera: CameraState,
    /// Список сохранённых камер для окна «Вид с камеры».
    pub cameras: Vec<CameraState>,
    pub active_camera_idx: usize,
    pub show_camera_view: bool,

    /// Направление основного источника света (`Interface.IniSettings.MainLightDir`).
    pub light_dir: Vec3,
    /// Пресеты материалов и текущий выбранный индекс.
    pub materials: Vec<MaterialPreset>,
    pub active_material_idx: usize,
    pub render_mode: RenderMode,

    // --- Флаги отображения сцены (`Interface.IniSettings`) ---
    pub draw_ground: bool,
    pub draw_shadow: bool,
    pub draw_boxes: bool,
    pub draw_controllers: bool,
    pub draw_spine_helper: bool,
    pub draw_cog: bool,
    pub draw_eye_level: bool,
    pub white_background: bool,
    pub silhouette_mode: bool,
    pub mirror_view: bool,
    pub box_grid_snap: bool,

    /// 10 слотов быстрого сохранения поз (`SET_POSECAPTURE0..9` / `GET_POSECAPTURE0..9`).
    pub pose_slots: [Option<PoseState>; 10],

    /// Стек истории Undo / Redo.
    undo_stack: Vec<UndoSnapshot>,
    redo_stack: Vec<UndoSnapshot>,
    next_id: u32,

    /// Язык интерфейса (Русский / English, как в LanguageWindow оригинала).
    pub lang_en: bool,
    /// Открыто ли окно выбора языка (`LanguageWindow`).
    pub show_language_dialog: bool,

    /// Краткое статусное сообщение в строке состояния (например, «Поза сохранена в слот 1»).
    pub status_message: String,
    pub status_timer: f32,
}

impl SceneState {
    /// Инициализирует стартовую сцену DesignDoll: одна модель по центру, рабочая камера,
    /// 2 пресета камер (Портрет и Полный рост) и стандартный свет `MainLightDir`.
    pub fn new(assets: &StudioAssets) -> Self {
        let model = DollModel::new(1, "Модель 1", assets);

        let cam1 = CameraState::default_design_doll("Камера 1");
        let mut cam2 = CameraState::default_design_doll("Портрет");
        cam2.len = 48.0;
        cam2.angle_w = -18.0;
        cam2.angle_h = 6.0;
        cam2.eye = Vec3::new(0.0, 66.0, 0.0);
        cam2.fov = 24.0;

        Self {
            models: vec![model],
            boxes: Vec::new(),
            selected: SelectedObject::Model(0),
            active_tag: ActiveTag::Pose,
            pose_edit_mode: PoseEditMode::IkControllers,
            selected_handle: Some(PoseHandleId::RightHand),
            selected_fk_bone: crate::rig::bone::HEAD,

            working_camera: CameraState::default_working(),
            cameras: vec![cam1, cam2],
            active_camera_idx: 0,
            show_camera_view: true,

            light_dir: Vec3::new(0.5477864, 0.619898856, 0.561832249).normalize(),
            materials: MaterialPreset::presets(),
            active_material_idx: 0,
            render_mode: RenderMode::High,

            draw_ground: true,
            draw_shadow: true,
            draw_boxes: true,
            draw_controllers: true,
            draw_spine_helper: true,
            draw_cog: true,
            draw_eye_level: true,
            white_background: false,
            silhouette_mode: false,
            mirror_view: false,
            box_grid_snap: true,

            pose_slots: Default::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            next_id: 2,
            lang_en: false,
            show_language_dialog: false,
            status_message: "Готово: ПКМ — вращение, СКМ/Пробел — панорама, ЛКМ по маркеру — поза".to_string(),
            status_timer: 6.0,
        }
    }

    /// Показывает временное уведомление в нижней статусной строке.
    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = msg.into();
        self.status_timer = 4.0;
    }

    /// Возвращает ссылку на активный пресет материала.
    pub fn active_material(&self) -> &MaterialPreset {
        &self.materials[self.active_material_idx.min(self.materials.len() - 1)]
    }

    /// Возвращает ссылку на активную камеру окна «Вид с камеры».
    pub fn active_camera(&self) -> &CameraState {
        &self.cameras[self.active_camera_idx.min(self.cameras.len() - 1)]
    }

    /// Возвращает изменяемую ссылку на активную камеру окна «Вид с камеры».
    pub fn active_camera_mut(&mut self) -> &mut CameraState {
        let idx = self.active_camera_idx.min(self.cameras.len() - 1);
        &mut self.cameras[idx]
    }

    /// Возвращает индекс текущей выбранной модели (или 0, если выбрана коробка и есть модели).
    pub fn selected_model_index(&self) -> Option<usize> {
        match self.selected {
            SelectedObject::Model(i) if i < self.models.len() => Some(i),
            _ => {
                if !self.models.is_empty() {
                    Some(0)
                } else {
                    None
                }
            }
        }
    }

    /// Возвращает ссылку на выбранную модель.
    pub fn selected_model(&self) -> Option<&DollModel> {
        self.selected_model_index().and_then(|i| self.models.get(i))
    }

    /// Возвращает изменяемую ссылку на выбранную модель.
    pub fn selected_model_mut(&mut self) -> Option<&mut DollModel> {
        let idx = self.selected_model_index()?;
        self.models.get_mut(idx)
    }

    /// Записывает снимок с предыдущим значением выбранной модели.
    /// Полезно для виджетов egui, сообщающих об изменении уже после редактирования.
    pub fn push_undo_with_model_before(&mut self, model_index: usize, before: DollModel) {
        let Some(current) = self.models.get(model_index) else { return; };
        if current.pose == before.pose
            && current.position == before.position
            && current.scale == before.scale
            && current.morph == before.morph
        {
            return;
        }
        self.push_undo();
        if let Some(snapshot) = self.undo_stack.last_mut() {
            if let Some(model) = snapshot.models.get_mut(model_index) {
                *model = before;
            }
        }
    }

    /// Записывает снимок только если свойства коробки действительно изменились.
    pub fn push_undo_with_box_before(&mut self, box_index: usize, before: BoxObject) {
        let Some(current) = self.boxes.get(box_index) else { return; };
        if current.position == before.position
            && current.size == before.size
            && current.yaw_deg == before.yaw_deg
            && current.visibility == before.visibility
            && current.locked == before.locked
            && current.color == before.color
            && current.name == before.name
        {
            return;
        }
        self.push_undo();
        if let Some(snapshot) = self.undo_stack.last_mut() {
            if let Some(object) = snapshot.boxes.get_mut(box_index) {
                *object = before;
            }
        }
    }

    /// Сохраняет текущее состояние сцены в стек Undo (макс. 30 снимков) и очищает Redo.
    pub fn push_undo(&mut self) {
        if self.undo_stack.len() >= 30 {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(UndoSnapshot {
            models: self.models.clone(),
            boxes: self.boxes.clone(),
            selected: self.selected,
        });
        self.redo_stack.clear();
    }

    /// Отменяет последнее изменение (`Ctrl+Z`). Возвращает `true`, если отмена выполнена.
    pub fn undo(&mut self, assets: &StudioAssets) -> bool {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(UndoSnapshot {
                models: self.models.clone(),
                boxes: self.boxes.clone(),
                selected: self.selected,
            });
            self.models = prev.models;
            self.boxes = prev.boxes;
            self.selected = prev.selected;
            for m in &mut self.models {
                m.dirty = true;
                m.rebuild(assets);
            }
            self.set_status("Отмена (Undo)");
            true
        } else {
            false
        }
    }

    /// Повторяет отменённое изменение (`Ctrl+Y`). Возвращает `true`, если повтор выполнен.
    pub fn redo(&mut self, assets: &StudioAssets) -> bool {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(UndoSnapshot {
                models: self.models.clone(),
                boxes: self.boxes.clone(),
                selected: self.selected,
            });
            self.models = next.models;
            self.boxes = next.boxes;
            self.selected = next.selected;
            for m in &mut self.models {
                m.dirty = true;
                m.rebuild(assets);
            }
            self.set_status("Повтор (Redo)");
            true
        } else {
            false
        }
    }

    /// Количество доступных шагов Undo.
    pub fn undo_count(&self) -> usize {
        self.undo_stack.len()
    }

    /// Добавляет новую модель на сцену со смещением по X, чтобы она не накладывалась на существующую.
    pub fn add_model(&mut self, assets: &StudioAssets) {
        self.push_undo();
        let id = self.next_id;
        self.next_id += 1;
        let offset_x = (self.models.len() as f32) * 32.0;
        let mut m = DollModel::new(id, format!("Модель {}", self.models.len() + 1), assets);
        m.position.position.x = offset_x;
        m.dirty = true;
        m.rebuild(assets);
        self.models.push(m);
        self.selected = SelectedObject::Model(self.models.len() - 1);
        self.set_status(format!("Добавлена Модель {}", self.models.len()));
    }

    /// Добавляет новую 3D-коробку (`BoxTag`) рядом с манекеном.
    pub fn add_box(&mut self) {
        self.push_undo();
        let id = self.next_id;
        self.next_id += 1;
        let idx = self.boxes.len();
        let pos = Vec3::new(-28.0 - (idx as f32) * 18.0, 0.0, -8.0);
        let b = BoxObject::new(id, format!("Коробка {}", idx + 1), pos, Vec3::new(18.0, 22.0, 18.0));
        self.boxes.push(b);
        self.selected = SelectedObject::Box(self.boxes.len() - 1);
        self.active_tag = ActiveTag::BoxTool;
        self.set_status(format!("Добавлена Коробка {}", self.boxes.len()));
    }

    /// Удаляет выбранный объект (при этом последнюю оставшуюся модель удалить нельзя — как в DesignDoll).
    pub fn delete_selected(&mut self) {
        match self.selected {
            SelectedObject::Model(i) => {
                if self.models.len() <= 1 {
                    self.set_status("Нельзя удалить единственную модель");
                    return;
                }
                self.push_undo();
                self.models.remove(i);
                self.selected = SelectedObject::Model(i.saturating_sub(1));
                self.set_status("Модель удалена");
            }
            SelectedObject::Box(i) => {
                if i < self.boxes.len() {
                    self.push_undo();
                    self.boxes.remove(i);
                    self.selected = if !self.boxes.is_empty() {
                        SelectedObject::Box(i.saturating_sub(1))
                    } else {
                        SelectedObject::Model(0)
                    };
                    self.set_status("Коробка удалена");
                }
            }
        }
    }

    /// Добавляет новую камеру в список Camera View, копируя текущий 3D-вид.
    pub fn add_camera_from_3d(&mut self) {
        let mut cam = self.working_camera.clone();
        cam.name = format!("Камера {}", self.cameras.len() + 1);
        self.cameras.push(cam);
        self.active_camera_idx = self.cameras.len() - 1;
        self.set_status(format!("Создана Камера {}", self.cameras.len()));
    }

    /// Пересчитывает геометрию всех «грязных» моделей на текущем кадре.
    pub fn update_dirty_models(&mut self, assets: &StudioAssets) {
        for m in &mut self.models {
            if m.dirty {
                m.rebuild(assets);
            }
        }
    }

    /// Применяет пресет позы к выбранной модели с сохранением в Undo и привязкой к полу.
    pub fn apply_pose_preset(&mut self, preset: PosePreset, assets: &StudioAssets) {
        if self.selected_model().map_or(false, |model| model.locked) {
            return;
        }
        self.push_undo();
        self.apply_pose_preset_without_undo(preset, assets);
    }

    /// Применяет пресет без создания истории; для UI, уже сохранившего исходный снимок.
    pub fn apply_pose_preset_without_undo(&mut self, preset: PosePreset, assets: &StudioAssets) {
        if self.selected_model().map_or(false, |model| model.locked) {
            return;
        }
        if let Some(m) = self.selected_model_mut() {
            m.pose = PoseState::from_preset(preset);
            m.dirty = true;
            m.rebuild(assets);
            if preset != PosePreset::ActionJump {
                m.snap_to_ground(assets);
            }
            self.set_status(format!("Поза: {}", preset.label_ru()));
        }
    }
}
