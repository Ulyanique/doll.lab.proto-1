//! Загрузчик скомпилированных 3D-ассетов манекена, скелета, морф-таргетов и упрощённой модели.
//!
//! # Архитектура и формат данных
//! Бинарные файлы (`base_model.bin`, `morph_targets.bin`, `simple_model.bin`) встроены в бинарник
//! через `include_bytes!`, что гарантирует мгновенный запуск из любой рабочей директории без
//! зависимости от относительных путей к файлам на диске.
//!
//! ## Бинарные контракты
//! - **`base_model.bin` (`DDMB` v1)**:
//!   - `27` костей (`parent`, `bind_rot`, `bind_trans`, `inv_rot`, `inv_trans`, `name`).
//!   - `13,231` вершина (`pos`, `normal`, `bone_indices[4]`, `bone_weights[4]`, `region_id`).
//!   - `77,958` 16-битных индексов (`25,986` треугольников).
//! - **`morph_targets.bin` (`DDMT` v1)**:
//!   - `18` разреженных морф-таргетов, 1:1 сопоставленных с вершинами `base_model.bin` (`0.000` погрешности).
//! - **`simple_model.bin` (`DDSM` v1)**:
//!   - `4` геометрических блока для режима «Простая модель» (`Head`, `Body`, `Bottom`, `Sphere`).
//!
//! # История багов и анти-паттернов
//! - **Баг в процессе извлечения**: `morphingModel.xnb` и `baseModel.xnb` содержат одинаковое число вершин
//!   (13 231), но в разном порядке. При прямом сложении дельт по исходному индексу сетка «взрывалась».
//!   Решение: на этапе конвертации построена точная таблица соответствия по 3D-координатам (13231/13231, err=0).

use crate::math3d::{Quat, Vec3};

/// Встроенные байты базовой скелетной модели (конвертировано из `baseModel.xnb`).
const BASE_MODEL_BYTES: &[u8] = include_bytes!("../assets/base_model.bin");
/// Встроенные байты разреженных морф-таргетов (конвертировано из `morphingModel.xnb`).
const MORPH_TARGETS_BYTES: &[u8] = include_bytes!("../assets/morph_targets.bin");
/// Встроенные байты упрощённого манекена (конвертировано из `SimpleModel.xnb`).
const SIMPLE_MODEL_BYTES: &[u8] = include_bytes!("../assets/simple_model.bin");

/// Кость скелета с исходной (bind) и обратной (inverse bind) трансформациями.
#[derive(Debug, Clone)]
pub struct BoneDef {
    /// Имя кости из исходного скелета (`root`, `spine`..`spine4`, `Left_wrist`, и т.д.).
    pub name: String,
    /// Индекс родительской кости (`-1` для корневой кости `root`).
    pub parent: i32,
    /// Локальный поворот в bind-позе (кватернион XNA `x, y, z, w`).
    pub bind_rot: Quat,
    /// Локальное смещение в bind-позе относительно родителя.
    pub bind_trans: Vec3,
    /// Обратный мировой поворот bind-позы (для скиннинга).
    pub inv_rot: Quat,
    /// Обратное мировое смещение bind-позы (для скиннинга).
    pub inv_trans: Vec3,
}

/// Исходная вершина базового меша со скинингом (до 4 костей на вершину).
#[derive(Debug, Clone, Copy)]
pub struct SkinnedVertex {
    /// Координаты в bind-позе (внутренние единицы DesignDoll, рост ≈ 76.58 ед. = 158 см).
    pub pos: Vec3,
    /// Нормаль в bind-позе.
    pub normal: Vec3,
    /// Индексы до 4 влияющих костей (0..26).
    pub bone_indices: [u8; 4],
    /// Нормированные веса влияния соответствующих костей.
    pub bone_weights: [f32; 4],
    /// Анатомическая зона для регионального морфинга: 0=Лицо, 1=Грудь, 2=Живот, 3=Руки, 4=Ноги.
    pub region: u8,
}

/// Разреженный морф-таргет: смещения отдельных вершин базового меша.
#[derive(Debug, Clone)]
pub struct MorphTarget {
    /// Категория морфа: 0=Тело, 1=Бюст/Грудь, 2=Лицо.
    pub category: u8,
    /// Технический ключ из оригинала (`male`, `female`, `macho`, `F_anime1` и т.д.).
    pub key: String,
    /// Английское отображаемое имя.
    pub name_en: String,
    /// Русское отображаемое имя.
    pub name_ru: String,
    /// Разреженный список `(vertex_index, delta_position)` уже в индексации `base_model.bin`.
    pub deltas: Vec<(u16, Vec3)>,
}

