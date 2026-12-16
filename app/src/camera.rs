//! Система 3D-камер, перспективных проекций и композиционных направляющих DesignDoll.
//!
//! # Параметры из оригинала (`DesignDoll.CameraTagData`, `Interface.IniSettings`)
//! - `WorkingCameraFOV = 26.0°`, `_len = 135.7071`, `_angleW = 30.0°`, `_angleH = 10.0°`.
//! - `_eye = (0.0, 41.19678, 0.0)`, `View_near = 5.0`, `View_far = 15000.0`.
//! - Чувствительность: `MouseRotW = 0.1`, `MouseRotH = 0.1`, `MouseScale = 0.1`, `MouseTrans = 0.1`.
//! - Типы проекций (`PerspectiveType`): `Normal`, `Orthographic`, `Fake`, `Real`, `Lens`.
//! - Направляющие (`Guides`): `None`, `RuleOfThirds`, `Cross`, `GoldenRatio`, `GoldenTriangles`.
//!
//! # История багов и анти-паттернов
//! - **Анти-паттерн**: несовпадение системы координат между `macroquad::camera::Camera3D` и
//!   собственной функцией `world_to_screen` / `screen_to_ray` при рендеринге внутри под-вьюпорта
//!   (sub-viewport с отступами от левой/правой панелей).
//!   Решение: обе проекции строятся через единые матрицы `view_matrix()` и `projection_matrix(aspect)`
//!   с явной передачей прямоугольника вьюпорта `Rect`.

use crate::math3d::{Mat4, Vec2, Vec3, Vec4, ViewportRect};

/// Тип перспективной проекции, соответствующий `DesignDoll.CameraTagData+PerspectiveType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerspectiveType {
    /// Обычная перспективная проекция (pinhole camera).
    Normal = 0,
    /// Параллельная (ортографическая) проекция без перспективных искажений.
    Orthographic = 1,
    /// Усиленная («ложная») художественная перспектива (динамический FOV).
    Fake = 2,
    /// Естественная («реальная») перспектива по умолчанию в DesignDoll.
    Real = 3,
    /// Широкоугольная / объективная перспектива («рыбий глаз» / усиленный угол).
    Lens = 4,
}

impl PerspectiveType {
    /// Русское название типа проекции для UI.
    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Orthographic => "Ortho",
            Self::Fake => "Fake",
            Self::Real => "Real",
            Self::Lens => "Lens",
        }
    }

    /// Полный список режимов в порядке DesignDoll.
    pub const ALL: [Self; 5] = [
        Self::Normal,
        Self::Orthographic,
        Self::Fake,
        Self::Real,
        Self::Lens,
    ];
}

/// Тип композиционных направляющих в окне «Вид с камеры».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuidesMode {
    None = 0,
    RuleOfThirds = 1,
    Cross = 2,
    GoldenRatio = 3,
    GoldenTriangles = 4,
}

impl GuidesMode {
    pub fn label_ru(self) -> &'static str {
        match self {
            Self::None => "Нет",
            Self::RuleOfThirds => "Трети",
            Self::Cross => "Крест",
            Self::GoldenRatio => "Золото",
            Self::GoldenTriangles => "Треуг.",
        }
    }

    pub const ALL: [Self; 5] = [
        Self::None,
        Self::RuleOfThirds,
        Self::Cross,
        Self::GoldenRatio,
        Self::GoldenTriangles,
    ];
}

/// Полное состояние орбитальной камеры (используется как для 3D-вида, так и для списка камер Camera View).
#[derive(Debug, Clone)]
pub struct CameraState {
    /// Название камеры (например, `"Camera 1"`).
    pub name: String,
    /// Расстояние от камеры до точки фокуса `_eye` (по умолчанию `135.7071`).
    pub len: f32,
    /// Горизонтальный угол орбиты в градусах (`0°` = строго спереди `+Z`, по умолчанию `30°`).
    pub angle_w: f32,
    /// Вертикальный угол подъёма в градусах (`-89°..+89°`, по умолчанию `10°`).
    pub angle_h: f32,
    /// Точка фокусировки камеры в мировых координатах (по умолчанию `(0, 41.19678, 0)`).
    pub eye: Vec3,
    /// Вертикальный угол обзора FOV в градусах (`5°..120°`, по умолчанию `26°`).
    pub fov: f32,
    /// Крен камеры вокруг оси взгляда в градусах (активен в Виде с камеры, по умолчанию `0°`).
    pub roll: f32,
    /// Тип перспективы.
    pub perspective: PerspectiveType,
    /// Коэффициент усиления для Fake/Lens перспектив (из `CameraTagData`).
    pub fake_pers_strength: f32,
    /// Режим композиционных направляющих.
    pub guides: GuidesMode,
    /// Прозрачность направляющих (`0.0..1.0`, по умолчанию `0.5`).
    pub guides_opacity: f32,
    /// Блокировка изменений камеры (для Camera View).
    pub locked: bool,
}

