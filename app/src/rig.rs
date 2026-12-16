//! Скелетная кинематика, аналитическая 2-костная IK, FK, морфинг, масштабирование и LBS-скиннинг.
//!
//! # Архитектура рига (соответствие `baseModel.xnb` и `DesignDoll.PoseTagData`)
//! Скелет состоит из **27 костей**:
//! - `0`: `root` (таз/центр), `1..5`: `spine`..`spine4` (позвоночник и грудь), `6`: `neck`, `7`: `head`, `8`: `headsite`.
//! - `9..13`: Левая рука (`Left_shoulder_root` -> `Left_shoulder` -> `Left_elbow` -> `Left_wrist` -> `Left_fingertip`, сторона `+X`).
//! - `14..18`: Правая рука (`Right_shoulder_root` -> `Right_shoulder` -> `Right_elbow` -> `Right_wrist` -> `Right_fingertip`, сторона `-X`).
//! - `19..22`: Левая нога (`Left_hipjoint` -> `Left_knee` -> `Left_foot` -> `Left_toe`, сторона `+X`).
//! - `23..26`: Правая нога (`Right_hipjoint` -> `Right_knee` -> `Right_foot` -> `Right_toe`, сторона `-X`).
//!
//! # Поток вычисления вершин (Pipeline)
//! 1. **Морфинг (`MorphingTag`)**: к базовым вершинам `assets.vertices` прибавляются разреженные дельты
//!    выбранных морф-таргетов с учётом фильтра анатомической зоны (`All / Face / Chest / Stomach / Arm / Leg`).
//! 2. **Масштабирование (`ScaleTag`)**: вычисляются коэффициенты длин и толщин костей (голова, плечи,
//!    торс, руки, ноги, общий рост в см; по умолчанию `158.0 см`).
//! 3. **Прямая и обратная кинематика (`PoseTag`)**:
//!    - При активных IK-контроллерах (кисти, стопы, локти, колени, грудь, голова, таз) выполняется:
//!      - Распределение наклона/скручивания позвоночника по `spine1..spine4`.
//!      - **Поддержка плеча (`shoulder_link`)**: при поднятии кисти вверх ключица (`shoulder_root`) мягко доворачивается.
//!      - Аналитический 2-костный IK-решатель (теорема косинусов + pole-вектор локтя/колена).
//!      - **Авто-стопа (`auto_foot`)**: выравнивание стопы параллельно полу `Y = 0` для предотвращения проваливания.
//!    - Поверх базовых поворотов накладываются ручные FK-вращения `fk_euler[27]`.
//! 4. **Linear Blend Skinning (LBS)**: трансформация всех 13 231 вершин и нормалей по 4 весам костей
//!    с последующим переводом в мировое пространство модели (`PositionTag`).
//!
//! # История багов и анти-паттернов
//! - **Анти-паттерн**: прямое перемножение матриц масштаба кости с матрицей скиннинга дочерних костей
//!   приводило к неестественному сдвигу (shear) локтей и коленей при поворотах.
//!   Решение: длины костей масштабируются через смещения суставов (`bone_trans`), а локальные толщины —
//!   в пространстве кости без передачи неортогонального сдвига вниз по иерархии.
//! - **Граничное условие**: при растяжении цели IK дальше суммы длин двух сегментов (`L1 + L2`) `acos`
//!   получает аргумент `> 1.0` и даёт `NaN`. Решение: строгое ограничение `dist ∈ [|L1 - L2| + 0.08, L1 + L2 - 0.08]`.

use crate::assets::{SkinnedAsset, StudioAssets};
use crate::math3d::{Mat4, Quat, Vec3};

/// Индексы ключевых костей скелета `baseModel.xnb` (27 костей).
pub mod bone {
    pub const ROOT: usize = 0;
    pub const SPINE: usize = 1;
    pub const SPINE1: usize = 2;
    pub const SPINE2: usize = 3;
    pub const SPINE3: usize = 4;
    pub const SPINE4: usize = 5;
    pub const NECK: usize = 6;
    pub const HEAD: usize = 7;
    pub const HEADSITE: usize = 8;

    pub const L_CLAVICLE: usize = 9;
    pub const L_SHOULDER: usize = 10;
    pub const L_ELBOW: usize = 11;
    pub const L_WRIST: usize = 12;
    pub const L_FINGERTIP: usize = 13;

    pub const R_CLAVICLE: usize = 14;
    pub const R_SHOULDER: usize = 15;
    pub const R_ELBOW: usize = 16;
    pub const R_WRIST: usize = 17;
    pub const R_FINGERTIP: usize = 18;

    pub const L_HIP: usize = 19;
    pub const L_KNEE: usize = 20;
    pub const L_FOOT: usize = 21;
    pub const L_TOE: usize = 22;

    pub const R_HIP: usize = 23;
    pub const R_KNEE: usize = 24;
    pub const R_FOOT: usize = 25;
    pub const R_TOE: usize = 26;

    pub const COUNT: usize = 27;
}

/// Интерактивный 3D-контроллер позы (`DesignDoll.ControlObject`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PoseHandleId {
    Pelvis,
    Chest,
    Head,
    LeftHand,
    RightHand,
    LeftElbow,
    RightElbow,
    LeftFoot,
    RightFoot,
    LeftKnee,
    RightKnee,
}

impl PoseHandleId {
    /// Все 11 основных контроллеров, отображаемых на фигуре в режиме PoseTag.
    pub const ALL: [Self; 11] = [
        Self::Pelvis,
        Self::Chest,
        Self::Head,
        Self::LeftHand,
        Self::RightHand,
        Self::LeftElbow,
        Self::RightElbow,
        Self::LeftFoot,
        Self::RightFoot,
        Self::LeftKnee,
        Self::RightKnee,
    ];

    /// Является ли контроллер вспомогательным (направление сгиба — AngleIK: локти и колени).
    pub fn is_pole(self) -> bool {
        matches!(
            self,
            Self::LeftElbow | Self::RightElbow | Self::LeftKnee | Self::RightKnee
        )
    }

    /// Русское отображаемое имя контроллера.
    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Pelvis => "Таз",
            Self::Chest => "Грудь",
            Self::Head => "Голова",
            Self::LeftHand => "Лев. кисть",
            Self::RightHand => "Прав. кисть",
            Self::LeftElbow => "Лев. локоть",
            Self::RightElbow => "Прав. локоть",
            Self::LeftFoot => "Лев. стопа",
            Self::RightFoot => "Прав. стопа",
            Self::LeftKnee => "Лев. колено",
            Self::RightKnee => "Прав. колено",
        }
    }
}

/// Анатомический фильтр зоны для `MorphingTag` (`DesignDoll.ModelParts+MorphParts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MorphRegionFilter {
    All,
    Face,
    Chest,
    Stomach,
    Arm,
    Leg,
}

impl MorphRegionFilter {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Face,
        Self::Chest,
        Self::Stomach,
        Self::Arm,
        Self::Leg,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::All => "Всё",
            Self::Face => "Лицо",
            Self::Chest => "Грудь",
            Self::Stomach => "Живот",
            Self::Arm => "Руки",
            Self::Leg => "Ноги",
        }
    }

    /// Проверяет, подходит ли вершина с кодом зоны `region_id` под выбранный фильтр.
    pub fn matches_vertex(self, region_id: u8) -> bool {
        match self {
            Self::All => true,
            Self::Face => region_id == 0,
            Self::Chest => region_id == 1,
            Self::Stomach => region_id == 2,
            Self::Arm => region_id == 3,
            Self::Leg => region_id == 4,
        }
    }
}

/// Встроенные пресеты поз (12 художественных поз для быстрого старта и проверки кинематики).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PosePreset {
    Standing,
    Contrapposto,
    Walking,
    Running,
    Sitting,
    ActionJump,
    Heroic,
    Combat,
    Float,
    Runway,
    Bow,
    TPose,
}

impl PosePreset {
    pub const ALL: [Self; 12] = [
        Self::Standing,
        Self::Contrapposto,
        Self::Walking,
        Self::Running,
        Self::Sitting,
        Self::ActionJump,
        Self::Heroic,
        Self::Combat,
        Self::Float,
        Self::Runway,
        Self::Bow,
        Self::TPose,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Standing => "Стоя",
            Self::Contrapposto => "Контрапост",
            Self::Walking => "Шаг",
            Self::Running => "Бег",
            Self::Sitting => "Сидя",
            Self::ActionJump => "Прыжок",
            Self::Heroic => "Герой",
            Self::Combat => "Бой",
            Self::Float => "Полёт",
            Self::Runway => "Подиум",
            Self::Bow => "Поклон",
            Self::TPose => "T-Поза",
        }
    }
}

/// Точка линии, нарисованной прямо на поверхности модели (`SketchTag`), привязанная к ближайшей кости.
/// При изменении позы точка автоматически перемещается и вращается вместе с костью.
#[derive(Debug, Clone, Copy)]
pub struct SketchPoint {
    pub bone_idx: usize,
    pub local_offset: Vec3,
}

/// Непрерывный штрих, нанесённый на поверхность 3D-модели (`SketchTag`).
#[derive(Debug, Clone)]
pub struct SketchStroke {
    pub color: Vec3,
    pub points: Vec<SketchPoint>,
}

/// Поза одного пальца в 22-костной артикулированной кисти (`HandTag`, `handModel.xnb`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FingerPose {
    /// Сгиб всех 3 фаланг пальца (`0.0` = прямой, `1.0` = плотный кулак).
    pub curl: f32,
    /// Отведение/разведение пальца в стороны (`-1.0..1.0`).
    pub spread: f32,
}

impl Default for FingerPose {
    fn default() -> Self {
        Self { curl: 0.22, spread: 0.0 }
    }
}

/// Названия 5 пальцев в порядке массива `HandPoseState::fingers`.
pub const FINGER_NAMES_RU: [&str; 5] = ["Большой", "Указат.", "Средний", "Безым.", "Мизинец"];
pub const FINGER_NAMES_EN: [&str; 5] = ["Thumb", "Index", "Middle", "Ring", "Little"];

/// Полная поза 5 пальцев для одной кисти (`HandTag`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandPoseState {
    /// `[0]=Thumb, [1]=Index, [2]=Middle, [3]=Ring, [4]=Little`.
    pub fingers: [FingerPose; 5],
}

impl Default for HandPoseState {
    fn default() -> Self {
        Self::from_preset(HandPreset::Relaxed)
    }
}

/// 10 классических пресетов жестов кисти (`HandTag`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandPreset {
    Open,
    Relaxed,
    Fist,
    Point,
    Peace,
    Pinch,
    HoldPen,
    HoldSword,
    Grab,
    Rock,
}