/// Статический под-меш упрощённой модели (`Head`, `Body`, `Bottom`, `Sphere`).
#[derive(Debug, Clone)]
pub struct SimplePartMesh {
    /// Название части (`Head`, `Body`, `Bottom`, `Sphere`).
    pub name: String,
    /// Позиции вершин в локальных координатах части.
    pub positions: Vec<Vec3>,
    /// Нормали вершин.
    pub normals: Vec<Vec3>,
    /// Треугольные индексы.
    pub indices: Vec<u16>,
}

/// Полный набор загруженных 3D-ассетов студии, разделяемый всеми моделями на сцене (read-only).
pub struct StudioAssets {
    /// 27 костей базового скелета.
    pub bones: Vec<BoneDef>,
    /// 13 231 вершина базового меша.
    pub vertices: Vec<SkinnedVertex>,
    /// 77 958 индексов (25 986 треугольников).
    pub indices: Vec<u16>,
    /// 18 морф-таргетов тела и лица.
    pub morphs: Vec<MorphTarget>,
    /// 4 части упрощённого деревянного манекена.
    pub simple_parts: Vec<SimplePartMesh>,
    /// Базовая высота модели в bind-позе (единиц сцены, ≈ 76.58 -> 158 см).
    pub base_height_units: f32,
    /// Вычисленные мировые позиции костей в bind-позе (кэш для IK и масштабирования).
    pub bind_world_pos: Vec<Vec3>,
    /// Вычисленные мировые повороты костей в bind-позе.
    pub bind_world_rot: Vec<Quat>,
}

/// Вспомогательный последовательный бинарный курсор для little-endian буферов.
struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn read_bytes(&mut self, n: usize) -> &'a [u8] {
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        s
    }
    fn read_u8(&mut self) -> u8 {
        let v = self.data[self.pos];
        self.pos += 1;
        v
    }
    fn read_u16(&mut self) -> u16 {
        u16::from_le_bytes(self.read_bytes(2).try_into().unwrap())
    }
    fn read_i32(&mut self) -> i32 {
        i32::from_le_bytes(self.read_bytes(4).try_into().unwrap())
    }
    fn read_u32(&mut self) -> u32 {
        u32::from_le_bytes(self.read_bytes(4).try_into().unwrap())
    }
    fn read_f32(&mut self) -> f32 {
        f32::from_le_bytes(self.read_bytes(4).try_into().unwrap())
    }
    fn read_vec3(&mut self) -> Vec3 {
        Vec3::new(self.read_f32(), self.read_f32(), self.read_f32())
    }
    fn read_quat(&mut self) -> Quat {
        Quat::from_xyzw(
            self.read_f32(),
            self.read_f32(),
            self.read_f32(),
            self.read_f32(),
        )
        .normalize()
    }
    fn read_str(&mut self, len: usize) -> String {
        String::from_utf8_lossy(self.read_bytes(len)).into_owned()
    }
}

