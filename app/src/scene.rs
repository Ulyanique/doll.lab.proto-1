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
use crate::math3d::{Mat4, Quat, Vec3};
use crate::rig::{bone, DollModel, FingerPose, HandPoseState, MorphState, PoseHandleId, PosePreset, PoseState, ScaleState, VisibilityMode};

/// Активный инструмент / инспектор тега в правой панели (`DesignDoll.PropertyWindowType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTag {
    Pose,
    Position,
    Scale,
    Morphing,
    HandFoot,
    Synthesis,
    BoxTool,
    Sketch,
    Effect,
    Library,
}

impl ActiveTag {
    pub const ALL: [Self; 10] = [
        Self::Pose,
        Self::Position,
        Self::Scale,
        Self::Morphing,
        Self::HandFoot,
        Self::Synthesis,
        Self::BoxTool,
        Self::Sketch,
        Self::Effect,
        Self::Library,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Pose => "Поза",
            Self::Position => "Позиция",
            Self::Scale => "Масштаб",
            Self::Morphing => "Морфинг",
            Self::HandFoot => "Кисти/Стопы",
            Self::Synthesis => "Синтез",
            Self::BoxTool => "Пропы",
            Self::Sketch => "Рисование",
            Self::Effect => "Шейдер",
            Self::Library => "Библиотека",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Pose => "Pose",
            Self::Position => "Position",
            Self::Scale => "Scale",
            Self::Morphing => "Morphing",
            Self::HandFoot => "Hand/Foot",
            Self::Synthesis => "Synthesis",
            Self::BoxTool => "Props",
            Self::Sketch => "Sketch",
            Self::Effect => "Shader",
            Self::Library => "Library",
        }
    }
}

/// Привязка 3D-пропа к пространству мира или к кости выбранной модели (`ImportTool` / Bone Binding).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropAttachment {
    World,
    RightHand,
    LeftHand,
    Head,
    Chest,
}

impl PropAttachment {
    pub const ALL: [Self; 5] = [
        Self::World,
        Self::RightHand,
        Self::LeftHand,
        Self::Head,
        Self::Chest,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::World => "Мир (пол)",
            Self::RightHand => "Прав. кисть",
            Self::LeftHand => "Лев. кисть",
            Self::Head => "Голова",
            Self::Chest => "Грудь",
        }
    }

    pub fn to_code(self) -> &'static str {
        match self {
            Self::World => "world",
            Self::RightHand => "rhand",
            Self::LeftHand => "lhand",
            Self::Head => "head",
            Self::Chest => "chest",
        }
    }

    pub fn from_code(s: &str) -> Self {
        match s {
            "rhand" => Self::RightHand,
            "lhand" => Self::LeftHand,
            "head" => Self::Head,
            "chest" => Self::Chest,
            _ => Self::World,
        }
    }

    /// Возвращает мировую позицию и ориентацию кости привязки для указанной модели.
    pub fn world_basis(self, model: Option<&DollModel>) -> Option<(Vec3, Quat)> {
        let m = model?;
        let bi = match self {
            Self::World => return None,
            Self::RightHand => bone::R_WRIST,
            Self::LeftHand => bone::L_WRIST,
            Self::Head => bone::HEAD,
            Self::Chest => bone::SPINE4,
        };
        Some((m.world_bone_pos[bi], m.world_bone_rot[bi]))
    }
}

/// Тип встроенного 3D-пропа для рук (`Sword`, `Mug`, `Phone`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandheldPropPreset {
    Sword,
    Mug,
    Phone,
}

/// Импортированный внешний `.obj` или сгенерированный 3D-проп с возможностью привязки к кости модели.
#[derive(Debug, Clone)]
pub struct ImportedProp {
    pub id: u32,
    pub name: String,
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub indices: Vec<u16>,
    pub attachment: PropAttachment,
    pub local_offset: Vec3,
    pub local_rot_deg: Vec3,
    pub scale: f32,
    pub color: Vec3,
    pub visible: bool,
}

impl ImportedProp {
    /// Строит мировую матрицу пропа с учётом привязки к кости модели (`attachment`).
    pub fn world_matrix(&self, model: Option<&DollModel>) -> Mat4 {
        let local_q = Quat::from_euler_yxz(
            self.local_rot_deg.y.to_radians(),
            self.local_rot_deg.x.to_radians(),
            self.local_rot_deg.z.to_radians(),
        );
        let local_m = Mat4::from_rotation_translation(local_q, self.local_offset)
            * Mat4::from_scale(Vec3::splat(self.scale.max(0.05)));
        if let Some((bp, br)) = self.attachment.world_basis(model) {
            Mat4::from_rotation_translation(br, bp) * local_m
        } else {
            local_m
        }
    }
}

/// Категория пользовательской библиотеки (`Позы`, `Тела`, `Кисти`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryKind {
    Pose,
    Body,
    Hand,
}

impl LibraryKind {
    pub const ALL: [Self; 3] = [Self::Pose, Self::Body, Self::Hand];

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Pose => "Позы",
            Self::Body => "Тела",
            Self::Hand => "Кисти",
        }
    }
}

/// Запись пользовательской библиотеки (поза, пропорции/морфинг тела или жест кисти).
#[derive(Debug, Clone)]
pub struct LibraryEntry {
    pub name: String,
    pub kind: LibraryKind,
    pub pose: Option<PoseState>,
    pub scale: Option<ScaleState>,
    pub morph: Option<MorphState>,
    pub hand: Option<HandPoseState>,
}