impl HandPreset {
    pub const ALL: [Self; 10] = [
        Self::Open,
        Self::Relaxed,
        Self::Fist,
        Self::Point,
        Self::Peace,
        Self::Pinch,
        Self::HoldPen,
        Self::HoldSword,
        Self::Grab,
        Self::Rock,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Open => "Открыта",
            Self::Relaxed => "Расслабл.",
            Self::Fist => "Кулак",
            Self::Point => "Указать",
            Self::Peace => "Мир (V)",
            Self::Pinch => "Щипок",
            Self::HoldPen => "Перо",
            Self::HoldSword => "Меч",
            Self::Grab => "Хват",
            Self::Rock => "Рок",
        }
    }
}

impl HandPoseState {
    /// Создаёт анатомический жест кисти из 10 пресетов `HandPreset`.
    pub fn from_preset(preset: HandPreset) -> Self {
        let f = |curl, spread| FingerPose { curl, spread };
        let fingers = match preset {
            HandPreset::Open => [f(0.02, 0.35), f(0.02, 0.25), f(0.02, 0.0), f(0.03, -0.22), f(0.04, -0.35)],
            HandPreset::Relaxed => [f(0.22, 0.10), f(0.18, 0.05), f(0.25, 0.0), f(0.32, -0.05), f(0.38, -0.08)],
            HandPreset::Fist => [f(0.88, -0.25), f(0.98, 0.0), f(1.00, 0.0), f(1.00, 0.0), f(1.00, 0.0)],
            HandPreset::Point => [f(0.75, -0.20), f(0.02, 0.05), f(0.95, 0.0), f(0.98, 0.0), f(0.98, 0.0)],
            HandPreset::Peace => [f(0.82, -0.22), f(0.02, 0.38), f(0.04, -0.28), f(0.96, 0.0), f(0.98, 0.0)],
            HandPreset::Pinch => [f(0.58, -0.15), f(0.62, 0.0), f(0.18, 0.05), f(0.24, -0.04), f(0.30, -0.08)],
            HandPreset::HoldPen => [f(0.50, -0.10), f(0.52, 0.04), f(0.58, 0.0), f(0.75, -0.05), f(0.82, -0.08)],
            HandPreset::HoldSword => [f(0.74, -0.18), f(0.82, 0.04), f(0.86, 0.0), f(0.88, 0.0), f(0.90, 0.0)],
            HandPreset::Grab => [f(0.45, 0.20), f(0.58, 0.15), f(0.62, 0.0), f(0.64, -0.12), f(0.66, -0.20)],
            HandPreset::Rock => [f(0.78, -0.18), f(0.03, 0.18), f(0.96, 0.0), f(0.98, 0.0), f(0.04, -0.22)],
        };
        Self { fingers }
    }

    /// Средний сгиб пальцев `0..1` (для синхронизации с упрощённой кистью основного 27-костного скелета).
    pub fn avg_curl(&self) -> f32 {
        self.fingers.iter().map(|f| f.curl).sum::<f32>() * 0.2
    }

    /// Среднее разведение пальцев `0..1`.
    pub fn avg_spread(&self) -> f32 {
        (self.fingers.iter().map(|f| f.spread.abs()).sum::<f32>() * 0.2 * 2.0).clamp(0.0, 1.0)
    }
}

/// Выполняет реальный 22-костный FK + 4-костный LBS-скиннинг модели `handModel.xnb`
/// по углам всех 5 пальцев `HandPoseState`.
///
/// # Инварианты
/// - Возвращает `positions` и нормированные `normals` длины `hand.vertices.len()` (`1 116`).
/// - Кисть центрируется около начала координат для удобного 3D-превью в `HandTag`.
/// - При `is_left == true` отражает X для визуализации левой кисти.
pub fn skin_hand_mesh(
    hand: &SkinnedAsset,
    pose: &HandPoseState,
    is_left: bool,
) -> (Vec<Vec3>, Vec<Vec3>) {
    let nb = hand.bones.len();
    let mut local_rot: Vec<Quat> = hand.bones.iter().map(|b| b.bind_rot).collect();
    let local_trans: Vec<Vec3> = hand.bones.iter().map(|b| b.bind_trans).collect();

    // Карта костей handModel.xnb:
    // Little: 2,3,4; Ring: 6,7,8; Middle: 10,11,12; Index: 14,15,16; Thumb: 18,19,20
    let chains: [(usize, [usize; 3], bool); 5] = [
        (0, [18, 19, 20], true),  // Thumb
        (1, [14, 15, 16], false), // Index
        (2, [10, 11, 12], false), // Middle
        (3, [6, 7, 8], false),    // Ring
        (4, [2, 3, 4], false),    // Little
    ];

    for (f_idx, joints, is_thumb) in chains {
        let fp = pose.fingers[f_idx];
        let curl = fp.curl.clamp(0.0, 1.15);
        let spread = fp.spread.clamp(-1.0, 1.0);
        if is_thumb {
            // Большой палец противопоставляется ладони (оси Y + X)
            let q0 = Quat::from_rotation_y((-18.0 - curl * 42.0 + spread * 25.0).to_radians())
                * Quat::from_rotation_x((curl * 32.0).to_radians());
            let q1 = Quat::from_rotation_x((curl * 48.0).to_radians());
            let q2 = Quat::from_rotation_x((curl * 55.0).to_radians());
            if joints[2] < nb {
                local_rot[joints[0]] = (local_rot[joints[0]] * q0).normalize();
                local_rot[joints[1]] = (local_rot[joints[1]] * q1).normalize();
                local_rot[joints[2]] = (local_rot[joints[2]] * q2).normalize();
            }
        } else {
            // 4 основных пальца: MCP (сгиб + разведение), PIP (основной сгиб), DIP (концевой сгиб)
            let q0 = Quat::from_rotation_y((spread * 24.0).to_radians())
                * Quat::from_rotation_x((curl * 78.0).to_radians());
            let q1 = Quat::from_rotation_x((curl * 92.0).to_radians());
            let q2 = Quat::from_rotation_x((curl * 68.0).to_radians());
            if joints[2] < nb {
                local_rot[joints[0]] = (local_rot[joints[0]] * q0).normalize();
                local_rot[joints[1]] = (local_rot[joints[1]] * q1).normalize();
                local_rot[joints[2]] = (local_rot[joints[2]] * q2).normalize();
            }
        }
    }

    let mut mrot = vec![Quat::IDENTITY; nb];
    let mut mpos = vec![Vec3::ZERO; nb];
    for i in 0..nb {
        let p = hand.bones[i].parent;
        if p < 0 {
            mrot[i] = local_rot[i];
            mpos[i] = local_trans[i];
        } else {
            let pu = p as usize;
            mrot[i] = (mrot[pu] * local_rot[i]).normalize();
            mpos[i] = mpos[pu] + mrot[pu] * local_trans[i];
        }
    }

    let mut skin_rot = vec![Quat::IDENTITY; nb];
    let mut skin_trans = vec![Vec3::ZERO; nb];
    for i in 0..nb {
        skin_rot[i] = (mrot[i] * hand.bones[i].inv_rot).normalize();
        skin_trans[i] = mpos[i] + mrot[i] * hand.bones[i].inv_trans;
    }

    // Центрируем кисть (оригинал Z ∈ [0, 8.2]) и ставим вертикально пальцами вверх для удобного осмотра
    let center = Vec3::new(0.0, -0.5, 4.1);
    let orient = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let mirror_x = if is_left { -1.0_f32 } else { 1.0_f32 };

    let mut out_pos = Vec::with_capacity(hand.vertices.len());
    let mut out_norm = Vec::with_capacity(hand.vertices.len());
    for v in &hand.vertices {
        let mut p = Vec3::ZERO;
        let mut n = Vec3::ZERO;
        let mut wsum = 0.0_f32;
        for k in 0..4 {
            let w = v.bone_weights[k];
            if w > 1e-5 {
                let bi = (v.bone_indices[k] as usize).min(nb - 1);
                p += (skin_rot[bi] * v.pos + skin_trans[bi]) * w;
                n += (skin_rot[bi] * v.normal) * w;
                wsum += w;
            }
        }
        if wsum > 1e-5 && (wsum - 1.0).abs() > 1e-3 {
            let inv = 1.0 / wsum;
            p *= inv;
            n *= inv;
        }
        let mut wp = orient * (p - center);
        let mut wn = (orient * n).normalize_or_zero();
        wp.x *= mirror_x;
        wn.x *= mirror_x;
        out_pos.push(wp);
        out_norm.push(wn);
    }
    (out_pos, out_norm)
}

/// Состояние `PoseTag`: IK-цели, наклоны корпуса/головы, флаги ассистентов и ручные FK-углы.
#[derive(Debug, Clone, PartialEq)]
pub struct PoseState {
    /// Смещение таза относительно bind-позы (в локальных координатах модели).
    pub pelvis_offset: Vec3,
    /// Наклон/поворот таза (pitch X, yaw Y, roll Z в градусах).
    pub pelvis_rot_deg: Vec3,
    /// Наклон/поворот грудной клетки относительно таза (pitch X, yaw Y, roll Z в градусах).
    pub chest_rot_deg: Vec3,
    /// Скручивание позвоночника (`SpineTwistAngle`, градусы).
    pub spine_twist_deg: f32,
    /// Поворот головы/шеи (pitch X, yaw Y, roll Z в градусах).
    pub head_rot_deg: Vec3,

    /// Мировые (локальные к модели) целевые позиции IK для кистей и стоп.
    pub left_hand_ik: Vec3,
    pub right_hand_ik: Vec3,
    pub left_foot_ik: Vec3,
    pub right_foot_ik: Vec3,

    /// Направления сгиба (pole-векторы) для локтей и коленей в локальном пространстве модели.
    pub left_elbow_pole: Vec3,
    pub right_elbow_pole: Vec3,
    pub left_knee_pole: Vec3,
    pub right_knee_pole: Vec3,

    /// Включена ли IK для рук/ног (отключается в T-Позе или чистом FK).
    pub use_ik: bool,
    /// Ассистент плеча (`Interface.IniSettings.ShoulderLinkFlg = true`).
    pub shoulder_link: bool,
    /// Ассистент запястья (`Interface.IniSettings.HandLinkFlg = true`).
    pub wrist_link: bool,
    /// Автоматическая коррекция стоп к полу (`Interface.IniSettings.AutoFootFlg = true`).
    pub auto_foot: bool,

    /// Дополнительные FK-углы Эйлера (pitch, yaw, roll в градусах) для каждой из 27 костей.
    pub fk_euler_deg: [Vec3; bone::COUNT],

    /// Упрощённые параметры кистей (`HandTag`: сжатие кулака 0..1, растопыривание 0..1 для L/R).
    pub left_hand_curl: f32,
    pub right_hand_curl: f32,
    pub left_hand_spread: f32,
    pub right_hand_spread: f32,
    /// Поза всех 5 пальцев для левой и правой кисти (`handModel.xnb` / `HandTag`).
    pub left_hand: HandPoseState,
    pub right_hand: HandPoseState,
    /// Угол стопы/лодыжки (`FootTag`: наклон носка в градусах).
    pub left_foot_pitch_deg: f32,
    pub right_foot_pitch_deg: f32,
}