impl CameraState {
    /// Вычисляет стартовую дистанцию камеры по декомпилированной формуле `Camera.AppStartCameraLenApply` (`0x0043590c`):
    /// `len = 40.0 / sin(radians(fov / 2.0))` (при `fov = 26°` даёт `177.816` ед.).
    pub fn app_start_len(fov_deg: f32) -> f32 {
        let half_rad = (fov_deg.clamp(5.0, 120.0) * 0.5).to_radians();
        40.0 / half_rad.sin().max(0.05)
    }

    /// Создаёт камеру с декомпилированными параметрами `CameraTagData..ctor` (`0x0043a878`) и `AppStartCameraLenApply` (`0x0043590c`).
    pub fn default_design_doll(name: impl Into<String>) -> Self {
        let fov = 26.0;
        Self {
            name: name.into(),
            len: Self::app_start_len(fov),
            angle_w: 24.0,
            angle_h: 10.0,
            eye: Vec3::new(0.0, 41.19678, 0.0),
            fov,
            roll: 0.0,
            perspective: PerspectiveType::Real,
            fake_pers_strength: 1.0,
            guides: GuidesMode::RuleOfThirds,
            guides_opacity: 0.5,
            locked: false,
        }
    }

    /// Создаёт рабочую 3D-камеру (`angleW=30°`, `angleH=10°`, `FOV=26°`, `len=177.816` из `0x0043590c`).
    pub fn default_working() -> Self {
        let fov = 26.0;
        Self {
            name: "3D Вид".to_string(),
            len: Self::app_start_len(fov),
            angle_w: 30.0,
            angle_h: 10.0,
            eye: Vec3::new(0.0, 41.19678, 0.0),
            fov,
            roll: 0.0,
            perspective: PerspectiveType::Normal,
            fake_pers_strength: 1.0,
            guides: GuidesMode::None,
            guides_opacity: 0.5,
            locked: false,
        }
    }

    /// Возвращает позицию камеры в мировых координатах из сферических параметров `(len, angle_w, angle_h, eye)`.
    ///
    /// # Инварианты
    /// - При `angle_w = 0, angle_h = 0` камера находится строго на `+Z` перед лицом модели (`eye + (0, 0, len)`).
    /// - Угол `angle_h` ограничен `[-89°, +89°]` во избежание вырождения вектора `up`.
    pub fn position(&self) -> Vec3 {
        let w = self.angle_w.to_radians();
        let h = self.angle_h.clamp(-89.0, 89.0).to_radians();
        let cos_h = h.cos();
        let offset = Vec3::new(w.sin() * cos_h, h.sin(), w.cos() * cos_h) * self.len;
        self.eye + offset
    }