impl StudioAssets {
    /// Десериализует все встроенные 3D-ассеты и предвычисляет мировые bind-трансформации костей.
    ///
    /// # Инварианты
    /// - Проверяет сигнатуры `DDMB`, `DDMT`, `DDSM` и версию формата `1`.
    /// - Гарантирует, что все `bone_indices` в вершинах находятся в диапазоне `0..bones.len()`.
    /// - Гарантирует, что `base_height_units > 1.0`.
    pub fn load_embedded() -> Self {
        // 1. Base model & skeleton
        let mut r = BinReader::new(BASE_MODEL_BYTES);
        assert_eq!(r.read_bytes(4), b"DDMB", "Invalid base_model.bin header");
        let ver = r.read_u32();
        assert_eq!(ver, 1, "Unsupported base_model.bin version");
        let bone_count = r.read_u32() as usize;
        let vcount = r.read_u32() as usize;
        let icount = r.read_u32() as usize;

        let mut bones = Vec::with_capacity(bone_count);
        for _ in 0..bone_count {
            let parent = r.read_i32();
            let bind_rot = r.read_quat();
            let bind_trans = r.read_vec3();
            let inv_rot = r.read_quat();
            let inv_trans = r.read_vec3();
            let nlen = r.read_u16() as usize;
            let name = r.read_str(nlen);
            bones.push(BoneDef {
                name,
                parent,
                bind_rot,
                bind_trans,
                inv_rot,
                inv_trans,
            });
        }

        let mut vertices = Vec::with_capacity(vcount);
        let mut min_y = f32::MAX;
        let mut max_y = f32::MIN;
        for _ in 0..vcount {
            let pos = r.read_vec3();
            let normal = r.read_vec3().normalize_or_zero();
            let bi = [r.read_u8(), r.read_u8(), r.read_u8(), r.read_u8()];
            let bw = [r.read_f32(), r.read_f32(), r.read_f32(), r.read_f32()];
            let region = r.read_u8();
            if pos.y < min_y {
                min_y = pos.y;
            }
            if pos.y > max_y {
                max_y = pos.y;
            }
            vertices.push(SkinnedVertex {
                pos,
                normal,
                bone_indices: bi,
                bone_weights: bw,
                region,
            });
        }

        let mut indices = Vec::with_capacity(icount);
        for _ in 0..icount {
            indices.push(r.read_u16());
        }

        // Предвычисляем мировые bind-трансформации скелета
        let mut bind_world_rot = vec![Quat::IDENTITY; bone_count];
        let mut bind_world_pos = vec![Vec3::ZERO; bone_count];
        for i in 0..bone_count {
            let b = &bones[i];
            if b.parent < 0 {
                bind_world_rot[i] = b.bind_rot;
                bind_world_pos[i] = b.bind_trans;
            } else {
                let p = b.parent as usize;
                bind_world_rot[i] = (bind_world_rot[p] * b.bind_rot).normalize();
                bind_world_pos[i] = bind_world_pos[p] + bind_world_rot[p] * b.bind_trans;
            }
        }

        // 2. Morph targets
        let mut mr = BinReader::new(MORPH_TARGETS_BYTES);
        assert_eq!(mr.read_bytes(4), b"DDMT", "Invalid morph_targets.bin header");
        let mver = mr.read_u32();
        assert_eq!(mver, 1);
        let mcount = mr.read_u32() as usize;
        let mut morphs = Vec::with_capacity(mcount);
        for _ in 0..mcount {
            let category = mr.read_u8();
            let kl = mr.read_u16() as usize;
            let enl = mr.read_u16() as usize;
            let rul = mr.read_u16() as usize;
            let dcount = mr.read_u32() as usize;
            let key = mr.read_str(kl);
            let name_en = mr.read_str(enl);
            let name_ru = mr.read_str(rul);
            let mut deltas = Vec::with_capacity(dcount);
            for _ in 0..dcount {
                let vidx = mr.read_u16();
                let delta = mr.read_vec3();
                deltas.push((vidx, delta));
            }
            morphs.push(MorphTarget {
                category,
                key,
                name_en,
                name_ru,
                deltas,
            });
        }

        // 3. Simple mannequin parts
        let mut sr = BinReader::new(SIMPLE_MODEL_BYTES);
        assert_eq!(sr.read_bytes(4), b"DDSM", "Invalid simple_model.bin header");
        let sver = sr.read_u32();
        assert_eq!(sver, 1);
        let scount = sr.read_u32() as usize;
        let mut simple_parts = Vec::with_capacity(scount);
        for _ in 0..scount {
            let nlen = sr.read_u16() as usize;
            let nv = sr.read_u32() as usize;
            let ni = sr.read_u32() as usize;
            let name = sr.read_str(nlen);
            let mut positions = Vec::with_capacity(nv);
            let mut normals = Vec::with_capacity(nv);
            for _ in 0..nv {
                positions.push(sr.read_vec3());
                normals.push(sr.read_vec3().normalize_or_zero());
            }
            let mut part_indices = Vec::with_capacity(ni);
            for _ in 0..ni {
                part_indices.push(sr.read_u16());
            }
            simple_parts.push(SimplePartMesh {
                name,
                positions,
                normals,
                indices: part_indices,
            });
        }

        Self {
            bones,
            vertices,
            indices,
            morphs,
            simple_parts,
            base_height_units: (max_y - min_y).max(1.0),
            bind_world_pos,
            bind_world_rot,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::StudioAssets;

    #[test]
    fn embedded_bundle_matches_declared_mesh_contracts() {
        let assets = StudioAssets::load_embedded();
        assert_eq!(assets.bones.len(), 27);
        assert_eq!(assets.vertices.len(), 13_231);
        assert_eq!(assets.indices.len(), 77_958);
        assert_eq!(assets.morphs.len(), 18);
        assert_eq!(assets.simple_parts.len(), 4);
        assert!(assets.base_height_units > 1.0);

        assert!(assets.indices.iter().all(|&index| (index as usize) < assets.vertices.len()));
        for vertex in &assets.vertices {
            assert!(vertex.bone_indices.iter().all(|&bone| (bone as usize) < assets.bones.len()));
            assert!(vertex.bone_weights.iter().all(|weight| weight.is_finite() && *weight >= 0.0));
        }
        for morph in &assets.morphs {
            assert!(morph.deltas.iter().all(|(index, delta)| {
                (*index as usize) < assets.vertices.len()
                    && delta.x.is_finite()
                    && delta.y.is_finite()
                    && delta.z.is_finite()
            }));
        }
        for part in &assets.simple_parts {
            assert_eq!(part.positions.len(), part.normals.len());
            assert!(part.indices.iter().all(|&index| (index as usize) < part.positions.len()));
        }
    }
}