impl PoseState {
    /// Создаёт естественную стартовую позу стоя (расслабленные руки вдоль тела, как при запуске DesignDoll).
    pub fn from_preset(preset: PosePreset) -> Self {
        let mut p = Self {
            pelvis_offset: Vec3::ZERO,
            pelvis_rot_deg: Vec3::ZERO,
            chest_rot_deg: Vec3::ZERO,
            spine_twist_deg: 0.0,
            head_rot_deg: Vec3::ZERO,
            left_hand_ik: Vec3::new(11.8, 36.2, 1.4),
            right_hand_ik: Vec3::new(-11.8, 36.2, 1.4),
            left_foot_ik: Vec3::new(4.8, 5.2, 0.2),
            right_foot_ik: Vec3::new(-4.8, 5.2, 0.2),
            left_elbow_pole: Vec3::new(16.0, 48.0, -9.0),
            right_elbow_pole: Vec3::new(-16.0, 48.0, -9.0),
            left_knee_pole: Vec3::new(5.5, 23.0, 16.0),
            right_knee_pole: Vec3::new(-5.5, 23.0, 16.0),
            use_ik: true,
            shoulder_link: true,
            wrist_link: true,
            auto_foot: true,
            fk_euler_deg: [Vec3::ZERO; bone::COUNT],
            left_hand_curl: 0.2,
            right_hand_curl: 0.2,
            left_hand_spread: 0.15,
            right_hand_spread: 0.15,
            left_hand: HandPoseState::from_preset(HandPreset::Relaxed),
            right_hand: HandPoseState::from_preset(HandPreset::Relaxed),
            left_foot_pitch_deg: 0.0,
            right_foot_pitch_deg: 0.0,
        };

        match preset {
            PosePreset::Standing => {
                // Естественная поза стоя: лёгкий прогиб, руки мягко опущены
                p.chest_rot_deg = Vec3::new(-2.0, 0.0, 0.0);
                p.head_rot_deg = Vec3::new(2.0, 0.0, 0.0);
            }
            PosePreset::Contrapposto => {
                // Классический художественный контрапост (вес на правой ноге, естественный изгиб рук)
                p.pelvis_offset = Vec3::new(-1.8, -0.6, 0.4);
                p.pelvis_rot_deg = Vec3::new(0.0, 6.0, -6.0);
                p.chest_rot_deg = Vec3::new(-2.0, -8.0, 7.5);
                p.head_rot_deg = Vec3::new(3.0, 12.0, -4.0);
                p.left_hand_ik = Vec3::new(11.6, 37.8, 2.6);
                p.right_hand_ik = Vec3::new(-12.6, 35.8, -0.4);
                p.left_elbow_pole = Vec3::new(15.2, 48.0, -5.0);
                p.right_elbow_pole = Vec3::new(-15.2, 47.0, -7.5);
                p.left_foot_ik = Vec3::new(6.2, 5.2, 4.0);
                p.right_foot_ik = Vec3::new(-3.2, 5.2, -1.0);
                p.left_knee_pole = Vec3::new(7.5, 23.0, 18.0);
                p.right_knee_pole = Vec3::new(-3.5, 23.0, 14.0);
            }
            PosePreset::Walking => {
                p.pelvis_offset = Vec3::new(0.0, -1.8, 0.0);
                p.pelvis_rot_deg = Vec3::new(3.0, -10.0, 3.0);
                p.chest_rot_deg = Vec3::new(4.0, 14.0, -3.0);
                p.head_rot_deg = Vec3::new(-2.0, -4.0, 0.0);
                p.left_hand_ik = Vec3::new(10.5, 38.0, -8.5);
                p.right_hand_ik = Vec3::new(-10.0, 41.0, 10.5);
                p.left_elbow_pole = Vec3::new(15.0, 48.0, -14.0);
                p.right_elbow_pole = Vec3::new(-15.0, 47.0, -4.0);
                p.left_foot_ik = Vec3::new(4.5, 5.2, 13.0);
                p.right_foot_ik = Vec3::new(-4.5, 6.8, -12.5);
                p.left_knee_pole = Vec3::new(5.0, 23.0, 22.0);
                p.right_knee_pole = Vec3::new(-5.0, 22.0, 10.0);
            }
            PosePreset::Running => {
                p.pelvis_offset = Vec3::new(0.0, -5.0, 0.0);
                p.pelvis_rot_deg = Vec3::new(14.0, -18.0, 4.0);
                p.chest_rot_deg = Vec3::new(12.0, 26.0, -4.0);
                p.head_rot_deg = Vec3::new(-14.0, -8.0, 0.0);
                p.left_hand_ik = Vec3::new(9.5, 49.0, 13.0);
                p.right_hand_ik = Vec3::new(-11.0, 43.0, -10.5);
                p.left_elbow_pole = Vec3::new(17.0, 46.0, -8.0);
                p.right_elbow_pole = Vec3::new(-16.0, 48.0, -18.0);
                p.left_foot_ik = Vec3::new(4.2, 16.5, -18.0);
                p.right_foot_ik = Vec3::new(-4.2, 8.5, 17.0);
                p.left_knee_pole = Vec3::new(5.0, 20.0, 12.0);
                p.right_knee_pole = Vec3::new(-5.0, 27.0, 26.0);
            }
            PosePreset::Sitting => {
                p.pelvis_offset = Vec3::new(0.0, -16.5, -4.0);
                p.pelvis_rot_deg = Vec3::new(-6.0, 0.0, 0.0);
                p.chest_rot_deg = Vec3::new(8.0, 0.0, 0.0);
                p.head_rot_deg = Vec3::new(-2.0, 5.0, 0.0);
                p.left_hand_ik = Vec3::new(8.0, 29.0, 13.5);
                p.right_hand_ik = Vec3::new(-8.0, 29.0, 13.5);
                p.left_elbow_pole = Vec3::new(16.0, 35.0, -6.0);
                p.right_elbow_pole = Vec3::new(-16.0, 35.0, -6.0);
                p.left_foot_ik = Vec3::new(5.2, 5.2, 13.0);
                p.right_foot_ik = Vec3::new(-5.2, 5.2, 13.0);
                p.left_knee_pole = Vec3::new(6.0, 25.0, 26.0);
                p.right_knee_pole = Vec3::new(-6.0, 25.0, 26.0);
            }
            PosePreset::ActionJump => {
                p.pelvis_offset = Vec3::new(0.0, 6.0, 0.0);
                p.pelvis_rot_deg = Vec3::new(-10.0, 15.0, -6.0);
                p.chest_rot_deg = Vec3::new(-12.0, -20.0, 8.0);
                p.head_rot_deg = Vec3::new(12.0, 12.0, -4.0);
                p.left_hand_ik = Vec3::new(19.0, 74.0, 8.0);
                p.right_hand_ik = Vec3::new(-20.0, 55.0, -9.0);
                p.left_elbow_pole = Vec3::new(22.0, 62.0, -8.0);
                p.right_elbow_pole = Vec3::new(-21.0, 58.0, -14.0);
                p.left_foot_ik = Vec3::new(7.5, 22.0, 12.0);
                p.right_foot_ik = Vec3::new(-7.0, 13.0, -12.0);
                p.left_knee_pole = Vec3::new(10.0, 38.0, 26.0);
                p.right_knee_pole = Vec3::new(-8.0, 29.0, 14.0);
            }
            PosePreset::Heroic => {
                p.pelvis_offset = Vec3::new(0.0, -1.5, 0.0);
                p.pelvis_rot_deg = Vec3::new(-4.0, -14.0, 3.0);
                p.chest_rot_deg = Vec3::new(-8.0, 18.0, -3.0);
                p.head_rot_deg = Vec3::new(5.0, -18.0, 2.0);
                p.left_hand_ik = Vec3::new(11.0, 42.5, 3.0);
                p.right_hand_ik = Vec3::new(-18.5, 68.0, 11.0);
                p.left_elbow_pole = Vec3::new(22.0, 50.0, -5.0);
                p.right_elbow_pole = Vec3::new(-22.0, 56.0, -6.0);
                p.left_foot_ik = Vec3::new(9.0, 5.2, 4.0);
                p.right_foot_ik = Vec3::new(-8.5, 5.2, -3.5);
                p.left_knee_pole = Vec3::new(11.0, 23.0, 19.0);
                p.right_knee_pole = Vec3::new(-10.0, 23.0, 14.0);
            }
            PosePreset::Combat => {
                // Боевая стойка с приседом и защитой
                p.pelvis_offset = Vec3::new(0.0, -6.5, 0.0);
                p.pelvis_rot_deg = Vec3::new(10.0, -28.0, 2.0);
                p.chest_rot_deg = Vec3::new(8.0, 22.0, -2.0);
                p.head_rot_deg = Vec3::new(-6.0, 12.0, 0.0);
                p.left_hand_ik = Vec3::new(12.5, 54.0, 15.0);
                p.right_hand_ik = Vec3::new(-6.5, 56.0, 11.0);
                p.left_elbow_pole = Vec3::new(19.0, 44.0, 2.0);
                p.right_elbow_pole = Vec3::new(-17.0, 45.0, -3.0);
                p.left_foot_ik = Vec3::new(8.5, 5.2, 11.5);
                p.right_foot_ik = Vec3::new(-9.5, 5.2, -10.5);
                p.left_knee_pole = Vec3::new(12.0, 23.0, 22.0);
                p.right_knee_pole = Vec3::new(-12.0, 22.0, 8.0);
                p.left_hand_curl = 1.0;
                p.right_hand_curl = 1.0;
            }
            PosePreset::Float => {
                // Невесомость / парение в воздухе
                p.pelvis_offset = Vec3::new(0.0, 10.0, 0.0);
                p.pelvis_rot_deg = Vec3::new(-18.0, 8.0, -5.0);
                p.chest_rot_deg = Vec3::new(-14.0, -10.0, 7.0);
                p.head_rot_deg = Vec3::new(-12.0, 8.0, -6.0);
                p.left_hand_ik = Vec3::new(19.5, 56.0, 7.5);
                p.right_hand_ik = Vec3::new(-18.0, 62.0, 5.0);
                p.left_elbow_pole = Vec3::new(22.0, 52.0, -8.0);
                p.right_elbow_pole = Vec3::new(-22.0, 56.0, -8.0);
                p.left_foot_ik = Vec3::new(6.0, 20.0, 8.0);
                p.right_foot_ik = Vec3::new(-5.0, 13.5, -6.5);
                p.left_knee_pole = Vec3::new(8.0, 34.0, 22.0);
                p.right_knee_pole = Vec3::new(-6.0, 30.0, 12.0);
                p.left_foot_pitch_deg = -35.0;
                p.right_foot_pitch_deg = -40.0;
            }
            PosePreset::Runway => {
                // Модная подиумная поза (рука на бедре, шаг вперёд)
                p.pelvis_offset = Vec3::new(2.4, -0.5, 0.0);
                p.pelvis_rot_deg = Vec3::new(0.0, -14.0, 8.0);
                p.chest_rot_deg = Vec3::new(-4.0, 16.0, -9.0);
                p.head_rot_deg = Vec3::new(2.0, -8.0, 4.0);
                p.left_hand_ik = Vec3::new(8.8, 42.5, 1.8);
                p.right_hand_ik = Vec3::new(-11.5, 35.0, 1.5);
                p.left_elbow_pole = Vec3::new(21.0, 48.0, -4.0);
                p.right_elbow_pole = Vec3::new(-15.5, 47.0, -7.0);
                p.left_foot_ik = Vec3::new(2.2, 5.2, 6.5);
                p.right_foot_ik = Vec3::new(-2.8, 5.2, -3.5);
                p.left_knee_pole = Vec3::new(3.5, 23.0, 18.0);
                p.right_knee_pole = Vec3::new(-3.0, 23.0, 12.0);
            }
            PosePreset::Bow => {
                // Глубокий вежливый поклон
                p.pelvis_offset = Vec3::new(0.0, -2.5, -3.0);
                p.pelvis_rot_deg = Vec3::new(28.0, 0.0, 0.0);
                p.chest_rot_deg = Vec3::new(32.0, 0.0, 0.0);
                p.head_rot_deg = Vec3::new(15.0, 0.0, 0.0);
                p.left_hand_ik = Vec3::new(7.5, 33.0, 14.0);
                p.right_hand_ik = Vec3::new(-7.5, 33.0, 14.0);
                p.left_elbow_pole = Vec3::new(15.0, 44.0, 4.0);
                p.right_elbow_pole = Vec3::new(-15.0, 44.0, 4.0);
                p.left_foot_ik = Vec3::new(4.2, 5.2, 0.0);
                p.right_foot_ik = Vec3::new(-4.2, 5.2, 0.0);
            }
            PosePreset::TPose => {
                p.use_ik = false;
                p.left_hand_ik = Vec3::new(27.7, 60.4, -0.65);
                p.right_hand_ik = Vec3::new(-27.7, 60.4, -0.65);
                p.left_foot_ik = Vec3::new(3.75, 5.22, -0.08);
                p.right_foot_ik = Vec3::new(-3.75, 5.22, -0.08);
            }
        }
        p
    }