    /// Возвращает ортонормированный базис камеры `(right, up, forward)` с учётом крена `roll`.
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let pos = self.position();
        let forward = (self.eye - pos).normalize_or_zero();
        let world_up = Vec3::Y;
        let mut right = forward.cross(world_up).normalize_or_zero();
        if right.length_squared() < 1e-6 {
            right = Vec3::X;
        }
        let mut up = right.cross(forward).normalize_or_zero();
        if self.roll.abs() > 1e-4 {
            let r = self.roll.to_radians();
            let (s, c) = r.sin_cos();
            let new_right = right * c + up * s;
            let new_up = -right * s + up * c;
            right = new_right.normalize();
            up = new_up.normalize();
        }
        (right, up, forward)
    }

    /// Эффективный вертикальный FOV (в радианах) согласно `CustomCamera.DrawReady` (`0x00415400`).
    /// В режиме `Lens` используется `_LensPers_Range = 80.0°` (IL_02d1).
    pub fn effective_fov_rad(&self) -> f32 {
        let base_deg = match self.perspective {
            PerspectiveType::Normal | PerspectiveType::Orthographic | PerspectiveType::Real => self.fov,
            PerspectiveType::Fake => (self.fov * (1.0 + 0.45 * self.fake_pers_strength)).clamp(5.0, 130.0),
            PerspectiveType::Lens => 80.0,
        };
        base_deg.clamp(5.0, 135.0).to_radians()
    }

    /// Строит правостороннюю матрицу вида `View` (`Mat4::look_at_rh`), эквивалентную `Camera.DrawReady` (`0x00433c74`).
    pub fn view_matrix(&self) -> Mat4 {
        let pos = self.position();
        let (_, up, _) = self.basis();
        Mat4::look_at_rh(pos, self.eye, up)
    }

    /// Строит матрицу проекции `Projection` по декомпилированным `Camera.DrawReady` (`0x00433c74`)
    /// и `CustomCamera.DrawReady` (`0x00415400`):
    /// - Perspective: `View_near = 5.0`, `View_far = 15000.0`.
    /// - Orthographic: `near = 0.001`, `far = 15000.0`, масштаб высоты согласован с `len` (`2*R = 80`).
    pub fn projection_matrix(&self, aspect: f32, mirror_x: bool) -> Mat4 {
        let aspect = aspect.max(0.05);
        let far = 15000.0_f32;
        let mut proj = match self.perspective {
            PerspectiveType::Orthographic => {
                // В оригинале `CreateOrthographic(len * aspect, len, 0.001, View_far)` (0x00433c74 IL_0253)
                // с `len = 80` для R=40; при переключении из персп. масштабируем по sin(fov/2)
                let ortho_h = (self.len * 2.0 * (self.fov.clamp(5.0, 120.0).to_radians() * 0.5).sin()).max(10.0);
                let half_h = ortho_h * 0.5;
                let half_w = half_h * aspect;
                Mat4::orthographic_rh_gl(-half_w, half_w, -half_h, half_h, 0.001, far)
            }
            _ => Mat4::perspective_rh_gl(self.effective_fov_rad(), aspect, 5.0, far),
        };
        if mirror_x {
            proj = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) * proj;
        }
        proj
    }

    /// Проецирует мировую 3D-точку в экранные координаты внутри `viewport`.
    /// Возвращает `Some((screen_pos, ndc_depth))` если точка перед ближней плоскостью камеры.
    pub fn world_to_screen(&self, world: Vec3, viewport: ViewportRect, mirror_x: bool) -> Option<(Vec2, f32)> {
        let aspect = (viewport.w / viewport.h.max(1.0)).max(0.05);
        let vp = self.projection_matrix(aspect, mirror_x) * self.view_matrix();
        let clip = vp * world.extend(1.0);
        if clip.w <= 0.001 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        if ndc.z < -1.0 || ndc.z > 1.0 {
            return None;
        }
        let sx = viewport.x + (ndc.x * 0.5 + 0.5) * viewport.w;
        let sy = viewport.y + (0.5 - ndc.y * 0.5) * viewport.h;
        Some((Vec2::new(sx, sy), ndc.z))
    }

    /// Строит мировой луч `(origin, direction)` из экранной точки `screen` внутри `viewport`.
    pub fn screen_to_ray(&self, screen: Vec2, viewport: ViewportRect, mirror_x: bool) -> (Vec3, Vec3) {
        let aspect = (viewport.w / viewport.h.max(1.0)).max(0.05);
        let nx = ((screen.x - viewport.x) / viewport.w.max(1.0)) * 2.0 - 1.0;
        let ny = 1.0 - ((screen.y - viewport.y) / viewport.h.max(1.0)) * 2.0;
        let inv_vp = (self.projection_matrix(aspect, mirror_x) * self.view_matrix()).inverse();
        let p_near = inv_vp * Vec4::new(nx, ny, -1.0, 1.0);
        let p_far = inv_vp * Vec4::new(nx, ny, 1.0, 1.0);
        let o = p_near.truncate() / p_near.w.max(1e-6);
        let f = p_far.truncate() / p_far.w.max(1e-6);
        (o, (f - o).normalize_or_zero())
    }

    /// Пересекает экранный луч с плоскостью, проходящей через `plane_point` перпендикулярно взгляду камеры.
    /// Используется для перетаскивания IK-контроллеров в 3D-сцене (`PoseToolActionType::ScreenMove`).
    pub fn drag_on_view_plane(&self, screen: Vec2, viewport: ViewportRect, plane_point: Vec3, mirror_x: bool) -> Option<Vec3> {
        let (ro, rd) = self.screen_to_ray(screen, viewport, mirror_x);
        let (_, _, forward) = self.basis();
        let denom = rd.dot(forward);
        if denom.abs() < 1e-5 {
            return None;
        }
        let t = (plane_point - ro).dot(forward) / denom;
        if t <= 0.0 {
            return None;
        }
        Some(ro + rd * t)
    }

    /// Вращает камеру по орбите по точной декомпилированной формуле `Camera.MoveUpdate` (`0x00433f90`)
    /// и `Camera.Rot` (`0x00434d78`):
    /// - `dAngleW = -360 * (dx / 1280) * 13 * MouseRotW(0.1)`
    /// - `dAngleH = +180 * (dy / 760) * 13 * MouseRotH(0.1)`
    /// - `angleW ∈ [-180°, 180°]`, `angleH ∈ [-89°, 89°]`.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        if self.locked {
            return;
        }
        const MOUSE_ROT_W: f32 = 0.1;
        const MOUSE_ROT_H: f32 = 0.1;
        let mut w = self.angle_w - 360.0 * (dx / 1280.0) * 13.0 * MOUSE_ROT_W;
        if w > 180.0 {
            w -= 360.0;
        }
        if w < -180.0 {
            w += 360.0;
        }
        self.angle_w = (w * 10.0).round() * 0.1;
        let h = (self.angle_h + 180.0 * (dy / 760.0) * 13.0 * MOUSE_ROT_H).clamp(-89.0, 89.0);
        self.angle_h = (h * 10.0).round() * 0.1;
    }

    /// Панорамирует фокус камеры параллельно экранной плоскости (`Camera.MoveUpdate` `0x00433f90`, `MouseTrans = 0.1`).
    pub fn pan(&mut self, dx: f32, dy: f32) {
        if self.locked {
            return;
        }
        let (right, up, _) = self.basis();
        let scale = 0.1 * (self.len / 135.7071).clamp(0.25, 4.0);
        self.eye -= right * (dx * scale);
        self.eye += up * (dy * scale);
    }

    /// Приближает или отдаляет камеру по декомпилированной формуле `Camera.Zoom` (`0x00434e20`):
    /// `fov_scale = max(0.5, 1.0 / tan(radians(fov)))`, `len = max(12.0, len - delta * 40 * fov_scale * MouseScale(0.1))`.
    pub fn zoom(&mut self, delta: f32) {
        if self.locked {
            return;
        }
        let fov_scale = match self.perspective {
            PerspectiveType::Normal | PerspectiveType::Real => {
                (1.0 / self.fov.clamp(5.0, 120.0).to_radians().tan()).max(0.5)
            }
            _ => 1.0,
        };
        let step = delta * 40.0 * fov_scale * 0.1;
        self.len = (self.len - step).clamp(12.0, 900.0);
    }

    /// Применяет стандартный пресет ракурса (Фронт, Спина, Слева, Справа, Сверху, Снизу).
    pub fn set_preset_view(&mut self, angle_w: f32, angle_h: f32) {
        if self.locked {
            return;
        }
        self.angle_w = angle_w;
        self.angle_h = angle_h;
    }

    /// Копирует параметры ракурса из другой камеры (с сохранением собственного имени и настроек направляющих).
    pub fn copy_view_from(&mut self, other: &CameraState, copy_roll_and_pers: bool) {
        if self.locked {
            return;
        }
        self.len = other.len;
        self.angle_w = other.angle_w;
        self.angle_h = other.angle_h;
        self.eye = other.eye;
        self.fov = other.fov;
        if copy_roll_and_pers {
            self.roll = other.roll;
            self.perspective = other.perspective;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CameraState, PerspectiveType};
    use crate::math3d::{Vec3, ViewportRect};

    #[test]
    fn camera_projection_and_drag_plane_round_trip_all_modes() {
        let viewport = ViewportRect::new(37.0, 19.0, 1280.0, 720.0);
        for perspective in PerspectiveType::ALL {
            let mut camera = CameraState::default_working();
            camera.perspective = perspective;
            camera.fov = 52.0;
            let (right, up, _) = camera.basis();
            let target = camera.eye + right * 12.0 + up * 5.0;
            let (screen, _) = camera
                .world_to_screen(target, viewport, false)
                .expect("target in front of camera should project");
            let restored = camera
                .drag_on_view_plane(screen, viewport, camera.eye, false)
                .expect("center view plane should intersect the screen ray");
            assert!((restored - target).length() < 0.02, "projection round trip failed for {perspective:?}");
        }
    }

    #[test]
    fn fov_limits_produce_finite_projection_matrices() {
        let mut camera = CameraState::default_working();
        for fov in [5.0, 120.0] {
            camera.fov = fov;
            for perspective in PerspectiveType::ALL {
                camera.perspective = perspective;
                let projection = camera.projection_matrix(16.0 / 9.0, false);
                let point = projection * Vec3::new(1.0, 2.0, -3.0).extend(1.0);
                assert!(point.x.is_finite() && point.y.is_finite() && point.z.is_finite() && point.w.is_finite());
            }
        }
    }
}