/// Пресет вспомогательного 3D-пропа (`BoxTag`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxPropPreset {
    Cube,
    Chair,
    Table,
    Wall,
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
            // Skin3.nef
            Self {
                name: "Skin 3",
                base_color: Vec3::new(0.96, 0.64, 0.38),
                light_len_color: Vec3::new(0.93, 0.25, 0.22),
                camera_len_color: Vec3::new(0.98, 0.87, 0.74),
                shadow_color: Vec3::new(0.45, 0.14, 0.10),
                rim_color: Vec3::new(0.97, 0.99, 0.99),
                rim_intensity: 0.48,
                rim_size: 0.92,
                specular_color: Vec3::ONE,
                specular_intensity: 0.55,
                specular_size: 0.96,
                edge_color: Vec3::new(0.51, 0.25, 0.04),
                edge_intensity: 0.28,
                edge_width: 0.36,
                ao_intensity: 0.75,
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
            // Metal2.nef
            Self {
                name: "Metal 2",
                base_color: Vec3::new(0.24, 0.21, 0.18),
                light_len_color: Vec3::new(0.28, 0.24, 0.20),
                camera_len_color: Vec3::new(0.22, 0.21, 0.24),
                shadow_color: Vec3::new(0.08, 0.07, 0.06),
                rim_color: Vec3::new(0.95, 0.90, 0.98),
                rim_intensity: 0.73,
                rim_size: 0.95,
                specular_color: Vec3::new(0.92, 0.89, 0.78),
                specular_intensity: 0.55,
                specular_size: 0.90,
                edge_color: Vec3::new(0.05, 0.05, 0.06),
                edge_intensity: 0.28,
                edge_width: 0.36,
                ao_intensity: 0.80,
            },
            // Metal3.nef
            Self {
                name: "Metal 3",
                base_color: Vec3::new(0.18, 0.21, 0.28),
                light_len_color: Vec3::new(0.26, 0.31, 0.42),
                camera_len_color: Vec3::new(0.30, 0.34, 0.45),
                shadow_color: Vec3::new(0.04, 0.05, 0.08),
                rim_color: Vec3::ONE,
                rim_intensity: 0.85,
                rim_size: 0.70,
                specular_color: Vec3::new(1.0, 0.97, 0.94),
                specular_intensity: 0.88,
                specular_size: 0.95,
                edge_color: Vec3::new(0.05, 0.06, 0.08),
                edge_intensity: 0.34,
                edge_width: 0.36,
                ao_intensity: 0.67,
            },
            // Metal4.nef
            Self {
                name: "Metal 4",
                base_color: Vec3::new(0.95, 0.94, 0.84),
                light_len_color: Vec3::new(0.96, 0.55, 0.55),
                camera_len_color: Vec3::new(0.25, 0.26, 0.50),
                shadow_color: Vec3::new(0.38, 0.20, 0.20),
                rim_color: Vec3::new(0.94, 0.88, 0.82),
                rim_intensity: 0.82,
                rim_size: 0.86,
                specular_color: Vec3::new(0.77, 0.97, 0.99),
                specular_intensity: 0.95,
                specular_size: 0.96,
                edge_color: Vec3::new(0.12, 0.10, 0.10),
                edge_intensity: 0.13,
                edge_width: 0.32,
                ao_intensity: 0.75,
            },
            // Plastic1.nef
            Self {
                name: "Plastic 1",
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
            // Plastic2.nef
            Self {
                name: "Plastic 2",
                base_color: Vec3::new(0.16, 0.12, 0.16),
                light_len_color: Vec3::new(0.22, 0.16, 0.22),
                camera_len_color: Vec3::new(0.15, 0.09, 0.13),
                shadow_color: Vec3::new(0.06, 0.06, 0.08),
                rim_color: Vec3::ONE,
                rim_intensity: 0.35,
                rim_size: 0.95,
                specular_color: Vec3::ONE,
                specular_intensity: 0.95,
                specular_size: 0.88,
                edge_color: Vec3::new(0.14, 0.15, 0.20),
                edge_intensity: 0.45,
                edge_width: 0.43,
                ao_intensity: 0.71,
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
    /// Привязка к миру или к кости выбранной модели (`World` по умолчанию).
    pub attachment: PropAttachment,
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
            attachment: PropAttachment::World,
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
    /// Импортированные `.obj` и ручные 3D-пропы (с привязкой к костям модели).
    pub props: Vec<ImportedProp>,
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

    /// Параметры рисования на поверхности модели (`SketchTag`).
    pub sketch_color: Vec3,
    pub sketch_eraser: bool,
    pub sketch_through: bool,
    /// Показывать боковой Mini-View (90°) при перетаскивании IK-маркера (`DrawMiniViewFlg`).
    pub show_mini_view: bool,
    /// Показывать нижнюю панель материалов `.nef` (`EffectBoxExpanderOpenFlg`).
    pub show_effect_bar: bool,
    /// Показывать сферу света в углу 3D-вьюпорта.
    pub show_light_sphere: bool,
    /// Показывать 3D-триаду осей XYZ в правом нижнем углу 3D-вьюпорта.
    pub show_axis_triad: bool,
    /// Состояние 3D-превью кисти в `HandTag` (левая/правая, углы осмотра).
    pub hand_preview_left: bool,
    pub hand_preview_yaw: f32,
    pub hand_preview_pitch: f32,
    /// Пользовательская библиотека поз, тел и кистей (`library/user_library.ddl`).
    pub library: Vec<LibraryEntry>,
    pub library_tab: LibraryKind,
    pub library_search: String,
    pub library_new_name: String,
    /// Путь для импорта внешнего `.obj` пропа.
    pub obj_import_path: String,
    /// Запрос на аппаратный рендер чистого PNG без интерфейса (выполняется в OpenGL callback).
    pub pending_export_png: Option<std::path::PathBuf>,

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

        let mut s = Self {
            models: vec![model],
            boxes: Vec::new(),
            props: Vec::new(),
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
            sketch_color: Vec3::new(0.15, 0.55, 1.0),
            sketch_eraser: false,
            sketch_through: false,
            show_mini_view: true,
            show_effect_bar: true,
            show_light_sphere: true,
            show_axis_triad: true,
            hand_preview_left: false,
            hand_preview_yaw: -25.0,
            hand_preview_pitch: 12.0,
            library: Vec::new(),
            library_tab: LibraryKind::Pose,
            library_search: String::new(),
            library_new_name: String::new(),
            obj_import_path: "exports/model.obj".to_string(),
            pending_export_png: None,
            lang_en: false,
            show_language_dialog: false,
            status_message: "Готово: ПКМ — вращение, СКМ/Пробел — панорама, ЛКМ по маркеру — поза".to_string(),
            status_timer: 6.0,
        };
        s.seed_default_library(assets);
        let _ = s.load_user_library(std::path::Path::new("library/user_library.ddl"));
        s
    }

    /// Заполняет библиотеку стартовыми художественными шаблонами (позы, типы тел, жесты кистей).
    fn seed_default_library(&mut self, assets: &StudioAssets) {
        self.library.push(LibraryEntry {
            name: "Контрапост (база)".to_string(),
            kind: LibraryKind::Pose,
            pose: Some(PoseState::from_preset(PosePreset::Contrapposto)),
            scale: None,
            morph: None,
            hand: None,
        });
        self.library.push(LibraryEntry {
            name: "Динамика боя".to_string(),
            kind: LibraryKind::Pose,
            pose: Some(PoseState::from_preset(PosePreset::Combat)),
            scale: None,
            morph: None,
            hand: None,
        });
        let mut m_ath = DollModel::new(0, "tmp", assets);
        m_ath.apply_model_synthesis(1.0, 1.0, assets);
        self.library.push(LibraryEntry {
            name: "Атлет 182 см".to_string(),
            kind: LibraryKind::Body,
            pose: None,
            scale: Some(m_ath.scale.clone()),
            morph: Some(m_ath.morph.clone()),
            hand: None,
        });
        let mut m_chibi = DollModel::new(0, "tmp", assets);
        m_chibi.apply_model_synthesis(0.0, 1.0, assets);
        self.library.push(LibraryEntry {
            name: "Аниме / Чиби 138 см".to_string(),
            kind: LibraryKind::Body,
            pose: None,
            scale: Some(m_chibi.scale.clone()),
            morph: Some(m_chibi.morph.clone()),
            hand: None,
        });
        self.library.push(LibraryEntry {
            name: "Хват меча".to_string(),
            kind: LibraryKind::Hand,
            pose: None,
            scale: None,
            morph: None,
            hand: Some(HandPoseState::from_preset(crate::rig::HandPreset::HoldSword)),
        });
        self.library.push(LibraryEntry {
            name: "Знак мира (V)".to_string(),
            kind: LibraryKind::Hand,
            pose: None,
            scale: None,
            morph: None,
            hand: Some(HandPoseState::from_preset(crate::rig::HandPreset::Peace)),
        });
    }

    /// Сохраняет текущую позу / тело / кисть выбранной модели в пользовательскую библиотеку и на диск.
    pub fn save_current_to_library(&mut self, kind: LibraryKind, raw_name: &str) {
        let Some(m) = self.selected_model() else { return; };
        let clean = raw_name.trim();
        let name = if clean.is_empty() {
            format!("{} {}", kind.label_ru(), self.library.len() + 1)
        } else {
            clean.to_string()
        };
        let entry = match kind {
            LibraryKind::Pose => LibraryEntry {
                name: name.clone(),
                kind,
                pose: Some(m.pose.clone()),
                scale: None,
                morph: None,
                hand: None,
            },
            LibraryKind::Body => LibraryEntry {
                name: name.clone(),
                kind,
                pose: None,
                scale: Some(m.scale.clone()),
                morph: Some(m.morph.clone()),
                hand: None,
            },
            LibraryKind::Hand => LibraryEntry {
                name: name.clone(),
                kind,
                pose: None,
                scale: None,
                morph: None,
                hand: Some(if self.hand_preview_left { m.pose.left_hand } else { m.pose.right_hand }),
            },
        };
        self.library.push(entry);
        let _ = self.persist_user_library(std::path::Path::new("library/user_library.ddl"));
        self.set_status(format!("Сохранено в библиотеку: {name}"));
    }

    /// Применяет элемент библиотеки к выбранной модели (с поддержкой Undo).
    pub fn apply_library_entry(&mut self, idx: usize, assets: &StudioAssets) {
        let Some(entry) = self.library.get(idx).cloned() else { return; };
        if self.selected_model().map_or(false, |m| m.locked) {
            return;
        }
        self.push_undo();
        let left_side = self.hand_preview_left;
        if let Some(m) = self.selected_model_mut() {
            match entry.kind {
                LibraryKind::Pose => {
                    if let Some(p) = entry.pose {
                        m.pose = p;
                    }
                }
                LibraryKind::Body => {
                    if let Some(sc) = entry.scale {
                        m.scale = sc;
                    }
                    if let Some(mo) = entry.morph {
                        m.morph = mo;
                    }
                }
                LibraryKind::Hand => {
                    if let Some(h) = entry.hand {
                        if left_side {
                            m.pose.left_hand = h;
                            m.pose.left_hand_curl = h.avg_curl();
                            m.pose.left_hand_spread = h.avg_spread();
                        } else {
                            m.pose.right_hand = h;
                            m.pose.right_hand_curl = h.avg_curl();
                            m.pose.right_hand_spread = h.avg_spread();
                        }
                    }
                }
            }
            m.dirty = true;
            m.rebuild(assets);
            if entry.kind == LibraryKind::Body {
                m.snap_to_ground(assets);
            }
        }
        self.set_status(format!("Применено из библиотеки: {}", entry.name));
    }

    /// Сохраняет пользовательскую библиотеку в текстовый файл `DOLL_LIB_V1`.
    pub fn persist_user_library(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let mut s = String::from("DOLL_LIB_V1\n");
        for e in &self.library {
            let safe_name = e.name.replace('\n', " ").replace('|', "/");
            match e.kind {
                LibraryKind::Hand => {
                    if let Some(h) = e.hand {
                        let vals: Vec<String> = h.fingers.iter().map(|f| format!("{:.3} {:.3}", f.curl, f.spread)).collect();
                        s.push_str(&format!("HAND|{}|{}\n", safe_name, vals.join(" ")));
                    }
                }
                LibraryKind::Body => {
                    if let (Some(sc), Some(mo)) = (&e.scale, &e.morph) {
                        let mw: Vec<String> = mo.weights.iter().map(|v| format!("{:.3}", v)).collect();
                        s.push_str(&format!(
                            "BODY|{}|{:.2} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3}|{}\n",
                            safe_name, sc.height_cm, sc.head_scale, sc.shoulder_width,
                            sc.torso_length, sc.arm_length, sc.leg_length, sc.body_thickness,
                            mw.join(" ")
                        ));
                    }
                }
                LibraryKind::Pose => {
                    if let Some(p) = &e.pose {
                        s.push_str(&format!(
                            "POSE|{}|{:.3} {:.3} {:.3} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3}\n",
                            safe_name,
                            p.pelvis_offset.x, p.pelvis_offset.y, p.pelvis_offset.z,
                            p.pelvis_rot_deg.x, p.pelvis_rot_deg.y, p.pelvis_rot_deg.z,
                            p.chest_rot_deg.x, p.chest_rot_deg.y, p.chest_rot_deg.z, p.spine_twist_deg,
                            p.head_rot_deg.x, p.head_rot_deg.y, p.head_rot_deg.z,
                            p.left_hand_ik.x, p.left_hand_ik.y, p.left_hand_ik.z,
                            p.right_hand_ik.x, p.right_hand_ik.y, p.right_hand_ik.z,
                            p.left_foot_ik.x, p.left_foot_ik.y, p.left_foot_ik.z,
                            p.right_foot_ik.x, p.right_foot_ik.y, p.right_foot_ik.z,
                        ));
                    }
                }
            }
        }
        std::fs::write(path, s).map_err(|e| e.to_string())
    }

    /// Загружает сохранённую библиотеку `DOLL_LIB_V1` с диска (если файл существует).
    pub fn load_user_library(&mut self, path: &std::path::Path) -> Result<(), String> {
        let txt = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        if !txt.starts_with("DOLL_LIB_V1") {
            return Err("invalid library header".to_string());
        }
        let mut loaded = Vec::new();
        for line in txt.lines().skip(1) {
            let cols: Vec<&str> = line.split('|').collect();
            if cols.len() < 3 { continue; }
            let nums = |s: &str| -> Vec<f32> {
                s.split_whitespace().filter_map(|t| t.parse::<f32>().ok()).collect()
            };
            match cols[0] {
                "HAND" => {
                    let v = nums(cols[2]);
                    if v.len() >= 10 {
                        let mut fingers = [FingerPose::default(); 5];
                        for i in 0..5 {
                            fingers[i] = FingerPose { curl: v[i * 2], spread: v[i * 2 + 1] };
                        }
                        loaded.push(LibraryEntry {
                            name: cols[1].to_string(),
                            kind: LibraryKind::Hand,
                            pose: None, scale: None, morph: None,
                            hand: Some(HandPoseState { fingers }),
                        });
                    }
                }
                "BODY" if cols.len() >= 4 => {
                    let sv = nums(cols[2]);
                    let mv = nums(cols[3]);
                    if sv.len() >= 7 {
                        loaded.push(LibraryEntry {
                            name: cols[1].to_string(),
                            kind: LibraryKind::Body,
                            pose: None,
                            scale: Some(ScaleState {
                                height_cm: sv[0], head_scale: sv[1], shoulder_width: sv[2],
                                torso_length: sv[3], arm_length: sv[4], leg_length: sv[5], body_thickness: sv[6],
                            }),
                            morph: Some(MorphState { weights: mv, region_filter: crate::rig::MorphRegionFilter::All }),
                            hand: None,
                        });
                    }
                }
                "POSE" => {
                    let v = nums(cols[2]);
                    if v.len() >= 25 {
                        let mut p = PoseState::from_preset(PosePreset::Standing);
                        p.pelvis_offset = Vec3::new(v[0], v[1], v[2]);
                        p.pelvis_rot_deg = Vec3::new(v[3], v[4], v[5]);
                        p.chest_rot_deg = Vec3::new(v[6], v[7], v[8]);
                        p.spine_twist_deg = v[9];
                        p.head_rot_deg = Vec3::new(v[10], v[11], v[12]);
                        p.left_hand_ik = Vec3::new(v[13], v[14], v[15]);
                        p.right_hand_ik = Vec3::new(v[16], v[17], v[18]);
                        p.left_foot_ik = Vec3::new(v[19], v[20], v[21]);
                        p.right_foot_ik = Vec3::new(v[22], v[23], v[24]);
                        loaded.push(LibraryEntry {
                            name: cols[1].to_string(),
                            kind: LibraryKind::Pose,
                            pose: Some(p), scale: None, morph: None, hand: None,
                        });
                    }
                }
                _ => {}
            }
        }
        if !loaded.is_empty() {
            self.library = loaded;
        }
        Ok(())
    }

    /// Импортирует статический Wavefront `.obj` меш как 3D-проп с авто-нормализацией масштаба.
    pub fn import_obj_prop(&mut self, path: &std::path::Path) -> Result<usize, String> {
        let txt = std::fs::read_to_string(path).map_err(|e| format!("Не удалось открыть OBJ: {e}"))?;
        let mut raw_v: Vec<Vec3> = Vec::new();
        let mut raw_f: Vec<[usize; 3]> = Vec::new();
        for line in txt.lines() {
            let line = line.trim();
            if line.starts_with("v ") {
                let p: Vec<f32> = line[2..].split_whitespace().filter_map(|t| t.parse().ok()).collect();
                if p.len() >= 3 {
                    raw_v.push(Vec3::new(p[0], p[1], p[2]));
                }
            } else if line.starts_with("f ") {
                let idxs: Vec<usize> = line[2..]
                    .split_whitespace()
                    .filter_map(|tok| tok.split('/').next()?.parse::<isize>().ok())
                    .filter_map(|v| {
                        if v > 0 { Some((v - 1) as usize) } else if v < 0 { raw_v.len().checked_sub((-v) as usize) } else { None }
                    })
                    .collect();
                for k in 1..idxs.len().saturating_sub(1) {
                    if idxs[0] < raw_v.len() && idxs[k] < raw_v.len() && idxs[k + 1] < raw_v.len() {
                        raw_f.push([idxs[0], idxs[k], idxs[k + 1]]);
                    }
                }
            }
        }
        if raw_v.is_empty() || raw_f.is_empty() {
            return Err("OBJ не содержит вершин или граней".to_string());
        }
        let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for &v in &raw_v {
            mn = Vec3::new(mn.x.min(v.x), mn.y.min(v.y), mn.z.min(v.z));
            mx = Vec3::new(mx.x.max(v.x), mx.y.max(v.y), mx.z.max(v.z));
        }
        let center = (mn + mx) * 0.5;
        let diff = mx - mn;
        let extent = diff.x.max(diff.y).max(diff.z).max(1e-3);
        let norm_scale = if extent > 120.0 || extent < 2.0 { 22.0 / extent } else { 1.0 };

        let mut positions = Vec::with_capacity(raw_f.len() * 3);
        let mut normals = Vec::with_capacity(raw_f.len() * 3);
        let mut indices = Vec::with_capacity(raw_f.len() * 3);
        let max_tris = raw_f.len().min(20_000);
        for tri in raw_f.iter().take(max_tris) {
            let a = (raw_v[tri[0]] - center) * norm_scale;
            let b = (raw_v[tri[1]] - center) * norm_scale;
            let c = (raw_v[tri[2]] - center) * norm_scale;
            let n = (b - a).cross(c - a).normalize_or_zero();
            let base = positions.len() as u16;
            positions.extend_from_slice(&[a, b, c]);
            normals.extend_from_slice(&[n, n, n]);
            indices.extend_from_slice(&[base, base + 1, base + 2]);
        }
        let id = self.next_id;
        self.next_id += 1;
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("OBJ Проп")
            .to_string();
        self.props.push(ImportedProp {
            id,
            name: name.clone(),
            positions,
            normals,
            indices,
            attachment: PropAttachment::World,
            local_offset: Vec3::new(-24.0, 14.0, 0.0),
            local_rot_deg: Vec3::ZERO,
            scale: 1.0,
            color: Vec3::new(0.72, 0.76, 0.82),
            visible: true,
        });
        self.set_status(format!("Импортирован OBJ «{name}» ({max_tris} треуг.)"));
        Ok(max_tris)
    }

    /// Создаёт готовый 3D-проп для рук (`Меч`, `Кружка`, `Смартфон`) и сразу привязывает к правой кисти.
    pub fn add_handheld_prop(&mut self, preset: HandheldPropPreset) {
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut indices = Vec::new();
        let mut push_box = |c: Vec3, half: Vec3| {
            let faces: [(Vec3, [Vec3; 4]); 6] = [
                (Vec3::Z, [Vec3::new(-1.0,-1.0,1.0), Vec3::new(1.0,-1.0,1.0), Vec3::new(1.0,1.0,1.0), Vec3::new(-1.0,1.0,1.0)]),
                (-Vec3::Z, [Vec3::new(1.0,-1.0,-1.0), Vec3::new(-1.0,-1.0,-1.0), Vec3::new(-1.0,1.0,-1.0), Vec3::new(1.0,1.0,-1.0)]),
                (Vec3::X, [Vec3::new(1.0,-1.0,1.0), Vec3::new(1.0,-1.0,-1.0), Vec3::new(1.0,1.0,-1.0), Vec3::new(1.0,1.0,1.0)]),
                (-Vec3::X, [Vec3::new(-1.0,-1.0,-1.0), Vec3::new(-1.0,-1.0,1.0), Vec3::new(-1.0,1.0,1.0), Vec3::new(-1.0,1.0,-1.0)]),
                (Vec3::Y, [Vec3::new(-1.0,1.0,1.0), Vec3::new(1.0,1.0,1.0), Vec3::new(1.0,1.0,-1.0), Vec3::new(-1.0,1.0,-1.0)]),
                (-Vec3::Y, [Vec3::new(-1.0,-1.0,-1.0), Vec3::new(1.0,-1.0,-1.0), Vec3::new(1.0,-1.0,1.0), Vec3::new(-1.0,-1.0,1.0)]),
            ];
            for (n, corners) in faces {
                let b = positions.len() as u16;
                for q in corners {
                    positions.push(c + Vec3::new(q.x * half.x, q.y * half.y, q.z * half.z));
                    normals.push(n);
                }
                indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
            }
        };
        let (name, color, offset, rot) = match preset {
            HandheldPropPreset::Sword => {
                push_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.65, 3.8, 0.65));
                push_box(Vec3::new(0.0, 4.2, 0.0), Vec3::new(4.2, 0.65, 1.0));
                push_box(Vec3::new(0.0, 21.0, 0.0), Vec3::new(1.3, 16.5, 0.32));
                ("Меч", Vec3::new(0.76, 0.80, 0.86), Vec3::new(-1.2, -1.5, 1.8), Vec3::new(82.0, 0.0, 0.0))
            }
            HandheldPropPreset::Mug => {
                push_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.2, 2.8, 2.2));
                push_box(Vec3::new(2.6, 0.0, 0.0), Vec3::new(0.8, 1.5, 0.5));
                ("Кружка", Vec3::new(0.88, 0.78, 0.68), Vec3::new(-1.5, -1.8, 2.2), Vec3::new(0.0, 0.0, 0.0))
            }
            HandheldPropPreset::Phone => {
                push_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.8, 3.6, 0.25));
                ("Смартфон", Vec3::new(0.20, 0.24, 0.30), Vec3::new(-1.0, -1.2, 2.0), Vec3::new(20.0, 15.0, 0.0))
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        self.props.push(ImportedProp {
            id,
            name: name.to_string(),
            positions,
            normals,
            indices,
            attachment: PropAttachment::RightHand,
            local_offset: offset,
            local_rot_deg: rot,
            scale: 1.0,
            color,
            visible: true,
        });
        if let Some(m) = self.selected_model_mut() {
            m.pose.right_hand = HandPoseState::from_preset(crate::rig::HandPreset::HoldSword);
            m.pose.right_hand_curl = m.pose.right_hand.avg_curl();
            m.dirty = true;
        }
        self.set_status(format!("Добавлен проп «{name}» (привязан к правой кисти)"));
    }

    /// Дублирует выбранную модель со всей её позой, морфингом, масштабом и штрихами.
    pub fn duplicate_selected_model(&mut self, assets: &StudioAssets) {
        let Some(src) = self.selected_model().cloned() else { return; };
        self.push_undo();
        let id = self.next_id;
        self.next_id += 1;
        let mut copy = src;
        copy.id = id;
        copy.name = format!("{} (копия)", copy.name);
        copy.position.position.x += 28.0;
        copy.dirty = true;
        copy.rebuild(assets);
        self.models.push(copy);
        self.selected = SelectedObject::Model(self.models.len() - 1);
        self.set_status("Модель продублирована");
    }

    /// Сбрасывает сцену к чистой стартовой сцене с одной моделью (с сохранением в Undo).
    pub fn reset_scene(&mut self, assets: &StudioAssets) {
        self.push_undo();
        self.models = vec![DollModel::new(1, "Модель 1", assets)];
        self.boxes.clear();
        self.props.clear();
        self.selected = SelectedObject::Model(0);
        self.working_camera = CameraState::default_working();
        self.set_status("Создана новая сцена");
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

    /// Возвращает изменяемую ссылку на активный материал для живого редактирования (`EffectWindow`).
    pub fn active_material_mut(&mut self) -> &mut MaterialPreset {
        let idx = self.active_material_idx.min(self.materials.len() - 1);
        &mut self.materials[idx]
    }

    /// Сбрасывает параметры активного материала к заводским значениям из `.nef`.
    pub fn reset_active_material(&mut self) {
        let defaults = MaterialPreset::presets();
        let idx = self.active_material_idx.min(defaults.len() - 1);
        self.materials[idx] = defaults[idx].clone();
        self.set_status(format!("Шейдер «{}» сброшен к умолчанию", self.materials[idx].name));
    }

    /// Добавляет 3D-проп заданного типа (`Куб`, `Стул`, `Стол`, `Стена`) для быстрого построения сцены.
    pub fn add_box_preset(&mut self, preset: BoxPropPreset) {
        self.push_undo();
        let id = self.next_id;
        self.next_id += 1;
        let (name, pos, size) = match preset {
            BoxPropPreset::Cube => (
                format!("Куб {}", self.boxes.len() + 1),
                Vec3::new(-26.0, 0.0, -6.0),
                Vec3::new(18.0, 18.0, 18.0),
            ),
            BoxPropPreset::Chair => (
                format!("Стул {}", self.boxes.len() + 1),
                Vec3::new(0.0, 0.0, -4.0),
                Vec3::new(22.0, 21.0, 22.0),
            ),
            BoxPropPreset::Table => (
                format!("Стол {}", self.boxes.len() + 1),
                Vec3::new(0.0, 0.0, 22.0),
                Vec3::new(48.0, 34.0, 26.0),
            ),
            BoxPropPreset::Wall => (
                format!("Стена {}", self.boxes.len() + 1),
                Vec3::new(0.0, 0.0, -28.0),
                Vec3::new(90.0, 95.0, 5.0),
            ),
        };
        self.boxes.push(BoxObject::new(id, name.clone(), pos, size));
        self.selected = SelectedObject::Box(self.boxes.len() - 1);
        self.active_tag = ActiveTag::BoxTool;
        self.set_status(format!("Добавлен объект: {name}"));
    }

    /// Экспортирует текущую выбранную модель (с учётом позы, морфинга и масштаба) в Wavefront `.obj`.
    pub fn export_selected_obj(&mut self, assets: &StudioAssets, path: &std::path::Path) -> Result<usize, String> {
        let m = self
            .selected_model()
            .ok_or_else(|| "Нет выбранной модели для экспорта".to_string())?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
            }
        }
        use std::io::Write;
        let file = std::fs::File::create(path).map_err(|e| format!("create obj: {e}"))?;
        let mut w = std::io::BufWriter::new(file);
        writeln!(w, "# Doll Studio Wavefront OBJ Export").map_err(|e| e.to_string())?;
        writeln!(w, "o DollModel").map_err(|e| e.to_string())?;
        for p in &m.skinned_positions {
            writeln!(w, "v {:.4} {:.4} {:.4}", p.x, p.y, p.z).map_err(|e| e.to_string())?;
        }
        for n in &m.skinned_normals {
            writeln!(w, "vn {:.4} {:.4} {:.4}", n.x, n.y, n.z).map_err(|e| e.to_string())?;
        }
        let tris = assets.indices.len() / 3;
        for t in 0..tris {
            let a = assets.indices[t * 3] as usize + 1;
            let b = assets.indices[t * 3 + 1] as usize + 1;
            let c = assets.indices[t * 3 + 2] as usize + 1;
            writeln!(w, "f {a}//{a} {b}//{b} {c}//{c}").map_err(|e| e.to_string())?;
        }
        w.flush().map_err(|e| e.to_string())?;
        self.set_status(format!("Экспорт OBJ сохранён: {}", path.display()));
        Ok(tris)
    }

    /// Сохраняет полную сцену (`DOLL_SCENE_V2`: все модели, пальцы, морфы, заметки, коробки, камеры, свет) в файл.
    pub fn save_scene_to_file(&mut self, path: &std::path::Path) -> Result<(), String> {
        if self.models.is_empty() {
            return Err("Нет моделей для сохранения".to_string());
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let mut s = String::from("DOLL_SCENE_V2\n");
        s.push_str(&format!("mat {}\n", self.active_material_idx));
        s.push_str(&format!("light {} {} {}\n", self.light_dir.x, self.light_dir.y, self.light_dir.z));
        let wc = &self.working_camera;
        s.push_str(&format!("cam {} {} {} {} {} {} {}\n", wc.len, wc.angle_w, wc.angle_h, wc.eye.x, wc.eye.y, wc.eye.z, wc.fov));
        for m in &self.models {
            let safe_name = m.name.replace('\n', " ").replace('|', "/");
            let safe_grp = m.group.replace('\n', " ").replace('|', "/");
            let safe_memo = m.memo.replace('\n', "\\n").replace('|', "/");
            s.push_str(&format!("model_begin|{}|{}|{}\n", safe_name, safe_grp, safe_memo));
            s.push_str(&format!("pos {} {} {} {} {} {}\n", m.position.position.x, m.position.position.y, m.position.position.z, m.position.rotation_deg.x, m.position.rotation_deg.y, m.position.rotation_deg.z));
            s.push_str(&format!("scale {} {} {} {} {} {} {}\n", m.scale.height_cm, m.scale.head_scale, m.scale.shoulder_width, m.scale.torso_length, m.scale.arm_length, m.scale.leg_length, m.scale.body_thickness));
            let p = &m.pose;
            s.push_str(&format!("pelvis {} {} {} {} {} {}\n", p.pelvis_offset.x, p.pelvis_offset.y, p.pelvis_offset.z, p.pelvis_rot_deg.x, p.pelvis_rot_deg.y, p.pelvis_rot_deg.z));
            s.push_str(&format!("chest {} {} {} {}\n", p.chest_rot_deg.x, p.chest_rot_deg.y, p.chest_rot_deg.z, p.spine_twist_deg));
            s.push_str(&format!("head {} {} {}\n", p.head_rot_deg.x, p.head_rot_deg.y, p.head_rot_deg.z));
            s.push_str(&format!("ik_lh {} {} {} {} {} {}\n", p.left_hand_ik.x, p.left_hand_ik.y, p.left_hand_ik.z, p.left_elbow_pole.x, p.left_elbow_pole.y, p.left_elbow_pole.z));
            s.push_str(&format!("ik_rh {} {} {} {} {} {}\n", p.right_hand_ik.x, p.right_hand_ik.y, p.right_hand_ik.z, p.right_elbow_pole.x, p.right_elbow_pole.y, p.right_elbow_pole.z));
            s.push_str(&format!("ik_lf {} {} {} {} {} {}\n", p.left_foot_ik.x, p.left_foot_ik.y, p.left_foot_ik.z, p.left_knee_pole.x, p.left_knee_pole.y, p.left_knee_pole.z));
            s.push_str(&format!("ik_rf {} {} {} {} {} {}\n", p.right_foot_ik.x, p.right_foot_ik.y, p.right_foot_ik.z, p.right_knee_pole.x, p.right_knee_pole.y, p.right_knee_pole.z));
            let lh: Vec<String> = p.left_hand.fingers.iter().map(|f| format!("{:.3} {:.3}", f.curl, f.spread)).collect();
            let rh: Vec<String> = p.right_hand.fingers.iter().map(|f| format!("{:.3} {:.3}", f.curl, f.spread)).collect();
            s.push_str(&format!("hand_l {}\n", lh.join(" ")));
            s.push_str(&format!("hand_r {}\n", rh.join(" ")));
            s.push_str(&format!("foot {} {}\n", p.left_foot_pitch_deg, p.right_foot_pitch_deg));
            let mw: Vec<String> = m.morph.weights.iter().map(|v| format!("{:.4}", v)).collect();
            s.push_str(&format!("morph {}\n", mw.join(" ")));
        }
        for b in &self.boxes {
            let safe_b = b.name.replace('\n', " ").replace('|', "/");
            s.push_str(&format!(
                "box|{}|{} {} {} {} {} {} {} {}\n",
                safe_b,
                b.position.x, b.position.y, b.position.z,
                b.size.x, b.size.y, b.size.z, b.yaw_deg,
                b.attachment.to_code()
            ));
        }
        std::fs::write(path, s).map_err(|e| e.to_string())?;
        self.set_status(format!("Сцена V2 сохранена: {}", path.display()));
        Ok(())
    }

    /// Загружает сохранённую сцену (`DOLL_SCENE_V1` или `DOLL_SCENE_V2`) с поддержкой Undo.
    pub fn load_scene_from_file(&mut self, path: &std::path::Path, assets: &StudioAssets) -> Result<(), String> {
        let txt = std::fs::read_to_string(path).map_err(|e| format!("Файл не найден: {e}"))?;
        let is_v2 = txt.starts_with("DOLL_SCENE_V2");
        if !is_v2 && !txt.starts_with("DOLL_SCENE_V1") {
            return Err("Неверный формат файла сцены".to_string());
        }
        self.push_undo();
        if is_v2 {
            self.models.clear();
            self.boxes.clear();
        }
        let pf = |s: Option<&&str>| s.and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
        for line in txt.lines().skip(1) {
            if line.starts_with("model_begin|") {
                let cols: Vec<&str> = line.split('|').collect();
                let id = self.next_id;
                self.next_id += 1;
                let mut m = DollModel::new(id, cols.get(1).copied().unwrap_or("Модель"), assets);
                if let Some(g) = cols.get(2) { m.group = g.to_string(); }
                if let Some(memo) = cols.get(3) { m.memo = memo.replace("\\n", "\n"); }
                self.models.push(m);
                self.selected = SelectedObject::Model(self.models.len() - 1);
                continue;
            }
            if line.starts_with("box|") {
                let cols: Vec<&str> = line.split('|').collect();
                if cols.len() >= 3 {
                    let p: Vec<&str> = cols[2].split_whitespace().collect();
                    if p.len() >= 7 {
                        let id = self.next_id;
                        self.next_id += 1;
                        let mut b = BoxObject::new(
                            id,
                            cols[1],
                            Vec3::new(pf(p.first()), pf(p.get(1)), pf(p.get(2))),
                            Vec3::new(pf(p.get(3)).max(2.0), pf(p.get(4)).max(2.0), pf(p.get(5)).max(2.0)),
                        );
                        b.yaw_deg = pf(p.get(6));
                        if let Some(att) = p.get(7) {
                            b.attachment = PropAttachment::from_code(att);
                        }
                        self.boxes.push(b);
                    }
                }
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.is_empty() { continue; }
            match parts[0] {
                "mat" => {
                    if let Some(idx) = parts.get(1).and_then(|v| v.parse::<usize>().ok()) {
                        self.active_material_idx = idx.min(self.materials.len().saturating_sub(1));
                    }
                }
                "light" if parts.len() >= 4 => {
                    self.light_dir = Vec3::new(pf(parts.get(1)), pf(parts.get(2)), pf(parts.get(3))).normalize();
                }
                "cam" if parts.len() >= 8 => {
                    self.working_camera.len = pf(parts.get(1)).clamp(12.0, 900.0);
                    self.working_camera.angle_w = pf(parts.get(2));
                    self.working_camera.angle_h = pf(parts.get(3)).clamp(-89.0, 89.0);
                    self.working_camera.eye = Vec3::new(pf(parts.get(4)), pf(parts.get(5)), pf(parts.get(6)));
                    self.working_camera.fov = pf(parts.get(7)).clamp(5.0, 120.0);
                }
                "pos" if parts.len() >= 7 => {
                    if let Some(m) = self.models.last_mut() {
                        m.position.position = Vec3::new(pf(parts.get(1)), pf(parts.get(2)), pf(parts.get(3)));
                        m.position.rotation_deg = Vec3::new(pf(parts.get(4)), pf(parts.get(5)), pf(parts.get(6)));
                    }
                }
                "scale" if parts.len() >= 8 => {
                    if let Some(m) = self.models.last_mut() {
                        m.scale.height_cm = pf(parts.get(1)).clamp(80.0, 240.0);
                        m.scale.head_scale = pf(parts.get(2)).clamp(0.5, 2.0);
                        m.scale.shoulder_width = pf(parts.get(3)).clamp(0.5, 2.0);
                        m.scale.torso_length = pf(parts.get(4)).clamp(0.5, 2.0);
                        m.scale.arm_length = pf(parts.get(5)).clamp(0.5, 2.0);
                        m.scale.leg_length = pf(parts.get(6)).clamp(0.5, 2.0);
                        m.scale.body_thickness = pf(parts.get(7)).clamp(0.5, 2.0);
                    }
                }
                "pelvis" if parts.len() >= 7 => {
                    if let Some(m) = self.models.last_mut() {
                        m.pose.pelvis_offset = Vec3::new(pf(parts.get(1)), pf(parts.get(2)), pf(parts.get(3)));
                        m.pose.pelvis_rot_deg = Vec3::new(pf(parts.get(4)), pf(parts.get(5)), pf(parts.get(6)));
                    }
                }
                "chest" if parts.len() >= 5 => {
                    if let Some(m) = self.models.last_mut() {
                        m.pose.chest_rot_deg = Vec3::new(pf(parts.get(1)), pf(parts.get(2)), pf(parts.get(3)));
                        m.pose.spine_twist_deg = pf(parts.get(4));
                    }
                }
                "head" if parts.len() >= 4 => {
                    if let Some(m) = self.models.last_mut() {
                        m.pose.head_rot_deg = Vec3::new(pf(parts.get(1)), pf(parts.get(2)), pf(parts.get(3)));
                    }
                }
                "ik_lh" if parts.len() >= 7 => {
                    if let Some(m) = self.models.last_mut() {
                        m.pose.use_ik = true;
                        m.pose.left_hand_ik = Vec3::new(pf(parts.get(1)), pf(parts.get(2)), pf(parts.get(3)));
                        m.pose.left_elbow_pole = Vec3::new(pf(parts.get(4)), pf(parts.get(5)), pf(parts.get(6)));
                    }
                }
                "ik_rh" if parts.len() >= 7 => {
                    if let Some(m) = self.models.last_mut() {
                        m.pose.use_ik = true;
                        m.pose.right_hand_ik = Vec3::new(pf(parts.get(1)), pf(parts.get(2)), pf(parts.get(3)));
                        m.pose.right_elbow_pole = Vec3::new(pf(parts.get(4)), pf(parts.get(5)), pf(parts.get(6)));
                    }
                }
                "ik_lf" if parts.len() >= 7 => {
                    if let Some(m) = self.models.last_mut() {
                        m.pose.use_ik = true;
                        m.pose.left_foot_ik = Vec3::new(pf(parts.get(1)), pf(parts.get(2)), pf(parts.get(3)));
                        m.pose.left_knee_pole = Vec3::new(pf(parts.get(4)), pf(parts.get(5)), pf(parts.get(6)));
                    }
                }
                "ik_rf" if parts.len() >= 7 => {
                    if let Some(m) = self.models.last_mut() {
                        m.pose.use_ik = true;
                        m.pose.right_foot_ik = Vec3::new(pf(parts.get(1)), pf(parts.get(2)), pf(parts.get(3)));
                        m.pose.right_knee_pole = Vec3::new(pf(parts.get(4)), pf(parts.get(5)), pf(parts.get(6)));
                    }
                }
                "hand_l" if parts.len() >= 11 => {
                    if let Some(m) = self.models.last_mut() {
                        for i in 0..5 {
                            m.pose.left_hand.fingers[i] = FingerPose {
                                curl: pf(parts.get(1 + i * 2)),
                                spread: pf(parts.get(2 + i * 2)),
                            };
                        }
                        m.pose.left_hand_curl = m.pose.left_hand.avg_curl();
                        m.pose.left_hand_spread = m.pose.left_hand.avg_spread();
                    }
                }
                "hand_r" if parts.len() >= 11 => {
                    if let Some(m) = self.models.last_mut() {
                        for i in 0..5 {
                            m.pose.right_hand.fingers[i] = FingerPose {
                                curl: pf(parts.get(1 + i * 2)),
                                spread: pf(parts.get(2 + i * 2)),
                            };
                        }
                        m.pose.right_hand_curl = m.pose.right_hand.avg_curl();
                        m.pose.right_hand_spread = m.pose.right_hand.avg_spread();
                    }
                }
                "foot" if parts.len() >= 3 => {
                    if let Some(m) = self.models.last_mut() {
                        m.pose.left_foot_pitch_deg = pf(parts.get(1)).clamp(-65.0, 70.0);
                        m.pose.right_foot_pitch_deg = pf(parts.get(2)).clamp(-65.0, 70.0);
                    }
                }
                "morph" => {
                    if let Some(m) = self.models.last_mut() {
                        for (i, tok) in parts.iter().skip(1).enumerate() {
                            if let (Some(dst), Ok(v)) = (m.morph.weights.get_mut(i), tok.parse::<f32>()) {
                                *dst = v;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if self.models.is_empty() {
            self.models.push(DollModel::new(1, "Модель 1", assets));
        }
        self.selected = SelectedObject::Model(0);
        for m in &mut self.models {
            m.dirty = true;
            m.rebuild(assets);
        }
        self.set_status(format!("Сцена загружена: {}", path.display()));
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::{BoxPropPreset, HandheldPropPreset, LibraryKind, SceneState};
    use crate::assets::StudioAssets;
    use crate::rig::HandPreset;

    #[test]
    fn scene_v2_round_trip_and_props_work() {
        let assets = StudioAssets::load_embedded();
        let mut s = SceneState::new(&assets);
        assert_eq!(s.materials.len(), 17);
        s.models[0].memo = "Hero character".to_string();
        s.models[0].pose.left_hand = crate::rig::HandPoseState::from_preset(HandPreset::Peace);
        s.add_model(&assets);
        s.add_box_preset(BoxPropPreset::Chair);
        s.add_handheld_prop(HandheldPropPreset::Sword);
        assert_eq!(s.models.len(), 2);
        assert_eq!(s.boxes.len(), 1);
        assert_eq!(s.props.len(), 1);

        let tmp = std::env::temp_dir().join("doll_studio_test_v2.dds");
        s.save_scene_to_file(&tmp).expect("save v2");
        let mut s2 = SceneState::new(&assets);
        s2.load_scene_from_file(&tmp, &assets).expect("load v2");
        let _ = std::fs::remove_file(&tmp);

        assert_eq!(s2.models.len(), 2);
        assert_eq!(s2.boxes.len(), 1);
        assert_eq!(s2.models[0].memo, "Hero character");
        assert!((s2.models[0].pose.left_hand.fingers[1].curl - 0.02).abs() < 0.01);
        assert!((s2.models[0].pose.left_hand.fingers[3].curl - 0.96).abs() < 0.01);
        assert!((s2.models[0].pose.right_hand.fingers[1].curl - 0.82).abs() < 0.01);

        let before = s2.library.len();
        s2.save_current_to_library(LibraryKind::Hand, "TestHand");
        assert_eq!(s2.library.len(), before + 1);
    }
}