    /// Зеркалит левую сторону позы на правую (`L → R`).
    pub fn mirror_left_to_right(&mut self) {
        self.right_hand_ik = Vec3::new(-self.left_hand_ik.x, self.left_hand_ik.y, self.left_hand_ik.z);
        self.right_elbow_pole = Vec3::new(-self.left_elbow_pole.x, self.left_elbow_pole.y, self.left_elbow_pole.z);
        self.right_foot_ik = Vec3::new(-self.left_foot_ik.x, self.left_foot_ik.y, self.left_foot_ik.z);
        self.right_knee_pole = Vec3::new(-self.left_knee_pole.x, self.left_knee_pole.y, self.left_knee_pole.z);
        self.right_hand_curl = self.left_hand_curl;
        self.right_hand_spread = self.left_hand_spread;
        self.right_hand = self.left_hand;
        self.right_foot_pitch_deg = self.left_foot_pitch_deg;
        self.pelvis_rot_deg.y = 0.0;
        self.pelvis_rot_deg.z = 0.0;
        self.chest_rot_deg.y = 0.0;
        self.chest_rot_deg.z = 0.0;
        self.spine_twist_deg = 0.0;
        // Точные 9 пар зеркальных костей из DesignDoll.Mirror..cctor (0x0043d1e4)
        for (l, r) in [
            (bone::L_CLAVICLE, bone::R_CLAVICLE),
            (bone::L_SHOULDER, bone::R_SHOULDER),
            (bone::L_ELBOW, bone::R_ELBOW),
            (bone::L_WRIST, bone::R_WRIST),
            (bone::L_FINGERTIP, bone::R_FINGERTIP),
            (bone::L_HIP, bone::R_HIP),
            (bone::L_KNEE, bone::R_KNEE),
            (bone::L_FOOT, bone::R_FOOT),
            (bone::L_TOE, bone::R_TOE),
        ] {
            let v = self.fk_euler_deg[l];
            self.fk_euler_deg[r] = Vec3::new(v.x, -v.y, -v.z);
        }
    }

    /// Зеркалит правую сторону позы на левую (`R → L`).
    pub fn mirror_right_to_left(&mut self) {
        self.left_hand_ik = Vec3::new(-self.right_hand_ik.x, self.right_hand_ik.y, self.right_hand_ik.z);
        self.left_elbow_pole = Vec3::new(-self.right_elbow_pole.x, self.right_elbow_pole.y, self.right_elbow_pole.z);
        self.left_foot_ik = Vec3::new(-self.right_foot_ik.x, self.right_foot_ik.y, self.right_foot_ik.z);
        self.left_knee_pole = Vec3::new(-self.right_knee_pole.x, self.right_knee_pole.y, self.right_knee_pole.z);
        self.left_hand_curl = self.right_hand_curl;
        self.left_hand_spread = self.right_hand_spread;
        self.left_hand = self.right_hand;
        self.left_foot_pitch_deg = self.right_foot_pitch_deg;
        self.pelvis_rot_deg.y = 0.0;
        self.pelvis_rot_deg.z = 0.0;
        self.chest_rot_deg.y = 0.0;
        self.chest_rot_deg.z = 0.0;
        self.spine_twist_deg = 0.0;
        for (l, r) in [
            (bone::L_CLAVICLE, bone::R_CLAVICLE),
            (bone::L_SHOULDER, bone::R_SHOULDER),
            (bone::L_ELBOW, bone::R_ELBOW),
            (bone::L_WRIST, bone::R_WRIST),
            (bone::L_FINGERTIP, bone::R_FINGERTIP),
            (bone::L_HIP, bone::R_HIP),
            (bone::L_KNEE, bone::R_KNEE),
            (bone::L_FOOT, bone::R_FOOT),
            (bone::L_TOE, bone::R_TOE),
        ] {
            let v = self.fk_euler_deg[r];
            self.fk_euler_deg[l] = Vec3::new(v.x, -v.y, -v.z);
        }
    }

    /// Полностью отражает позу (обмен левой и правой сторон `L ↔ R`).
    pub fn swap_left_right(&mut self) {
        let lh = self.left_hand_ik;
        let rh = self.right_hand_ik;
        self.left_hand_ik = Vec3::new(-rh.x, rh.y, rh.z);
        self.right_hand_ik = Vec3::new(-lh.x, lh.y, lh.z);

        let le = self.left_elbow_pole;
        let re = self.right_elbow_pole;
        self.left_elbow_pole = Vec3::new(-re.x, re.y, re.z);
        self.right_elbow_pole = Vec3::new(-le.x, le.y, le.z);

        let lf = self.left_foot_ik;
        let rf = self.right_foot_ik;
        self.left_foot_ik = Vec3::new(-rf.x, rf.y, rf.z);
        self.right_foot_ik = Vec3::new(-lf.x, lf.y, lf.z);

        let lk = self.left_knee_pole;
        let rk = self.right_knee_pole;
        self.left_knee_pole = Vec3::new(-rk.x, rk.y, rk.z);
        self.right_knee_pole = Vec3::new(-lk.x, lk.y, lk.z);

        self.pelvis_offset.x = -self.pelvis_offset.x;
        self.pelvis_rot_deg.y = -self.pelvis_rot_deg.y;
        self.pelvis_rot_deg.z = -self.pelvis_rot_deg.z;
        self.chest_rot_deg.y = -self.chest_rot_deg.y;
        self.chest_rot_deg.z = -self.chest_rot_deg.z;
        self.spine_twist_deg = -self.spine_twist_deg;
        self.head_rot_deg.y = -self.head_rot_deg.y;
        self.head_rot_deg.z = -self.head_rot_deg.z;

        std::mem::swap(&mut self.left_hand_curl, &mut self.right_hand_curl);
        std::mem::swap(&mut self.left_hand_spread, &mut self.right_hand_spread);
        std::mem::swap(&mut self.left_hand, &mut self.right_hand);
        std::mem::swap(&mut self.left_foot_pitch_deg, &mut self.right_foot_pitch_deg);
        for (l, r) in [
            (bone::L_CLAVICLE, bone::R_CLAVICLE),
            (bone::L_SHOULDER, bone::R_SHOULDER),
            (bone::L_ELBOW, bone::R_ELBOW),
            (bone::L_WRIST, bone::R_WRIST),
            (bone::L_FINGERTIP, bone::R_FINGERTIP),
            (bone::L_HIP, bone::R_HIP),
            (bone::L_KNEE, bone::R_KNEE),
            (bone::L_FOOT, bone::R_FOOT),
            (bone::L_TOE, bone::R_TOE),
        ] {
            let left = self.fk_euler_deg[l];
            let right = self.fk_euler_deg[r];
            self.fk_euler_deg[l] = Vec3::new(right.x, -right.y, -right.z);
            self.fk_euler_deg[r] = Vec3::new(left.x, -left.y, -left.z);
        }
    }
}

/// Параметры пропорций и роста модели (`ScaleTag`, базовый рост `158.0 см`).
#[derive(Debug, Clone, PartialEq)]
pub struct ScaleState {
    /// Целевой рост модели в сантиметрах (по умолчанию `158.0`).
    pub height_cm: f32,
    /// Масштаб головы (`0.6..1.6`).
    pub head_scale: f32,
    /// Ширина плеч (`0.65..1.45`).
    pub shoulder_width: f32,
    /// Длина торса (`0.7..1.4`).
    pub torso_length: f32,
    /// Длина рук (`0.7..1.4`).
    pub arm_length: f32,
    /// Длина ног (`0.7..1.4`).
    pub leg_length: f32,
    /// Общая полнота/толщина тела (`0.7..1.45`).
    pub body_thickness: f32,
}

impl Default for ScaleState {
    fn default() -> Self {
        Self {
            height_cm: 158.0,
            head_scale: 1.0,
            shoulder_width: 1.0,
            torso_length: 1.0,
            arm_length: 1.0,
            leg_length: 1.0,
            body_thickness: 1.0,
        }
    }
}

impl ScaleState {
    /// Возвращает общий коэффициент масштаба относительно базового роста `158.0 см`.
    pub fn global_scale(&self) -> f32 {
        (self.height_cm / 158.0).clamp(0.4, 2.2)
    }

    /// Вычисляет художественное соотношение «рост в головах» (`ModelSize.headsHigh`).
    pub fn heads_tall(&self) -> f32 {
        // Базовая фигура DesignDoll ≈ 7.2 головы при head_scale=1.0
        let torso_leg_factor = 0.45 * self.torso_length + 0.55 * self.leg_length;
        (7.2 * torso_leg_factor / self.head_scale.max(0.3)).clamp(2.5, 12.0)
    }
}

/// Состояние морфинга (`MorphingTag`): веса для каждого из 18 морф-таргетов + региональный фильтр.
#[derive(Debug, Clone, PartialEq)]
pub struct MorphState {
    /// Веса морф-таргетов (в диапазоне `-0.5..1.5`, обычно `0.0..1.0`).
    pub weights: Vec<f32>,
    /// Активный фильтр зоны применения морфинга.
    pub region_filter: MorphRegionFilter,
}

impl MorphState {
    pub fn new(count: usize) -> Self {
        Self {
            weights: vec![0.0; count],
            region_filter: MorphRegionFilter::All,
        }
    }

    /// Сбрасывает все веса морфинга к `0.0`.
    pub fn reset(&mut self) {
        for w in &mut self.weights {
            *w = 0.0;
        }
    }
}

/// Мировая позиция и поворот модели (`PositionTag`).
#[derive(Debug, Clone, PartialEq)]
pub struct PositionState {
    pub position: Vec3,
    pub rotation_deg: Vec3,
}

impl Default for PositionState {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            rotation_deg: Vec3::ZERO,
        }
    }
}

impl PositionState {
    /// Мировая матрица трансформации модели (TRS без сдвига).
    pub fn world_matrix(&self) -> Mat4 {
        let q = Quat::from_euler_yxz(
            self.rotation_deg.y.to_radians(),
            self.rotation_deg.x.to_radians(),
            self.rotation_deg.z.to_radians(),
        );
        Mat4::from_rotation_translation(q, self.position)
    }

    /// Кватернион мирового поворота модели.
    pub fn world_quat(&self) -> Quat {
        Quat::from_euler_yxz(
            self.rotation_deg.y.to_radians(),
            self.rotation_deg.x.to_radians(),
            self.rotation_deg.z.to_radians(),
        )
    }
}

/// Режим видимости объекта в дереве сцены (`DesignDoll.ObjectVisibleType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibilityMode {
    Visible,
    Alpha,
    Hidden,
}

/// Экземпляр 3D-манекена на сцене: хранит теги (Pose, Position, Scale, Morphing) и кэш скиннинга.
#[derive(Debug, Clone)]
pub struct DollModel {
    pub id: u32,
    pub name: String,
    pub visibility: VisibilityMode,
    pub locked: bool,
    pub pose: PoseState,
    pub position: PositionState,
    pub scale: ScaleState,
    pub morph: MorphState,
    /// Пользовательский цвет (если `None`, используется активный пресет EffectSetting).
    pub custom_color: Option<Vec3>,
    /// Нарисованные прямо на теле модели 3D-штрихи (`SketchTag`).
    pub sketch_strokes: Vec<SketchStroke>,
    /// Заметка / описание модели (`Memo`).
    pub memo: String,
    /// Группа / папка в дереве сцены (`Folder`).
    pub group: String,
    /// Текущая точка на 2D-площадке синтеза моделей (`[0..1, 0..1]`).
    pub synth_xy: [f32; 2],

    // --- Вычисляемый кэш геометрии (пересчитывается при `dirty == true`) ---
    pub dirty: bool,
    /// Позиции 27 суставов в мировом пространстве сцены.
    pub world_bone_pos: [Vec3; bone::COUNT],
    /// Повороты 27 суставов в мировом пространстве сцены.
    pub world_bone_rot: [Quat; bone::COUNT],
    /// Вычисленные мировые позиции 13 231 вершины после морфинга и скиннинга.
    pub skinned_positions: Vec<Vec3>,
    /// Вычисленные мировые нормали 13 231 вершины.
    pub skinned_normals: Vec<Vec3>,
    /// Проекция центра тяжести модели на пол `Y = 0` (`DesignDoll.CenterOfGravity`).
    pub center_of_gravity: Vec3,
    /// Нижняя точка модели по Y (для привязки к полу `Ctrl+G`).
    pub min_world_y: f32,
    /// Верхняя точка модели по Y (для замера фактической высоты).
    pub max_world_y: f32,
}

impl DollModel {
    /// Создаёт новый экземпляр модели в естественной позе стоя, поставленный точно на пол `Y = 0`.
    pub fn new(id: u32, name: impl Into<String>, assets: &StudioAssets) -> Self {
        let vcount = assets.vertices.len();
        let mut doll = Self {
            id,
            name: name.into(),
            visibility: VisibilityMode::Visible,
            locked: false,
            pose: PoseState::from_preset(PosePreset::Standing),
            position: PositionState::default(),
            scale: ScaleState::default(),
            morph: MorphState::new(assets.morphs.len()),
            custom_color: None,
            sketch_strokes: Vec::new(),
            memo: String::new(),
            group: "Основная".to_string(),
            synth_xy: [0.22, 0.18],
            dirty: true,
            world_bone_pos: [Vec3::ZERO; bone::COUNT],
            world_bone_rot: [Quat::IDENTITY; bone::COUNT],
            skinned_positions: vec![Vec3::ZERO; vcount],
            skinned_normals: vec![Vec3::Y; vcount],
            center_of_gravity: Vec3::ZERO,
            min_world_y: 0.0,
            max_world_y: 76.58,
        };
        doll.rebuild(assets);
        doll.snap_to_ground(assets);
        doll
    }

    /// Применяет 4-угольный 2D-синтез модели (`Model Synthesis`): плавно смешивает
    /// пропорции (`ScaleState`) и морф-таргеты (`MorphState`) между четырьмя архетипами:
    /// `(0,0)=Женский`, `(1,0)=Мужской`, `(0,1)=Аниме/Чиби`, `(1,1)=Атлет/Мускул.`.
    pub fn apply_model_synthesis(&mut self, sx: f32, sy: f32, assets: &StudioAssets) {
        if self.locked {
            return;
        }
        let x = sx.clamp(0.0, 1.0);
        let y = sy.clamp(0.0, 1.0);
        self.synth_xy = [x, y];

        // Билинейные веса 4 углов (TL=Female, TR=Male, BL=Anime/Chibi, BR=Muscular)
        let w_tl = (1.0 - x) * (1.0 - y);
        let w_tr = x * (1.0 - y);
        let w_bl = (1.0 - x) * y;
        let w_br = x * y;

        let blend = |tl: f32, tr: f32, bl: f32, br: f32| -> f32 {
            tl * w_tl + tr * w_tr + bl * w_bl + br * w_br
        };

        self.scale.height_cm = blend(160.0, 176.0, 138.0, 182.0);
        self.scale.head_scale = blend(1.00, 0.96, 1.24, 0.94);
        self.scale.shoulder_width = blend(0.92, 1.16, 0.88, 1.26);
        self.scale.torso_length = blend(0.98, 1.05, 0.90, 1.08);
        self.scale.arm_length = blend(0.99, 1.03, 0.92, 1.05);
        self.scale.leg_length = blend(1.03, 1.04, 0.92, 1.06);
        self.scale.body_thickness = blend(0.96, 1.04, 0.90, 1.18);

        self.morph.reset();
        for (idx, m) in assets.morphs.iter().enumerate() {
            let val = match m.key.as_str() {
                "female" => w_tl * 0.85,
                "figure1" => w_tl * 0.40,
                "male" => w_tr * 0.95 + w_br * 0.55,
                "macho" => w_br * 0.95,
                "hosomacho" => w_tr * 0.25 + w_br * 0.30,
                "yojo" => w_bl * 0.45,
                "F_realfemale1" => w_tl * 0.45,
                "F_realmale1" => w_tr * 0.55,
                "F_anime1" => w_bl * 0.85,
                "F_ikemen" => w_br * 0.50,
                _ => 0.0,
            };
            if let Some(slot) = self.morph.weights.get_mut(idx) {
                *slot = val;
            }
        }
        self.dirty = true;
        self.rebuild(assets);
        self.snap_to_ground(assets);
    }

    /// Ставит нижнюю точку фигуры точно на плоскость пола `Y = 0` (`Ctrl+G` / `MOVE_GROUND`).
    pub fn snap_to_ground(&mut self, assets: &StudioAssets) {
        if self.locked {
            return;
        }
        if self.dirty {
            self.rebuild(assets);
        }
        let dy = -self.min_world_y;
        if dy.abs() > 1e-4 {
            self.position.position.y += dy;
            self.dirty = true;
            self.rebuild(assets);
        }
    }

    /// Выполняет точный raycast (Мёллер–Трумборе) по 25 986 треугольникам текущей скиннинговой сетки.
    /// Возвращает ближайшую (и при `through == true` — также дальнюю обратную) точку попадания
    /// в виде `SketchPoint`, привязанного к ближайшей кости скелета.
    pub fn raycast_surface_for_sketch(
        &self,
        ray_o: Vec3,
        ray_d: Vec3,
        assets: &StudioAssets,
        through: bool,
    ) -> Vec<SketchPoint> {
        let mut hits: Vec<(f32, Vec3, Vec3)> = Vec::new();
        let tris = assets.indices.len() / 3;
        for t in 0..tris {
            let i0 = assets.indices[t * 3] as usize;
            let i1 = assets.indices[t * 3 + 1] as usize;
            let i2 = assets.indices[t * 3 + 2] as usize;
            let v0 = self.skinned_positions[i0];
            let v1 = self.skinned_positions[i1];
            let v2 = self.skinned_positions[i2];
            if let Some(dist) = ray_triangle_intersect(ray_o, ray_d, v0, v1, v2) {
                let p = ray_o + ray_d * dist;
                let n = (self.skinned_normals[i0] + self.skinned_normals[i1] + self.skinned_normals[i2])
                    .normalize_or_zero();
                hits.push((dist, p + n * 0.14, n));
            }
        }
        if hits.is_empty() {
            return Vec::new();
        }
        hits.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut out = Vec::new();
        out.push(self.world_to_sketch_point(hits[0].1));
        if through && hits.len() >= 2 {
            let back = hits.last().unwrap();
            if (back.0 - hits[0].0) > 1.0 {
                out.push(self.world_to_sketch_point(back.1));
            }
        }
        out
    }

    /// Привязывает мировую точку на поверхности модели к ближайшей кости в её локальной системе координат.
    fn world_to_sketch_point(&self, world_p: Vec3) -> SketchPoint {
        let mut best_b = 0usize;
        let mut best_d = f32::MAX;
        for i in 0..bone::COUNT {
            let d = self.world_bone_pos[i].distance(world_p);
            if d < best_d {
                best_d = d;
                best_b = i;
            }
        }
        let inv_r = self.world_bone_rot[best_b].inverse();
        let local = inv_r * (world_p - self.world_bone_pos[best_b]);
        SketchPoint {
            bone_idx: best_b,
            local_offset: local,
        }
    }

    /// Преобразует привязанный к кости `SketchPoint` обратно в актуальную мировую 3D-позицию.
    pub fn sketch_point_to_world(&self, sp: SketchPoint) -> Vec3 {
        let b = sp.bone_idx.min(bone::COUNT - 1);
        self.world_bone_pos[b] + self.world_bone_rot[b] * sp.local_offset
    }

    /// Поворачивает голову и шею модели в сторону текущей камеры (`Повернуть лицо к камере`).
    pub fn look_at_camera(&mut self, camera_world_pos: Vec3) {
        if self.locked {
            return;
        }
        let inv_world = self.position.world_matrix().inverse();
        let local_cam = inv_world.transform_point3(camera_world_pos);
        let head_pos = inv_world.transform_point3(self.world_bone_pos[bone::HEAD]);
        let dir = (local_cam - head_pos).normalize_or_zero();
        if dir.length_squared() > 1e-5 {
            let yaw = dir.x.atan2(dir.z).to_degrees().clamp(-70.0, 70.0);
            let pitch = (-dir.y.asin().to_degrees()).clamp(-45.0, 45.0);
            self.pose.head_rot_deg.y = yaw - self.pose.pelvis_rot_deg.y - self.pose.chest_rot_deg.y;
            self.pose.head_rot_deg.x = pitch;
            self.dirty = true;
        }
    }

    /// Возвращает мировую 3D-позицию указанного контроллера позы (`PoseHandleId`).
    pub fn handle_world_pos(&self, id: PoseHandleId) -> Vec3 {
        let wm = self.position.world_matrix();
        let g = self.scale.global_scale();
        match id {
            PoseHandleId::Pelvis => self.world_bone_pos[bone::ROOT],
            PoseHandleId::Chest => self.world_bone_pos[bone::SPINE4],
            PoseHandleId::Head => self.world_bone_pos[bone::HEADSITE],
            PoseHandleId::LeftHand => self.world_bone_pos[bone::L_WRIST],
            PoseHandleId::RightHand => self.world_bone_pos[bone::R_WRIST],
            PoseHandleId::LeftFoot => self.world_bone_pos[bone::L_FOOT],
            PoseHandleId::RightFoot => self.world_bone_pos[bone::R_FOOT],
            PoseHandleId::LeftElbow => {
                // Помещаем маркер локтя слегка смещённым от локтевого сустава к pole-точке
                let e = self.world_bone_pos[bone::L_ELBOW];
                let p = wm.transform_point3(self.pose.left_elbow_pole * g);
                e + (p - e).normalize_or_zero() * (4.5 * g)
            }
            PoseHandleId::RightElbow => {
                let e = self.world_bone_pos[bone::R_ELBOW];
                let p = wm.transform_point3(self.pose.right_elbow_pole * g);
                e + (p - e).normalize_or_zero() * (4.5 * g)
            }
            PoseHandleId::LeftKnee => {
                let k = self.world_bone_pos[bone::L_KNEE];
                let p = wm.transform_point3(self.pose.left_knee_pole * g);
                k + (p - k).normalize_or_zero() * (5.5 * g)
            }
            PoseHandleId::RightKnee => {
                let k = self.world_bone_pos[bone::R_KNEE];
                let p = wm.transform_point3(self.pose.right_knee_pole * g);
                k + (p - k).normalize_or_zero() * (5.5 * g)
            }
        }
    }

    /// Перемещает выбранный контроллер позы к новой мировой позиции `target_world`.
    ///
    /// # Логика обработки по типу контроллера
    /// - `LeftHand / RightHand / LeftFoot / RightFoot`: обновляют соответствующую цель IK (в локальном пространстве модели).
    /// - `LeftElbow / RightElbow / LeftKnee / RightKnee`: обновляют pole-вектор направления сгиба (`AngleIK`).
    /// - `Pelvis`: сдвигает таз (`pelvis_offset`), перемещая всё тело (ноги при IK остаются на полу!).
    /// - `Chest`: наклоняет верхнюю часть тела (`chest_rot_deg`) в сторону перетаскивания.
    /// - `Head`: поворачивает и наклоняет голову/шею (`head_rot_deg`).
    pub fn drag_handle_to(&mut self, id: PoseHandleId, target_world: Vec3) {
        if self.locked {
            return;
        }
        let inv_world = self.position.world_matrix().inverse();
        let g = self.scale.global_scale().max(0.1);
        let local = inv_world.transform_point3(target_world) / g;

        match id {
            PoseHandleId::LeftHand => {
                self.pose.use_ik = true;
                self.pose.left_hand_ik = local;
            }
            PoseHandleId::RightHand => {
                self.pose.use_ik = true;
                self.pose.right_hand_ik = local;
            }
            PoseHandleId::LeftFoot => {
                self.pose.use_ik = true;
                self.pose.left_foot_ik = local;
            }
            PoseHandleId::RightFoot => {
                self.pose.use_ik = true;
                self.pose.right_foot_ik = local;
            }
            PoseHandleId::LeftElbow => {
                self.pose.use_ik = true;
                self.pose.left_elbow_pole = local;
            }
            PoseHandleId::RightElbow => {
                self.pose.use_ik = true;
                self.pose.right_elbow_pole = local;
            }
            PoseHandleId::LeftKnee => {
                self.pose.use_ik = true;
                self.pose.left_knee_pole = local;
            }
            PoseHandleId::RightKnee => {
                self.pose.use_ik = true;
                self.pose.right_knee_pole = local;
            }
            PoseHandleId::Pelvis => {
                // Базовый root bindPos = (0, 40.74, -0.34)
                self.pose.pelvis_offset = local - Vec3::new(0.0, 40.74, -0.34);
            }
            PoseHandleId::Chest => {
                let pelvis = Vec3::new(0.0, 40.74, -0.34) + self.pose.pelvis_offset;
                let d = local - pelvis;
                self.pose.chest_rot_deg.x = (d.z * 2.2).clamp(-65.0, 75.0);
                self.pose.chest_rot_deg.z = (-d.x * 2.2).clamp(-55.0, 55.0);
            }
            PoseHandleId::Head => {
                let neck = inv_world.transform_point3(self.world_bone_pos[bone::NECK]) / g;
                let d = local - neck;
                self.pose.head_rot_deg.x = (d.z * 4.5).clamp(-55.0, 55.0);
                self.pose.head_rot_deg.z = (-d.x * 4.5).clamp(-45.0, 45.0);
            }
        }
        self.dirty = true;
    }

    /// Полный пересчёт скелета (FK + IK + ассистенты), морфинга, масштабирования и LBS-скиннинга.
    ///
    /// # Инварианты
    /// - После вызова `self.dirty == false`.
    /// - Все `skinned_normals` нормированы (`len ≈ 1.0`).
    /// - `min_world_y <= max_world_y`.
    pub fn rebuild(&mut self, assets: &StudioAssets) {
        let n_bones = bone::COUNT;
        let g = self.scale.global_scale();

        // 1. Локальные смещения и повороты костей из bind-позы с учётом ScaleTag
        let mut local_rot = [Quat::IDENTITY; bone::COUNT];
        let mut local_trans = [Vec3::ZERO; bone::COUNT];
        for i in 0..n_bones {
            local_rot[i] = assets.bones[i].bind_rot;
            local_trans[i] = assets.bones[i].bind_trans;
        }

        // Применяем масштабирование длин сегментов (ScaleTag)
        local_trans[bone::ROOT].y *= self.scale.leg_length;
        for &b in &[bone::SPINE1, bone::SPINE2, bone::SPINE3, bone::SPINE4] {
            local_trans[b] *= self.scale.torso_length;
        }
        local_trans[bone::L_SHOULDER] *= self.scale.shoulder_width;
        local_trans[bone::R_SHOULDER] *= self.scale.shoulder_width;
        for &b in &[bone::L_ELBOW, bone::L_WRIST, bone::R_ELBOW, bone::R_WRIST] {
            local_trans[b] *= self.scale.arm_length;
        }
        for &b in &[bone::L_KNEE, bone::L_FOOT, bone::R_KNEE, bone::R_FOOT] {
            local_trans[b] *= self.scale.leg_length;
        }
        local_trans[bone::HEADSITE] *= self.scale.head_scale;

        // 2. Применяем смещение и наклон таза, позвоночника, шеи и головы
        local_trans[bone::ROOT] += self.pose.pelvis_offset;

        let mut model_rot = [Quat::IDENTITY; bone::COUNT];
        let mut model_pos = [Vec3::ZERO; bone::COUNT];

        let pelvis_q = euler_xyz_deg(self.pose.pelvis_rot_deg);
        let chest_q = euler_xyz_deg(self.pose.chest_rot_deg);
        let twist_q = Quat::from_rotation_y(self.pose.spine_twist_deg.to_radians());
        let head_q = euler_xyz_deg(self.pose.head_rot_deg);

        // Вспомогательная лямбда обновления поддерева от заданной кости
        let compute_fk = |lrot: &[Quat; bone::COUNT],
                          ltrans: &[Vec3; bone::COUNT],
                          mrot: &mut [Quat; bone::COUNT],
                          mpos: &mut [Vec3; bone::COUNT]| {
            for i in 0..n_bones {
                let p = assets.bones[i].parent;
                if p < 0 {
                    mrot[i] = lrot[i].normalize();
                    mpos[i] = ltrans[i];
                } else {
                    let pu = p as usize;
                    mrot[i] = (mrot[pu] * lrot[i]).normalize();
                    mpos[i] = mpos[pu] + mrot[pu] * ltrans[i];
                }
            }
        };

        // Применяем мировые повороты к тазу, позвоночнику (равномерно на 4 сегмента) и голове
        compute_fk(&local_rot, &local_trans, &mut model_rot, &mut model_pos);
        apply_world_delta_to_local(bone::ROOT, pelvis_q, assets, &mut local_rot, &model_rot);
        compute_fk(&local_rot, &local_trans, &mut model_rot, &mut model_pos);

        // Распределяем наклон и скручивание груди по 4 костям позвоночника (spine1..spine4)
        let spine_step = Quat::IDENTITY.slerp(chest_q * twist_q, 0.25);
        for &sb in &[bone::SPINE1, bone::SPINE2, bone::SPINE3, bone::SPINE4] {
            apply_world_delta_to_local(sb, spine_step, assets, &mut local_rot, &model_rot);
            compute_fk(&local_rot, &local_trans, &mut model_rot, &mut model_pos);
        }

        // Шея (40%) + Голова (60%)
        let neck_step = Quat::IDENTITY.slerp(head_q, 0.4);
        let head_step = Quat::IDENTITY.slerp(head_q, 0.6);
        apply_world_delta_to_local(bone::NECK, neck_step, assets, &mut local_rot, &model_rot);
        compute_fk(&local_rot, &local_trans, &mut model_rot, &mut model_pos);
        apply_world_delta_to_local(bone::HEAD, head_step, assets, &mut local_rot, &model_rot);
        compute_fk(&local_rot, &local_trans, &mut model_rot, &mut model_pos);

        // 3. Аналитический 2-костный IK для рук и ног
        if self.pose.use_ik {
            // --- Поддержка плеч (Shoulder Link): подъём кисти выше плеча мягко приподнимает ключицу ---
            if self.pose.shoulder_link {
                // Левая ключица (+X)
                let sh_l = model_pos[bone::L_SHOULDER];
                let dy_l = (self.pose.left_hand_ik.y - sh_l.y).clamp(-10.0, 22.0);
                let dz_l = (self.pose.left_hand_ik.z - sh_l.z).clamp(-15.0, 15.0);
                let clav_l_q = Quat::from_rotation_z((dy_l * 0.85).to_radians())
                    * Quat::from_rotation_y((-dz_l * 0.65).to_radians());
                apply_world_delta_to_local(bone::L_CLAVICLE, clav_l_q, assets, &mut local_rot, &model_rot);

                // Правая ключица (-X)
                let sh_r = model_pos[bone::R_SHOULDER];
                let dy_r = (self.pose.right_hand_ik.y - sh_r.y).clamp(-10.0, 22.0);
                let dz_r = (self.pose.right_hand_ik.z - sh_r.z).clamp(-15.0, 15.0);
                let clav_r_q = Quat::from_rotation_z((-dy_r * 0.85).to_radians())
                    * Quat::from_rotation_y((dz_r * 0.65).to_radians());
                apply_world_delta_to_local(bone::R_CLAVICLE, clav_r_q, assets, &mut local_rot, &model_rot);
                compute_fk(&local_rot, &local_trans, &mut model_rot, &mut model_pos);
            }

            // Левая рука: L_SHOULDER -> L_ELBOW -> L_WRIST
            solve_two_bone_ik(
                bone::L_SHOULDER,
                bone::L_ELBOW,
                bone::L_WRIST,
                self.pose.left_hand_ik,
                self.pose.left_elbow_pole,
                assets,
                &mut local_rot,
                &local_trans,
                &mut model_rot,
                &mut model_pos,
            );
            // Правая рука: R_SHOULDER -> R_ELBOW -> R_WRIST
            solve_two_bone_ik(
                bone::R_SHOULDER,
                bone::R_ELBOW,
                bone::R_WRIST,
                self.pose.right_hand_ik,
                self.pose.right_elbow_pole,
                assets,
                &mut local_rot,
                &local_trans,
                &mut model_rot,
                &mut model_pos,
            );
            // Левая нога: L_HIP -> L_KNEE -> L_FOOT
            solve_two_bone_ik(
                bone::L_HIP,
                bone::L_KNEE,
                bone::L_FOOT,
                self.pose.left_foot_ik,
                self.pose.left_knee_pole,
                assets,
                &mut local_rot,
                &local_trans,
                &mut model_rot,
                &mut model_pos,
            );
            // Правая нога: R_HIP -> R_KNEE -> R_FOOT
            solve_two_bone_ik(
                bone::R_HIP,
                bone::R_KNEE,
                bone::R_FOOT,
                self.pose.right_foot_ik,
                self.pose.right_knee_pole,
                assets,
                &mut local_rot,
                &local_trans,
                &mut model_rot,
                &mut model_pos,
            );

            // Авто-стопа (Auto-Foot): держим стопу горизонтально относительно плоскости пола
            if self.pose.auto_foot {
                align_foot_horizontal(
                    bone::L_FOOT,
                    bone::L_TOE,
                    self.pose.left_foot_pitch_deg,
                    assets,
                    &mut local_rot,
                    &local_trans,
                    &mut model_rot,
                    &mut model_pos,
                );
                align_foot_horizontal(
                    bone::R_FOOT,
                    bone::R_TOE,
                    self.pose.right_foot_pitch_deg,
                    assets,
                    &mut local_rot,
                    &local_trans,
                    &mut model_rot,
                    &mut model_pos,
                );
            }

            // Лёгкий естественный наклон кистей от HandTag curl
            let curl_l = Quat::from_rotation_x((self.pose.left_hand_curl * 22.0).to_radians());
            let curl_r = Quat::from_rotation_x((self.pose.right_hand_curl * 22.0).to_radians());
            local_rot[bone::L_WRIST] = (local_rot[bone::L_WRIST] * curl_l).normalize();
            local_rot[bone::R_WRIST] = (local_rot[bone::R_WRIST] * curl_r).normalize();
            // The bundled rig has one terminal fingertip bone per hand (not individual digits).
            // Use it as an aggregate hand-shape control; spread is mirrored across the body.
            let finger_l = Quat::from_rotation_x((self.pose.left_hand_curl.clamp(0.0, 1.0) * 45.0).to_radians())
                * Quat::from_rotation_z(((self.pose.left_hand_spread.clamp(0.0, 1.0) - 0.5) * 28.0).to_radians());
            let finger_r = Quat::from_rotation_x((self.pose.right_hand_curl.clamp(0.0, 1.0) * 45.0).to_radians())
                * Quat::from_rotation_z(-((self.pose.right_hand_spread.clamp(0.0, 1.0) - 0.5) * 28.0).to_radians());
            local_rot[bone::L_FINGERTIP] = (local_rot[bone::L_FINGERTIP] * finger_l).normalize();
            local_rot[bone::R_FINGERTIP] = (local_rot[bone::R_FINGERTIP] * finger_r).normalize();
            compute_fk(&local_rot, &local_trans, &mut model_rot, &mut model_pos);
        }

        // 4. Накладываем пользовательские FK-вращения для всех 27 костей
        for i in 0..n_bones {
            let e = self.pose.fk_euler_deg[i];
            if e.length_squared() > 1e-6 {
                let fq = euler_xyz_deg(e);
                local_rot[i] = (local_rot[i] * fq).normalize();
            }
        }
        compute_fk(&local_rot, &local_trans, &mut model_rot, &mut model_pos);

        // 5. Вычисляем матрицы скиннинга (model_world * inv_bind) + глобальный масштаб + PositionTag
        let world_mat = self.position.world_matrix();
        let world_q = self.position.world_quat();
        let mut skin_mats = [Mat4::IDENTITY; bone::COUNT];
        let mut bone_thickness_scale = [Vec3::ONE; bone::COUNT];
        for i in 0..n_bones {
            let th = self.scale.body_thickness;
            let s = match i {
                bone::HEAD | bone::HEADSITE => Vec3::splat(self.scale.head_scale),
                bone::NECK => Vec3::new(th * 0.95, 1.0, th * 0.95),
                _ => Vec3::new(th, th, 1.0),
            };
            bone_thickness_scale[i] = s;
        }

        for i in 0..n_bones {
            self.world_bone_pos[i] = world_mat.transform_point3(model_pos[i] * g);
            self.world_bone_rot[i] = (world_q * model_rot[i]).normalize();

            let b_cur = Mat4::from_scale_rotation_translation(
                Vec3::splat(g) * bone_thickness_scale[i],
                model_rot[i],
                model_pos[i] * g,
            );
            let b_inv = Mat4::from_rotation_translation(assets.bones[i].inv_rot, assets.bones[i].inv_trans);
            skin_mats[i] = world_mat * b_cur * b_inv;
        }

        // 6. Применяем морфинг (разреженные дельты) к рабочему массиву позиций в bind-пространстве
        let vcount = assets.vertices.len();
        let mut morphed_pos: Vec<Vec3> = assets.vertices.iter().map(|v| v.pos).collect();
        for (m_idx, target) in assets.morphs.iter().enumerate() {
            let w = self.morph.weights.get(m_idx).copied().unwrap_or(0.0);
            if w.abs() < 1e-4 {
                continue;
            }
            for &(vidx, delta) in &target.deltas {
                let vi = vidx as usize;
                if self.morph.region_filter.matches_vertex(assets.vertices[vi].region) {
                    morphed_pos[vi] += delta * w;
                }
            }
        }

        // 7. CPU Linear Blend Skinning (13 231 вершина, 4 кости на вершину) + расчёт границ AABB
        let mut min_y = f32::MAX;
        let mut max_y = f32::MIN;

        for i in 0..vcount {
            let v = &assets.vertices[i];
            let p0 = morphed_pos[i];
            let n0 = v.normal;

            let mut out_p = Vec3::ZERO;
            let mut out_n = Vec3::ZERO;
            for k in 0..4 {
                let w = v.bone_weights[k];
                if w <= 1e-5 {
                    continue;
                }
                let bi = (v.bone_indices[k] as usize).min(n_bones - 1);
                let m = &skin_mats[bi];
                out_p += m.transform_point3(p0) * w;
                out_n += m.transform_vector3(n0) * w;
            }
            let out_n = out_n.normalize_or_zero();
            self.skinned_positions[i] = out_p;
            self.skinned_normals[i] = if out_n.length_squared() > 1e-6 { out_n } else { Vec3::Y };

            if out_p.y < min_y {
                min_y = out_p.y;
            }
            if out_p.y > max_y {
                max_y = out_p.y;
            }
        }

        self.min_world_y = min_y;
        self.max_world_y = max_y;

        // 8. Точный анатомический центр тяжести по декомпилированной `CenterOfGravity.Update` (`0x0040b790`):
        // массы сегментов: голова=10, торс=50, плечи=5*2, предплечья=2.5*2, кисти=1*2, бёдра=7*2, голени=5*2, стопы=2*2.
        let th2 = self.scale.body_thickness * self.scale.body_thickness;
        let head_m = 10.0 * self.scale.head_scale.powi(3);
        let torso_m = 50.0 * th2 * self.scale.torso_length;
        let uarm_m = 5.0 * th2 * self.scale.arm_length;
        let farm_m = 2.5 * th2 * self.scale.arm_length;
        let hand_m = 1.0 * th2;
        let thigh_m = 7.0 * th2 * self.scale.leg_length;
        let shin_m = 5.0 * th2 * self.scale.leg_length;
        let foot_m = 2.0 * th2;

        let seg = |a: usize, b: usize, frac: f32| {
            self.world_bone_pos[a].lerp(self.world_bone_pos[b], frac)
        };
        let torso_c = (self.world_bone_pos[bone::SPINE1]
            + self.world_bone_pos[bone::SPINE2]
            + self.world_bone_pos[bone::SPINE3]
            + self.world_bone_pos[bone::SPINE4])
            * 0.25;
        let total_m = head_m + torso_m + 2.0 * (uarm_m + farm_m + hand_m + thigh_m + shin_m + foot_m);
        let weighted_pos = seg(bone::HEAD, bone::HEADSITE, 0.45) * head_m
            + torso_c * torso_m
            + seg(bone::L_SHOULDER, bone::L_ELBOW, 0.45) * uarm_m
            + seg(bone::R_SHOULDER, bone::R_ELBOW, 0.45) * uarm_m
            + seg(bone::L_ELBOW, bone::L_WRIST, 0.45) * farm_m
            + seg(bone::R_ELBOW, bone::R_WRIST, 0.45) * farm_m
            + seg(bone::L_WRIST, bone::L_FINGERTIP, 0.30) * hand_m
            + seg(bone::R_WRIST, bone::R_FINGERTIP, 0.30) * hand_m
            + seg(bone::L_HIP, bone::L_KNEE, 0.45) * thigh_m
            + seg(bone::R_HIP, bone::R_KNEE, 0.45) * thigh_m
            + seg(bone::L_KNEE, bone::L_FOOT, 0.45) * shin_m
            + seg(bone::R_KNEE, bone::R_FOOT, 0.45) * shin_m
            + seg(bone::L_FOOT, bone::L_TOE, 0.30) * foot_m
            + seg(bone::R_FOOT, bone::R_TOE, 0.30) * foot_m;
        let cog = weighted_pos / total_m.max(1e-5);
        self.center_of_gravity = Vec3::new(cog.x, 0.02, cog.z);
        self.dirty = false;
    }
}

/// Пересечение луча `(ro, rd)` с треугольником `(v0, v1, v2)` по алгоритму Мёллера–Трумборе (двустороннее).
fn ray_triangle_intersect(ro: Vec3, rd: Vec3, v0: Vec3, v1: Vec3, v2: Vec3) -> Option<f32> {
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let h = rd.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-6 {
        return None;
    }
    let f = 1.0 / a;
    let s = ro - v0;
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = f * rd.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * e2.dot(q);
    if t > 0.1 { Some(t) } else { None }
}

/// Вспомогательная функция: строит кватернион из углов Эйлера `(pitch X, yaw Y, roll Z)` в градусах.
fn euler_xyz_deg(deg: Vec3) -> Quat {
    Quat::from_euler_yxz(
        deg.y.to_radians(),
        deg.x.to_radians(),
        deg.z.to_radians(),
    )
}

/// Накладывает поворот в пространстве модели `world_delta` поверх текущей локальной ориентации кости `idx`.
fn apply_world_delta_to_local(
    idx: usize,
    world_delta: Quat,
    assets: &StudioAssets,
    local_rot: &mut [Quat; bone::COUNT],
    model_rot: &[Quat; bone::COUNT],
) {
    let p = assets.bones[idx].parent;
    let parent_rot = if p < 0 {
        Quat::IDENTITY
    } else {
        model_rot[p as usize]
    };
    let desired_world = (world_delta * model_rot[idx]).normalize();
    local_rot[idx] = (parent_rot.inverse() * desired_world).normalize();
}

/// Пересчитывает только цепочку предков/потомков (полный FK — 27 итераций, < 1 мкс).
fn recompute_fk_all(
    assets: &StudioAssets,
    local_rot: &[Quat; bone::COUNT],
    local_trans: &[Vec3; bone::COUNT],
    model_rot: &mut [Quat; bone::COUNT],
    model_pos: &mut [Vec3; bone::COUNT],
) {
    for i in 0..bone::COUNT {
        let p = assets.bones[i].parent;
        if p < 0 {
            model_rot[i] = local_rot[i].normalize();
            model_pos[i] = local_trans[i];
        } else {
            let pu = p as usize;
            model_rot[i] = (model_rot[pu] * local_rot[i]).normalize();
            model_pos[i] = model_pos[pu] + model_rot[pu] * local_trans[i];
        }
    }
}

/// Аналитический 2-костный IK-решатель (закон косинусов + pole-вектор направления сгиба).
///
/// # Математические гарантии
/// - Расстояние до цели ограничивается интервалом `[|L1 - L2| + 0.08, L1 + L2 - 0.08]`,
///   исключая вырождение и `NaN` при полном выпрямлении или схлопывании конечности.
/// - Сохраняет естественную ось скручивания плеча/бедра через минимальный поворот дуги (`from_rotation_arc`).
#[allow(clippy::too_many_arguments)]
fn solve_two_bone_ik(
    root_b: usize,
    mid_b: usize,
    end_b: usize,
    target: Vec3,
    pole: Vec3,
    assets: &StudioAssets,
    local_rot: &mut [Quat; bone::COUNT],
    local_trans: &[Vec3; bone::COUNT],
    model_rot: &mut [Quat; bone::COUNT],
    model_pos: &mut [Vec3; bone::COUNT],
) {
    let a = model_pos[root_b];
    let b0 = model_pos[mid_b];
    let c0 = model_pos[end_b];
    let l1 = (b0 - a).length().max(0.5);
    let l2 = (c0 - b0).length().max(0.5);

    let to_target = target - a;
    let raw_dist = to_target.length();
    if raw_dist < 1e-4 {
        return;
    }
    let dir = to_target / raw_dist;
    let min_d = (l1 - l2).abs() + 0.08;
    let max_d = (l1 + l2) - 0.08;
    let d = raw_dist.clamp(min_d, max_d);

    // Косинус угла при корневом суставе (теорема косинусов)
    let cos_a = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();

    // Ортогонализуем вектор pole относительно оси A -> Target
    let pole_vec = pole - a;
    let mut bend_dir = pole_vec - dir * pole_vec.dot(dir);
    if bend_dir.length_squared() < 1e-5 {
        bend_dir = dir.cross(Vec3::Y);
        if bend_dir.length_squared() < 1e-5 {
            bend_dir = Vec3::Z;
        }
    }
    bend_dir = bend_dir.normalize();

    // Искомые позиции среднего (локоть/колено) и конечного (кисть/стопа) суставов
    let desired_b = a + (dir * cos_a + bend_dir * sin_a) * l1;
    let desired_c = a + dir * d;

    // Шаг 1: доворачиваем верхнюю кость (root_b -> mid_b)
    let cur_dir1 = (model_pos[mid_b] - a).normalize_or_zero();
    let des_dir1 = (desired_b - a).normalize_or_zero();
    if cur_dir1.length_squared() > 1e-5 && des_dir1.length_squared() > 1e-5 {
        let q1 = Quat::from_rotation_arc(cur_dir1, des_dir1);
        apply_world_delta_to_local(root_b, q1, assets, local_rot, model_rot);
        recompute_fk_all(assets, local_rot, local_trans, model_rot, model_pos);
    }

    // Шаг 2: доворачиваем нижнюю кость (mid_b -> end_b)
    let b_now = model_pos[mid_b];
    let cur_dir2 = (model_pos[end_b] - b_now).normalize_or_zero();
    let des_dir2 = (desired_c - b_now).normalize_or_zero();
    if cur_dir2.length_squared() > 1e-5 && des_dir2.length_squared() > 1e-5 {
        let q2 = Quat::from_rotation_arc(cur_dir2, des_dir2);
        apply_world_delta_to_local(mid_b, q2, assets, local_rot, model_rot);
        recompute_fk_all(assets, local_rot, local_trans, model_rot, model_pos);
    }
}

/// Выравнивает стопу (`foot_b -> toe_b`) параллельно полу с учётом пользовательского наклона `pitch_deg`.
#[allow(clippy::too_many_arguments)]
fn align_foot_horizontal(
    foot_b: usize,
    toe_b: usize,
    pitch_deg: f32,
    assets: &StudioAssets,
    local_rot: &mut [Quat; bone::COUNT],
    local_trans: &[Vec3; bone::COUNT],
    model_rot: &mut [Quat; bone::COUNT],
    model_pos: &mut [Vec3; bone::COUNT],
) {
    let cur = (model_pos[toe_b] - model_pos[foot_b]).normalize_or_zero();
    let mut flat = Vec3::new(cur.x, 0.0, cur.z);
    if flat.length_squared() < 1e-5 {
        flat = Vec3::Z;
    } else {
        flat = flat.normalize();
    }
    let pitch = pitch_deg.to_radians();
    let target_dir = (flat * pitch.cos() + Vec3::Y * pitch.sin()).normalize();
    if cur.length_squared() > 1e-5 {
        let q = Quat::from_rotation_arc(cur, target_dir);
        apply_world_delta_to_local(foot_b, q, assets, local_rot, model_rot);
        recompute_fk_all(assets, local_rot, local_trans, model_rot, model_pos);
    }
}

#[cfg(test)]
mod mirror_tests {
    use super::{bone, PosePreset, PoseState};
    use crate::math3d::Vec3;

    #[test]
    fn right_to_left_mirrors_fk_bones_and_hand_controls() {
        let mut pose = PoseState::from_preset(PosePreset::Standing);
        pose.fk_euler_deg[bone::R_WRIST] = Vec3::new(12.0, 23.0, -34.0);
        pose.right_hand_curl = 0.87;
        pose.right_hand_spread = 0.64;
        pose.mirror_right_to_left();

        assert_eq!(pose.fk_euler_deg[bone::L_WRIST], Vec3::new(12.0, -23.0, 34.0));
        assert_eq!(pose.left_hand_curl, 0.87);
        assert_eq!(pose.left_hand_spread, 0.64);
    }
}

#[cfg(test)]
mod swap_tests {
    use super::{bone, PosePreset, PoseState};
    use crate::math3d::Vec3;

    #[test]
    fn side_swap_includes_fk_hand_and_foot_controls() {
        let mut pose = PoseState::from_preset(PosePreset::Standing);
        pose.fk_euler_deg[bone::L_WRIST] = Vec3::new(10.0, 20.0, 30.0);
        pose.fk_euler_deg[bone::R_WRIST] = Vec3::new(-5.0, 15.0, -25.0);
        pose.left_hand_curl = 0.1;
        pose.right_hand_curl = 0.9;
        pose.left_hand_spread = 0.2;
        pose.right_hand_spread = 0.8;
        pose.left_foot_pitch_deg = -12.0;
        pose.right_foot_pitch_deg = 33.0;
        pose.swap_left_right();

        assert_eq!(pose.fk_euler_deg[bone::L_WRIST], Vec3::new(-5.0, -15.0, 25.0));
        assert_eq!(pose.fk_euler_deg[bone::R_WRIST], Vec3::new(10.0, -20.0, -30.0));
        assert_eq!((pose.left_hand_curl, pose.right_hand_curl), (0.9, 0.1));
        assert_eq!((pose.left_hand_spread, pose.right_hand_spread), (0.8, 0.2));
        assert_eq!((pose.left_foot_pitch_deg, pose.right_foot_pitch_deg), (33.0, -12.0));
    }

    #[test]
    fn articulated_hand_skinning_and_synthesis_work() {
        let assets = crate::assets::StudioAssets::load_embedded();
        let (p_open, n_open) = super::skin_hand_mesh(&assets.hand, &super::HandPoseState::from_preset(super::HandPreset::Open), false);
        let (p_fist, _) = super::skin_hand_mesh(&assets.hand, &super::HandPoseState::from_preset(super::HandPreset::Fist), false);
        assert_eq!(p_open.len(), assets.hand.vertices.len());
        assert_eq!(n_open.len(), assets.hand.vertices.len());
        let max_delta = p_open.iter().zip(p_fist.iter()).map(|(a, b)| a.distance(*b)).fold(0.0_f32, f32::max);
        assert!(max_delta > 1.5, "fist curl must visibly deform fingers (delta={max_delta})");

        let mut model = super::DollModel::new(1, "SynthTest", &assets);
        model.apply_model_synthesis(1.0, 1.0, &assets);
        assert!(model.scale.height_cm > 175.0);
        model.apply_model_synthesis(0.0, 1.0, &assets);
        assert!(model.scale.height_cm < 145.0);
    }
}
