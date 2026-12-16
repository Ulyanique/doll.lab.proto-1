//! Аппаратный 3D-рендерер на OpenGL 3.3 (`glow` внутри `egui_glow::CallbackFn`).
//!
//! # Архитектура рендеринга
//! - **Шейдер студийного освещения (`MESH_FRAG_SHADER`)**: попиксельный перенос модели
//!   `DesignDoll.EffectSetting` (`BaseColor`, `ShadowColor`, `LightLenColor`, `CameraLenColor`,
//!   `RIM_Intensity/Size/Color`, `Specular_Intensity/Size/Color`, `EdgeIntensity/Width/Color`, `AO_Intensity`)
//!   плюс режим силуэта (`Silhouette`).
//! - **Шейдер линий и плоских элементов (`LINE_FRAG_SHADER`)**: сетка пола, центр тяжести,
//!   кривая позвоночника, рёбра коробок и костный скелет (`BoneModelMode`).
//! - **Аппаратный Z-буфер**: `gl.clear(DEPTH_BUFFER_BIT)` внутри `gl.scissor` гарантирует идеальную
//!   сортировку глубины независимо в главном 3D-вьюпорте и в окне «Вид с камеры».
//! - **Режим скриншота**: встроенная утилита чтения всего OpenGL framebuffer (`gl.read_pixels`)
//!   позволяет сохранять точный PNG-снимок окна даже когда окно находится позади других окон на Windows.
//!
//! # История багов и анти-паттернов
//! - **Анти-паттерн**: забыть отключить `DEPTH_TEST` или `CULL_FACE` перед возвратом управления `egui_glow`
//!   — это ломает отрисовку последующих 2D-виджетов egui.
//!   Решение: перед выходом из `render_viewport` всегда восстанавливаются `disable(DEPTH_TEST)`,
//!   `disable(CULL_FACE)`, `polygon_mode(FRONT_AND_BACK, FILL)`, `bind_vertex_array(None)`, `use_program(None)`.

use crate::assets::StudioAssets;
use crate::camera::CameraState;
use crate::math3d::{Mat4, Quat, Vec3};
use crate::rig::{bone, DollModel, VisibilityMode};
use crate::scene::{BoxObject, MaterialPreset, RenderMode, SceneState, SelectedObject};
use glow::HasContext;

/// Соединения костей и цвета для режима `BoneSkeleton` (точно из `Interface.IniSettings.BoneModelSettingText`).
const BONE_MODEL_SEGMENTS: &[(usize, usize, [f32; 3])] = &[
    (bone::SPINE4, bone::R_SHOULDER, [1.0, 0.0, 0.0]),
    (bone::SPINE4, bone::L_SHOULDER, [1.0, 0.33, 0.0]),
    (bone::R_SHOULDER, bone::R_ELBOW, [1.0, 0.67, 0.0]),
    (bone::R_ELBOW, bone::R_WRIST, [1.0, 1.0, 0.0]),
    (bone::L_SHOULDER, bone::L_ELBOW, [0.67, 1.0, 0.0]),
    (bone::L_ELBOW, bone::L_WRIST, [0.33, 1.0, 0.0]),
    (bone::SPINE, bone::R_HIP, [0.0, 1.0, 0.0]),
    (bone::R_HIP, bone::R_KNEE, [0.0, 1.0, 0.33]),
    (bone::R_KNEE, bone::R_FOOT, [0.0, 1.0, 0.67]),
    (bone::SPINE, bone::L_HIP, [0.0, 1.0, 1.0]),
    (bone::L_HIP, bone::L_KNEE, [0.0, 0.67, 1.0]),
    (bone::L_KNEE, bone::L_FOOT, [0.0, 0.33, 1.0]),
    (bone::ROOT, bone::SPINE2, [0.0, 0.0, 1.0]),
    (bone::SPINE2, bone::SPINE4, [0.33, 0.0, 1.0]),
    (bone::SPINE4, bone::NECK, [0.67, 0.0, 1.0]),
    (bone::NECK, bone::HEAD, [1.0, 0.0, 1.0]),
    (bone::HEAD, bone::HEADSITE, [1.0, 0.0, 0.67]),
    (bone::L_WRIST, bone::L_FINGERTIP, [0.16, 0.86, 0.47]),
    (bone::R_WRIST, bone::R_FINGERTIP, [1.0, 0.86, 0.16]),
    (bone::L_FOOT, bone::L_TOE, [0.0, 0.55, 1.0]),
    (bone::R_FOOT, bone::R_TOE, [0.0, 0.86, 0.55]),
];

const MESH_VERT_SHADER: &str = r#"#version 330 core
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_normal;

uniform mat4 u_vp;

out vec3 v_world_pos;
out vec3 v_normal;

void main() {
    v_world_pos = a_pos;
    v_normal = a_normal;
    gl_Position = u_vp * vec4(a_pos, 1.0);
}
"#;

const MESH_FRAG_SHADER: &str = r#"#version 330 core
in vec3 v_world_pos;
in vec3 v_normal;

uniform vec3 u_cam_pos;
uniform vec3 u_light_dir;
uniform vec3 u_base_color;
uniform vec3 u_light_len_color;
uniform vec3 u_cam_len_color;
uniform vec3 u_shadow_color;
uniform vec3 u_rim_color;
uniform float u_rim_intensity;
uniform float u_rim_size;
uniform vec3 u_spec_color;
uniform float u_spec_intensity;
uniform float u_spec_size;
uniform vec3 u_edge_color;
uniform float u_edge_intensity;
uniform float u_edge_width;
uniform float u_ao_intensity;
uniform float u_dim;
uniform float u_alpha;
uniform int u_silhouette;
uniform int u_wire_override;

out vec4 f_color;

void main() {
    if (u_wire_override == 1) {
        f_color = vec4(u_edge_color, u_alpha);
        return;
    }
    if (u_silhouette == 1) {
        f_color = vec4(0.085, 0.095, 0.115, u_alpha);
        return;
    }

    vec3 N = normalize(v_normal);
    vec3 L = normalize(u_light_dir);
    vec3 V = normalize(u_cam_pos - v_world_pos);
    vec3 fillL = normalize(vec3(-L.x * 0.65, 0.35, -L.z * 0.65));

    float ndotl_raw = dot(N, L);
    float half_lambert = clamp(ndotl_raw * 0.5 + 0.5, 0.0, 1.0);
    float diff_ramp = smoothstep(0.18, 0.88, half_lambert);

    float fill = clamp(dot(N, fillL) * 0.5 + 0.5, 0.0, 1.0) * 0.16;
    float hemi_ao = 1.0 - u_ao_intensity * 0.24 * clamp(0.5 - 0.5 * N.y, 0.0, 1.0);

    vec3 rgb = mix(u_shadow_color, u_base_color, diff_ramp) * hemi_ao;
    rgb = mix(rgb, u_light_len_color, clamp(max(ndotl_raw, 0.0) * 0.22, 0.0, 0.25));
    rgb += u_cam_len_color * fill;

    float ndotv = clamp(abs(dot(N, V)), 0.0, 1.0);
    float fresnel = 1.0 - ndotv;

    float rim_pow = 1.6 + (1.0 - clamp(u_rim_size, 0.05, 0.99)) * 3.5;
    float rim_mask = pow(fresnel, rim_pow) * (0.35 + 0.65 * half_lambert);
    rgb += u_rim_color * (rim_mask * u_rim_intensity * 0.55);

    vec3 H = normalize(L + V);
    float spec_pow = 8.0 + (1.0 - clamp(u_spec_size, 0.05, 0.99)) * 72.0;
    float spec = pow(max(dot(N, H), 0.0), spec_pow) * u_spec_intensity * 0.48;
    rgb += u_spec_color * spec;

    float edge_pow = 2.4 + (1.0 - clamp(u_edge_width, 0.05, 0.99)) * 4.0;
    float edge = pow(fresnel, edge_pow) * u_edge_intensity * 0.72;
    rgb = mix(rgb, u_edge_color, clamp(edge, 0.0, 0.75));

    rgb = clamp(rgb * u_dim, 0.0, 1.0);
    f_color = vec4(rgb, u_alpha);
}
"#;

const LINE_VERT_SHADER: &str = r#"#version 330 core
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec4 a_col;

uniform mat4 u_vp;
out vec4 v_col;

void main() {
    v_col = a_col;
    gl_Position = u_vp * vec4(a_pos, 1.0);
}
"#;

const LINE_FRAG_SHADER: &str = r#"#version 330 core
in vec4 v_col;
out vec4 f_color;

void main() {
    f_color = v_col;
}
"#;

const BG_VERT_SHADER: &str = r#"#version 330 core
out vec2 v_uv;
void main() {
    vec2 pos[3] = vec2[3](vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    gl_Position = vec4(pos[gl_VertexID], 0.999, 1.0);
    v_uv = pos[gl_VertexID] * 0.5 + 0.5;
}
"#;

const BG_FRAG_SHADER: &str = r#"#version 330 core
in vec2 v_uv;
uniform int u_white_bg;
out vec4 f_color;

void main() {
    if (u_white_bg == 1) {
        f_color = vec4(0.98, 0.98, 0.99, 1.0);
        return;
    }
    // Exact DesignDoll radial studio backdrop: MainViewBackGroundColor1..3
    vec2 d = (v_uv - vec2(0.5, 0.54)) * vec2(1.12, 1.35);
    float r = clamp(length(d) / 0.78, 0.0, 1.0);
    vec3 c1 = vec3(162.0/255.0, 159.0/255.0, 155.0/255.0);
    vec3 c2 = vec3(49.0/255.0, 52.0/255.0, 57.0/255.0);
    vec3 c3 = vec3(14.0/255.0, 16.0/255.0, 20.0/255.0);
    vec3 col = (r < 0.55) ? mix(c1, c2, r / 0.55) : mix(c2, c3, (r - 0.55) / 0.45);
    f_color = vec4(col, 1.0);
}
"#;

/// Вершина для 3D-меша (позиция + нормаль, 24 байта).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct MeshVertex {
    pos: [f32; 3],
    normal: [f32; 3],
}

/// Вершина для цветных 3D-линий и теней (позиция + RGBA, 28 байт).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ColorVertex {
    pos: [f32; 3],
    col: [f32; 4],
}

/// Подготовленный пакет данных одного кадра 3D-вьюпорта (передаётся в `egui_glow::CallbackFn`).
pub struct ViewportDrawPacket {
    pub vp: Mat4,
    pub cam_pos: Vec3,
    pub light_dir: Vec3,
    pub white_bg: bool,
    pub silhouette: bool,
    pub material: MaterialPreset,
    pub meshes: Vec<DrawMeshItem>,
    pub shadow_tris: Vec<ColorVertex>,
    pub lines: Vec<ColorVertex>,
}

/// Один 3D-меш (модель, часть манекена или коробка) в пакете отрисовки.
pub struct DrawMeshItem {
    pub vertices: Vec<MeshVertex>,
    pub indices: Vec<u16>,
    pub override_base_color: Option<Vec3>,
    pub dim: f32,
    pub alpha: f32,
    pub is_wire_only: bool,
    pub draw_wire_overlay: bool,
}

/// Ресурсы OpenGL 3.3, живущие в течение всей работы приложения.
pub struct GlStudioRenderer {
    bg_prog: glow::Program,
    bg_vao: glow::VertexArray,

    mesh_prog: glow::Program,
    mesh_vao: glow::VertexArray,
    mesh_vbo: glow::Buffer,
    mesh_ebo: glow::Buffer,

    line_prog: glow::Program,
    line_vao: glow::VertexArray,
    line_vbo: glow::Buffer,
}

impl GlStudioRenderer {
    /// Компилирует GLSL-шейдеры и создаёт VAO/VBO/EBO в контексте OpenGL.
    pub unsafe fn new(gl: &glow::Context) -> Self {
        let bg_prog = compile_program(gl, BG_VERT_SHADER, BG_FRAG_SHADER);
        let bg_vao = gl.create_vertex_array().expect("bg_vao");

        let mesh_prog = compile_program(gl, MESH_VERT_SHADER, MESH_FRAG_SHADER);
        let mesh_vao = gl.create_vertex_array().expect("mesh_vao");
        let mesh_vbo = gl.create_buffer().expect("mesh_vbo");
        let mesh_ebo = gl.create_buffer().expect("mesh_ebo");
        gl.bind_vertex_array(Some(mesh_vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(mesh_vbo));
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(mesh_ebo));
        let stride = std::mem::size_of::<MeshVertex>() as i32;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 12);

        let line_prog = compile_program(gl, LINE_VERT_SHADER, LINE_FRAG_SHADER);
        let line_vao = gl.create_vertex_array().expect("line_vao");
        let line_vbo = gl.create_buffer().expect("line_vbo");
        gl.bind_vertex_array(Some(line_vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(line_vbo));
        let lstride = std::mem::size_of::<ColorVertex>() as i32;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, lstride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 4, glow::FLOAT, false, lstride, 12);

        gl.bind_vertex_array(None);

        Self {
            bg_prog,
            bg_vao,
            mesh_prog,
            mesh_vao,
            mesh_vbo,
            mesh_ebo,
            line_prog,
            line_vao,
            line_vbo,
        }
    }

    /// Выполняет аппаратную отрисовку `ViewportDrawPacket` внутри текущего `glViewport` и `glScissor`.
    pub unsafe fn paint(&self, gl: &glow::Context, pkt: &ViewportDrawPacket) {
        // 1. Студийный градиентный или белый фон (без записи глубины)
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::CULL_FACE);
        gl.use_program(Some(self.bg_prog));
        if let Some(loc) = gl.get_uniform_location(self.bg_prog, "u_white_bg") {
            gl.uniform_1_i32(Some(&loc), if pkt.white_bg { 1 } else { 0 });
        }
        gl.bind_vertex_array(Some(self.bg_vao));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);

        // 2. Очищаем Z-буфер строго внутри scissor-области текущего вьюпорта
        gl.enable(glow::DEPTH_TEST);
        gl.depth_func(glow::LESS);
        gl.clear(glow::DEPTH_BUFFER_BIT);
        gl.enable(glow::BLEND);
        gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);

        let vp_arr = pkt.vp.to_cols_array();

        // 3. Рисуем линии пола, центр тяжести, спину и кости
        if !pkt.lines.is_empty() {
            gl.use_program(Some(self.line_prog));
            if let Some(loc) = gl.get_uniform_location(self.line_prog, "u_vp") {
                gl.uniform_matrix_4_f32_slice(Some(&loc), false, &vp_arr);
            }
            gl.bind_vertex_array(Some(self.line_vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.line_vbo));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytemuck::cast_slice(&pkt.lines),
                glow::STREAM_DRAW,
            );
            gl.draw_arrays(glow::LINES, 0, pkt.lines.len() as i32);
        }

        // 4. Рисуем мягкие полупрозрачные тени на полу (без записи в Z-буфер)
        if !pkt.shadow_tris.is_empty() {
            gl.depth_mask(false);
            gl.use_program(Some(self.line_prog));
            if let Some(loc) = gl.get_uniform_location(self.line_prog, "u_vp") {
                gl.uniform_matrix_4_f32_slice(Some(&loc), false, &vp_arr);
            }
            gl.bind_vertex_array(Some(self.line_vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.line_vbo));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytemuck::cast_slice(&pkt.shadow_tris),
                glow::STREAM_DRAW,
            );
            gl.draw_arrays(glow::TRIANGLES, 0, pkt.shadow_tris.len() as i32);
            gl.depth_mask(true);
        }

        // 5. Рисуем 3D-меши (фигуры, манекены, коробки) через студийный шейдер
        gl.use_program(Some(self.mesh_prog));
        set_mat4(gl, self.mesh_prog, "u_vp", &vp_arr);
        set_vec3(gl, self.mesh_prog, "u_cam_pos", pkt.cam_pos);
        set_vec3(gl, self.mesh_prog, "u_light_dir", pkt.light_dir);
        let m = &pkt.material;
        set_vec3(gl, self.mesh_prog, "u_light_len_color", m.light_len_color);
        set_vec3(gl, self.mesh_prog, "u_cam_len_color", m.camera_len_color);
        set_vec3(gl, self.mesh_prog, "u_shadow_color", m.shadow_color);
        set_vec3(gl, self.mesh_prog, "u_rim_color", m.rim_color);
        set_f32(gl, self.mesh_prog, "u_rim_intensity", m.rim_intensity);
        set_f32(gl, self.mesh_prog, "u_rim_size", m.rim_size);
        set_vec3(gl, self.mesh_prog, "u_spec_color", m.specular_color);
        set_f32(gl, self.mesh_prog, "u_spec_intensity", m.specular_intensity);
        set_f32(gl, self.mesh_prog, "u_spec_size", m.specular_size);
        set_vec3(gl, self.mesh_prog, "u_edge_color", m.edge_color);
        set_f32(gl, self.mesh_prog, "u_edge_intensity", m.edge_intensity);
        set_f32(gl, self.mesh_prog, "u_edge_width", m.edge_width);
        set_f32(gl, self.mesh_prog, "u_ao_intensity", m.ao_intensity);
        set_i32(gl, self.mesh_prog, "u_silhouette", if pkt.silhouette { 1 } else { 0 });

        gl.bind_vertex_array(Some(self.mesh_vao));
        for item in &pkt.meshes {
            if item.vertices.is_empty() || item.indices.is_empty() {
                continue;
            }
            let base = item.override_base_color.unwrap_or(m.base_color);
            set_vec3(gl, self.mesh_prog, "u_base_color", base);
            set_f32(gl, self.mesh_prog, "u_dim", item.dim);
            set_f32(gl, self.mesh_prog, "u_alpha", item.alpha);

            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.mesh_vbo));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytemuck::cast_slice(&item.vertices),
                glow::STREAM_DRAW,
            );
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.mesh_ebo));
            gl.buffer_data_u8_slice(
                glow::ELEMENT_ARRAY_BUFFER,
                bytemuck::cast_slice(&item.indices),
                glow::STREAM_DRAW,
            );

            if item.is_wire_only {
                let wcol = if pkt.white_bg { Vec3::splat(0.18) } else { Vec3::new(0.84, 0.88, 0.96) };
                set_vec3(gl, self.mesh_prog, "u_edge_color", wcol);
                set_i32(gl, self.mesh_prog, "u_wire_override", 1);
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
                gl.draw_elements(glow::TRIANGLES, item.indices.len() as i32, glow::UNSIGNED_SHORT, 0);
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            } else {
                set_i32(gl, self.mesh_prog, "u_wire_override", 0);
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
                gl.draw_elements(glow::TRIANGLES, item.indices.len() as i32, glow::UNSIGNED_SHORT, 0);

                if item.draw_wire_overlay && !pkt.silhouette {
                    gl.enable(glow::POLYGON_OFFSET_LINE);
                    gl.polygon_offset(-1.0, -1.0);
                    set_vec3(gl, self.mesh_prog, "u_edge_color", Vec3::new(0.12, 0.14, 0.18));
                    set_f32(gl, self.mesh_prog, "u_alpha", 0.35);
                    set_i32(gl, self.mesh_prog, "u_wire_override", 1);
                    gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
                    gl.draw_elements(glow::TRIANGLES, item.indices.len() as i32, glow::UNSIGNED_SHORT, 0);
                    gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
                    gl.disable(glow::POLYGON_OFFSET_LINE);
                }
            }
        }

        // 6. Восстанавливаем чистое состояние OpenGL для последующей отрисовки egui
        gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::CULL_FACE);
        gl.bind_vertex_array(None);
        gl.use_program(None);
    }

    /// Отрисовывает чистый финальный кадр (без UI и маркеров) в offscreen OpenGL FBO и сохраняет PNG.
    pub unsafe fn render_offscreen_png(
        &self,
        gl: &glow::Context,
        pkt: &ViewportDrawPacket,
        width: u32,
        height: u32,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let fbo = gl.create_framebuffer().map_err(|e| format!("fbo: {e}"))?;
        let color_tex = gl.create_texture().map_err(|e| format!("tex: {e}"))?;
        let depth_rb = gl.create_renderbuffer().map_err(|e| format!("rb: {e}"))?;

        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.bind_texture(glow::TEXTURE_2D, Some(color_tex));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            width as i32,
            height as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(color_tex),
            0,
        );

        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth_rb));
        gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH_COMPONENT24, width as i32, height as i32);
        gl.framebuffer_renderbuffer(
            glow::FRAMEBUFFER,
            glow::DEPTH_ATTACHMENT,
            glow::RENDERBUFFER,
            Some(depth_rb),
        );

        let mut prev_vp = [0i32; 4];
        gl.get_parameter_i32_slice(glow::VIEWPORT, &mut prev_vp);
        let scissor_was = gl.is_enabled(glow::SCISSOR_TEST);
        gl.disable(glow::SCISSOR_TEST);
        gl.viewport(0, 0, width as i32, height as i32);

        self.paint(gl, pkt);

        let mut buf = vec![0u8; (width as usize) * (height as usize) * 4];
        gl.finish();
        gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
        gl.read_pixels(
            0,
            0,
            width as i32,
            height as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut buf)),
        );

        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.viewport(prev_vp[0], prev_vp[1], prev_vp[2], prev_vp[3]);
        if scissor_was {
            gl.enable(glow::SCISSOR_TEST);
        }
        gl.delete_renderbuffer(depth_rb);
        gl.delete_texture(color_tex);
        gl.delete_framebuffer(fbo);

        crate::platform::save_rgba_gl_png(path, width, height, &buf)
    }
}

/// Строит полный пакет 3D-геометрии кадра (`ViewportDrawPacket`) для заданного вьюпорта и камеры.
pub fn build_draw_packet(
    scene: &SceneState,
    assets: &StudioAssets,
    cam: &CameraState,
    aspect: f32,
    is_main_view: bool,
) -> ViewportDrawPacket {
    let vp = cam.projection_matrix(aspect, scene.mirror_view) * cam.view_matrix();
    let mut lines = Vec::with_capacity(512);
    let mut shadow_tris = Vec::with_capacity(192);
    let mut meshes = Vec::with_capacity(scene.models.len() + scene.boxes.len() + 4);

    // 1. Перспективная сетка пола (`GroundGridSize=30`, `GroundGridCount=40`)
    if scene.draw_ground {
        append_ground_grid(&mut lines, scene.white_background);
    }

    // 2. Мягкие тени под моделями
    if scene.draw_shadow {
        for m in &scene.models {
            if m.visibility != VisibilityMode::Hidden {
                append_model_shadow(&mut shadow_tris, m, scene.light_dir, scene.white_background);
            }
        }
    }

    // 3. Вспомогательные 3D-коробки (BoxTag) и импортированные/ручные 3D-пропы
    let sel_model_ref = scene.selected_model();
    if scene.draw_boxes {
        for (bi, bx) in scene.boxes.iter().enumerate() {
            if bx.visibility != VisibilityMode::Hidden {
                let is_sel = scene.selected == SelectedObject::Box(bi);
                append_box_mesh_and_edges(&mut meshes, &mut lines, bx, is_sel, sel_model_ref);
            }
        }
        for prop in &scene.props {
            if !prop.visible || prop.positions.is_empty() {
                continue;
            }
            let wm = prop.world_matrix(sel_model_ref);
            let mut verts = Vec::with_capacity(prop.positions.len());
            for (p, n) in prop.positions.iter().zip(prop.normals.iter()) {
                let wp = wm.transform_point3(*p);
                let wn = wm.transform_vector3(*n).normalize_or_zero();
                verts.push(MeshVertex {
                    pos: wp.to_array(),
                    normal: wn.to_array(),
                });
            }
            meshes.push(DrawMeshItem {
                vertices: verts,
                indices: prop.indices.clone(),
                override_base_color: Some(prop.color),
                dim: 1.0,
                alpha: 1.0,
                is_wire_only: scene.render_mode == RenderMode::Wireframe,
                draw_wire_overlay: false,
            });
        }
    }

    // 4. Модели сцены
    let sel_mi = scene.selected_model_index();
    for (mi, model) in scene.models.iter().enumerate() {
        if model.visibility == VisibilityMode::Hidden {
            continue;
        }
        let is_selected = sel_mi == Some(mi) || scene.models.len() == 1;
        let dim = if is_selected { 1.0 } else { 0.65 };
        let alpha = match model.visibility {
            VisibilityMode::Visible => 1.0,
            VisibilityMode::Alpha => 0.32,
            VisibilityMode::Hidden => 0.0,
        };

        match scene.render_mode {
            RenderMode::High | RenderMode::HighWire | RenderMode::Wireframe => {
                let mut verts = Vec::with_capacity(model.skinned_positions.len());
                for (p, n) in model.skinned_positions.iter().zip(model.skinned_normals.iter()) {
                    verts.push(MeshVertex {
                        pos: p.to_array(),
                        normal: n.to_array(),
                    });
                }
                meshes.push(DrawMeshItem {
                    vertices: verts,
                    indices: assets.indices.clone(),
                    override_base_color: model.custom_color,
                    dim,
                    alpha,
                    is_wire_only: scene.render_mode == RenderMode::Wireframe,
                    draw_wire_overlay: scene.render_mode == RenderMode::HighWire,
                });
            }
            RenderMode::SimpleMannequin => {
                append_simple_mannequin(&mut meshes, model, assets, dim, alpha);
            }
            RenderMode::BoneSkeleton => {
                append_bone_skeleton(&mut meshes, &mut lines, model);
            }
        }

        // Центр тяжести (`CenterOfGravity`) и линия позвоночника (`SpineHelper`)
        if is_main_view && scene.draw_cog {
            append_cog_marker(&mut lines, model.center_of_gravity);
        }
        if is_main_view && scene.draw_spine_helper && is_selected {
            append_spine_helper(&mut lines, model);
        }

        // Штрихи SketchTag, привязанные к костям модели (видны и в 3D Виде, и в Виде с камеры!)
        for stroke in &model.sketch_strokes {
            let col = [stroke.color.x, stroke.color.y, stroke.color.z, 1.0];
            for seg in stroke.points.windows(2) {
                let a = model.sketch_point_to_world(seg[0]);
                let b = model.sketch_point_to_world(seg[1]);
                push_line(&mut lines, a, b, col);
            }
        }

        // 3D-гизмо (PositionTag — оси XYZ; PoseTag FK — RGB-кольца вращения на выбранной кости)
        if is_main_view && is_selected && scene.draw_controllers {
            match scene.active_tag {
                crate::scene::ActiveTag::Position => {
                    append_position_gizmo(&mut lines, model.position.position + Vec3::new(0.0, 2.0, 0.0), 18.0);
                }
                crate::scene::ActiveTag::Pose if scene.pose_edit_mode == crate::scene::PoseEditMode::FkBones => {
                    let bi = scene.selected_fk_bone.min(bone::COUNT - 1);
                    append_fk_rotation_gizmo(&mut lines, model.world_bone_pos[bi], model.world_bone_rot[bi], 8.5);
                }
                _ => {}
            }
        }
    }

    ViewportDrawPacket {
        vp,
        cam_pos: cam.position(),
        light_dir: scene.light_dir,
        white_bg: scene.white_background,
        silhouette: scene.silhouette_mode,
        material: scene.active_material().clone(),
        meshes,
        shadow_tris,
        lines,
    }
}

/// Строит 3D-пакет для живого интерактивного предпросмотра 22-костной кисти `handModel.xnb` в `HandTag`.
pub fn build_hand_preview_packet(scene: &SceneState, assets: &StudioAssets, aspect: f32) -> ViewportDrawPacket {
    let hand_pose = scene
        .selected_model()
        .map(|m| if scene.hand_preview_left { m.pose.left_hand } else { m.pose.right_hand })
        .unwrap_or_default();
    let (positions, normals) = crate::rig::skin_hand_mesh(&assets.hand, &hand_pose, scene.hand_preview_left);
    let mut verts = Vec::with_capacity(positions.len());
    for (p, n) in positions.iter().zip(normals.iter()) {
        verts.push(MeshVertex {
            pos: p.to_array(),
            normal: n.to_array(),
        });
    }
    let mut cam = CameraState::default_design_doll("HandPreview");
    cam.eye = Vec3::ZERO;
    cam.len = 22.0;
    cam.fov = 30.0;
    cam.angle_w = scene.hand_preview_yaw;
    cam.angle_h = scene.hand_preview_pitch.clamp(-80.0, 80.0);
    cam.perspective = crate::camera::PerspectiveType::Normal;

    let vp = cam.projection_matrix(aspect, false) * cam.view_matrix();
    ViewportDrawPacket {
        vp,
        cam_pos: cam.position(),
        light_dir: scene.light_dir,
        white_bg: scene.white_background,
        silhouette: false,
        material: scene.active_material().clone(),
        meshes: vec![DrawMeshItem {
            vertices: verts,
            indices: assets.hand.indices.clone(),
            override_base_color: None,
            dim: 1.0,
            alpha: 1.0,
            is_wire_only: false,
            draw_wire_overlay: false,
        }],
        shadow_tris: Vec::new(),
        lines: Vec::new(),
    }
}

/// Рисует RGB-манипулятор осей перемещения `PositionTag` (X=красный, Y=зелёный, Z=синий).
fn append_position_gizmo(lines: &mut Vec<ColorVertex>, origin: Vec3, len: f32) {
    let axes = [
        (Vec3::X, [0.95, 0.28, 0.28, 0.95]),
        (Vec3::Y, [0.30, 0.90, 0.40, 0.95]),
        (Vec3::Z, [0.32, 0.62, 1.00, 0.95]),
    ];
    for (axis, col) in axes {
        let tip = origin + axis * len;
        push_line(lines, origin, tip, col);
        let side = if axis.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let perp = axis.cross(side).normalize();
        push_line(lines, tip, tip - axis * 2.6 + perp * 1.1, col);
        push_line(lines, tip, tip - axis * 2.6 - perp * 1.1, col);
    }
}

/// Рисует 3 ортогональных кольца вращения FK-манипулятора вокруг выбранного сустава (`FKmanipulator`).
fn append_fk_rotation_gizmo(lines: &mut Vec<ColorVertex>, center: Vec3, rot: Quat, radius: f32) {
    let segs = 28;
    let rings = [
        (Vec3::Y, Vec3::Z, [0.95, 0.30, 0.30, 0.85]), // X-axis ring
        (Vec3::X, Vec3::Z, [0.30, 0.90, 0.42, 0.85]), // Y-axis ring
        (Vec3::X, Vec3::Y, [0.34, 0.62, 1.00, 0.85]), // Z-axis ring
    ];
    for (u_l, v_l, col) in rings {
        let u = rot * u_l;
        let v = rot * v_l;
        for i in 0..segs {
            let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
            let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
            let p0 = center + (u * a0.cos() + v * a0.sin()) * radius;
            let p1 = center + (u * a1.cos() + v * a1.sin()) * radius;
            push_line(lines, p0, p1, col);
        }
    }
}

fn push_line(lines: &mut Vec<ColorVertex>, a: Vec3, b: Vec3, col: [f32; 4]) {
    lines.push(ColorVertex { pos: a.to_array(), col });
    lines.push(ColorVertex { pos: b.to_array(), col });
}

/// Сетка пола по декомпилированной `Ground.Init` (`0x0043c1b4`):
/// `groundUnit = 30.0 / 2.0632 = 14.5405`, `GroundGridCount = 40`, цвет `ViewBackBorderColor(225,231,240)` альфа `0.30`.
fn append_ground_grid(lines: &mut Vec<ColorVertex>, white_bg: bool) {
    let half = 20;
    let step = 30.0_f32 / 2.0632_f32;
    let extent = half as f32 * step;
    let grid_col = if white_bg {
        [0.55, 0.60, 0.68, 0.35]
    } else {
        [225.0 / 255.0, 231.0 / 255.0, 240.0 / 255.0, 0.24]
    };
    let axis_x = [0.78, 0.34, 0.34, 0.55];
    let axis_z = [0.34, 0.55, 0.85, 0.55];

    for i in -half..=half {
        let p = i as f32 * step;
        if i == 0 {
            push_line(lines, Vec3::new(-extent, 0.0, 0.0), Vec3::new(extent, 0.0, 0.0), axis_x);
            push_line(lines, Vec3::new(0.0, 0.0, -extent), Vec3::new(0.0, 0.0, extent), axis_z);
        } else {
            push_line(lines, Vec3::new(-extent, 0.0, p), Vec3::new(extent, 0.0, p), grid_col);
            push_line(lines, Vec3::new(p, 0.0, -extent), Vec3::new(p, 0.0, extent), grid_col);
        }
    }
}

fn append_model_shadow(tris: &mut Vec<ColorVertex>, model: &DollModel, light_dir: Vec3, white_bg: bool) {
    let g = model.scale.global_scale();
    let ly = light_dir.y.abs().max(0.25);
    let shift = Vec3::new(-light_dir.x / ly, 0.0, -light_dir.z / ly);
    let a_body = if white_bg { 0.16 } else { 0.25 };
    let a_foot = if white_bg { 0.28 } else { 0.38 };

    let body_c = model.center_of_gravity + shift * (9.0 * g);
    append_disc(tris, Vec3::new(body_c.x, 0.03, body_c.z), 13.0 * g, [0.04, 0.05, 0.07, a_body]);

    for &fb in &[bone::L_FOOT, bone::R_FOOT] {
        let fp = model.world_bone_pos[fb];
        let h = fp.y.max(0.0);
        let sc = Vec3::new(fp.x + shift.x * h * 0.45, 0.05, fp.z + shift.z * h * 0.45);
        append_disc(tris, sc, (5.2 + h * 0.08) * g, [0.03, 0.04, 0.06, a_foot]);
    }
}

fn append_disc(tris: &mut Vec<ColorVertex>, center: Vec3, radius: f32, col_center: [f32; 4]) {
    let segs = 20;
    let col_edge = [col_center[0], col_center[1], col_center[2], 0.0];
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
        let p0 = center + Vec3::new(a0.cos() * radius, 0.0, a0.sin() * radius);
        let p1 = center + Vec3::new(a1.cos() * radius, 0.0, a1.sin() * radius);
        tris.push(ColorVertex { pos: center.to_array(), col: col_center });
        tris.push(ColorVertex { pos: p0.to_array(), col: col_edge });
        tris.push(ColorVertex { pos: p1.to_array(), col: col_edge });
    }
}

fn append_cog_marker(lines: &mut Vec<ColorVertex>, cog: Vec3) {
    let col = [1.0, 0.68, 0.18, 0.88];
    let y = 0.08;
    for r in [1.4_f32, 3.2_f32] {
        let segs = 20;
        for i in 0..segs {
            let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
            let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
            push_line(
                lines,
                Vec3::new(cog.x + a0.cos() * r, y, cog.z + a0.sin() * r),
                Vec3::new(cog.x + a1.cos() * r, y, cog.z + a1.sin() * r),
                col,
            );
        }
    }
    push_line(lines, Vec3::new(cog.x - 4.4, y, cog.z), Vec3::new(cog.x + 4.4, y, cog.z), col);
    push_line(lines, Vec3::new(cog.x, y, cog.z - 4.4), Vec3::new(cog.x, y, cog.z + 4.4), col);
}

fn append_spine_helper(lines: &mut Vec<ColorVertex>, model: &DollModel) {
    let col = [0.38, 0.84, 1.0, 0.85];
    let chain = [
        bone::ROOT,
        bone::SPINE1,
        bone::SPINE2,
        bone::SPINE3,
        bone::SPINE4,
        bone::NECK,
        bone::HEAD,
    ];
    for w in chain.windows(2) {
        push_line(lines, model.world_bone_pos[w[0]], model.world_bone_pos[w[1]], col);
    }
}

fn append_box_mesh_and_edges(
    meshes: &mut Vec<DrawMeshItem>,
    lines: &mut Vec<ColorVertex>,
    bx: &BoxObject,
    is_selected: bool,
    model: Option<&DollModel>,
) {
    let hx = bx.size.x * 0.5;
    let hy = bx.size.y;
    let hz = bx.size.z * 0.5;
    let local_rot = Quat::from_rotation_y(bx.yaw_deg.to_radians());
    let (base_pos, base_rot) = bx
        .attachment
        .world_basis(model)
        .unwrap_or((Vec3::ZERO, Quat::IDENTITY));
    let rot = (base_rot * local_rot).normalize();
    let origin = base_pos + base_rot * bx.position;
    let xf = |p: Vec3| origin + rot * p;

    let c = [
        xf(Vec3::new(-hx, 0.0, -hz)),
        xf(Vec3::new(hx, 0.0, -hz)),
        xf(Vec3::new(hx, 0.0, hz)),
        xf(Vec3::new(-hx, 0.0, hz)),
        xf(Vec3::new(-hx, hy, -hz)),
        xf(Vec3::new(hx, hy, -hz)),
        xf(Vec3::new(hx, hy, hz)),
        xf(Vec3::new(-hx, hy, hz)),
    ];
    let faces: &[([usize; 4], Vec3)] = &[
        ([4, 5, 6, 7], Vec3::Y),
        ([0, 3, 2, 1], -Vec3::Y),
        ([3, 7, 6, 2], Vec3::Z),
        ([0, 1, 5, 4], -Vec3::Z),
        ([1, 2, 6, 5], Vec3::X),
        ([0, 4, 7, 3], -Vec3::X),
    ];
    let mut verts = Vec::with_capacity(24);
    let mut inds = Vec::with_capacity(36);
    for &(quad, nl) in faces {
        let wn = (rot * nl).normalize();
        let v0 = verts.len() as u16;
        for &ci in &quad {
            verts.push(MeshVertex { pos: c[ci].to_array(), normal: wn.to_array() });
        }
        inds.extend_from_slice(&[v0, v0 + 1, v0 + 2, v0, v0 + 2, v0 + 3]);
    }
    let col = if is_selected {
        bx.color.lerp(Vec3::new(0.86, 0.63, 0.06), 0.35)
    } else {
        bx.color
    };
    meshes.push(DrawMeshItem {
        vertices: verts,
        indices: inds,
        override_base_color: Some(col),
        dim: 1.0,
        alpha: if bx.visibility == VisibilityMode::Alpha { 0.35 } else { 1.0 },
        is_wire_only: false,
        draw_wire_overlay: false,
    });

    let ecol = if is_selected { [0.95, 0.69, 0.1, 1.0] } else { [0.15, 0.18, 0.20, 0.8] };
    for &(a, b) in &[
        (0,1),(1,2),(2,3),(3,0),(4,5),(5,6),(6,7),(7,4),(0,4),(1,5),(2,6),(3,7)
    ] {
        push_line(lines, c[a], c[b], ecol);
    }
}

fn append_simple_mannequin(
    meshes: &mut Vec<DrawMeshItem>,
    model: &DollModel,
    assets: &StudioAssets,
    dim: f32,
    alpha: f32,
) {
    let g = model.scale.global_scale();
    let placements: &[(&str, usize, Vec3, f32)] = &[
        ("Head", bone::HEAD, Vec3::new(0.0, 2.5, 0.0), 0.72 * model.scale.head_scale * g),
        ("Body", bone::SPINE3, Vec3::new(0.0, 1.0, 0.0), 0.85 * g),
        ("Bottom", bone::ROOT, Vec3::new(0.0, -1.0, 0.0), 0.82 * g),
    ];
    for &(part_name, bi, off, sc) in placements {
        if let Some(part) = assets.simple_parts.iter().find(|p| p.name == part_name) {
            let bp = model.world_bone_pos[bi];
            let br = model.world_bone_rot[bi];
            let mut verts = Vec::with_capacity(part.positions.len());
            for (p, n) in part.positions.iter().zip(part.normals.iter()) {
                let wp = bp + br * (*p * sc + off * g);
                let wn = (br * *n).normalize_or_zero();
                verts.push(MeshVertex { pos: wp.to_array(), normal: wn.to_array() });
            }
            meshes.push(DrawMeshItem {
                vertices: verts,
                indices: part.indices.clone(),
                override_base_color: model.custom_color,
                dim,
                alpha,
                is_wire_only: false,
                draw_wire_overlay: false,
            });
        }
    }

    // Конечности и суставы деревянного манекена
    let mut limb_v = Vec::new();
    let mut limb_i = Vec::new();
    let limbs = [
        (bone::L_SHOULDER, bone::L_ELBOW, 2.2, 1.7),
        (bone::L_ELBOW, bone::L_WRIST, 1.7, 1.3),
        (bone::L_WRIST, bone::L_FINGERTIP, 1.3, 0.85),
        (bone::R_SHOULDER, bone::R_ELBOW, 2.2, 1.7),
        (bone::R_ELBOW, bone::R_WRIST, 1.7, 1.3),
        (bone::R_WRIST, bone::R_FINGERTIP, 1.3, 0.85),
        (bone::L_HIP, bone::L_KNEE, 3.2, 2.2),
        (bone::L_KNEE, bone::L_FOOT, 2.2, 1.6),
        (bone::L_FOOT, bone::L_TOE, 1.6, 1.15),
        (bone::R_HIP, bone::R_KNEE, 3.2, 2.2),
        (bone::R_KNEE, bone::R_FOOT, 2.2, 1.6),
        (bone::R_FOOT, bone::R_TOE, 1.6, 1.15),
    ];
    for &(a, b, ra, rb) in &limbs {
        append_capsule_segment(
            &mut limb_v,
            &mut limb_i,
            model.world_bone_pos[a],
            model.world_bone_pos[b],
            ra * g * model.scale.body_thickness,
            rb * g * model.scale.body_thickness,
            10,
        );
    }
    meshes.push(DrawMeshItem {
        vertices: limb_v,
        indices: limb_i,
        override_base_color: model.custom_color,
        dim,
        alpha,
        is_wire_only: false,
        draw_wire_overlay: false,
    });
}

fn append_bone_skeleton(meshes: &mut Vec<DrawMeshItem>, lines: &mut Vec<ColorVertex>, model: &DollModel) {
    let g = model.scale.global_scale();
    for &(a, b, rgb) in BONE_MODEL_SEGMENTS {
        let pa = model.world_bone_pos[a];
        let pb = model.world_bone_pos[b];
        push_line(lines, pa, pb, [rgb[0], rgb[1], rgb[2], 1.0]);
        let mut v = Vec::new();
        let mut idx = Vec::new();
        append_capsule_segment(&mut v, &mut idx, pa, pb, 0.95 * g, 0.45 * g, 8);
        meshes.push(DrawMeshItem {
            vertices: v,
            indices: idx,
            override_base_color: Some(Vec3::new(rgb[0], rgb[1], rgb[2])),
            dim: 1.0,
            alpha: 1.0,
            is_wire_only: false,
            draw_wire_overlay: false,
        });
    }
}

fn append_capsule_segment(
    verts: &mut Vec<MeshVertex>,
    inds: &mut Vec<u16>,
    a: Vec3,
    b: Vec3,
    ra: f32,
    rb: f32,
    sides: usize,
) {
    let axis = b - a;
    let len = axis.length();
    if len < 1e-4 {
        return;
    }
    let dir = axis / len;
    let up = if dir.y.abs() < 0.95 { Vec3::Y } else { Vec3::X };
    let u = dir.cross(up).normalize();
    let v = dir.cross(u).normalize();
    let base_idx = verts.len() as u16;
    for s in 0..sides {
        let ang = (s as f32 / sides as f32) * std::f32::consts::TAU;
        let rad = u * ang.cos() + v * ang.sin();
        verts.push(MeshVertex { pos: (a + rad * ra).to_array(), normal: rad.to_array() });
        verts.push(MeshVertex { pos: (b + rad * rb).to_array(), normal: rad.to_array() });
    }
    for s in 0..sides {
        let i0 = base_idx + (s * 2) as u16;
        let i1 = i0 + 1;
        let i2 = base_idx + (((s + 1) % sides) * 2) as u16;
        let i3 = i2 + 1;
        inds.extend_from_slice(&[i0, i2, i1, i2, i3, i1]);
    }
}

unsafe fn compile_program(gl: &glow::Context, vert_src: &str, frag_src: &str) -> glow::Program {
    let prog = gl.create_program().expect("create_program");
    let vs = gl.create_shader(glow::VERTEX_SHADER).expect("vs");
    gl.shader_source(vs, vert_src);
    gl.compile_shader(vs);
    assert!(gl.get_shader_compile_status(vs), "VS error: {}", gl.get_shader_info_log(vs));

    let fs = gl.create_shader(glow::FRAGMENT_SHADER).expect("fs");
    gl.shader_source(fs, frag_src);
    gl.compile_shader(fs);
    assert!(gl.get_shader_compile_status(fs), "FS error: {}", gl.get_shader_info_log(fs));

    gl.attach_shader(prog, vs);
    gl.attach_shader(prog, fs);
    gl.link_program(prog);
    assert!(gl.get_program_link_status(prog), "Link error: {}", gl.get_program_info_log(prog));
    gl.detach_shader(prog, vs);
    gl.detach_shader(prog, fs);
    gl.delete_shader(vs);
    gl.delete_shader(fs);
    prog
}

unsafe fn set_mat4(gl: &glow::Context, prog: glow::Program, name: &str, val: &[f32; 16]) {
    if let Some(loc) = gl.get_uniform_location(prog, name) {
        gl.uniform_matrix_4_f32_slice(Some(&loc), false, val);
    }
}
unsafe fn set_vec3(gl: &glow::Context, prog: glow::Program, name: &str, v: Vec3) {
    if let Some(loc) = gl.get_uniform_location(prog, name) {
        gl.uniform_3_f32(Some(&loc), v.x, v.y, v.z);
    }
}
unsafe fn set_f32(gl: &glow::Context, prog: glow::Program, name: &str, v: f32) {
    if let Some(loc) = gl.get_uniform_location(prog, name) {
        gl.uniform_1_f32(Some(&loc), v);
    }
}
unsafe fn set_i32(gl: &glow::Context, prog: glow::Program, name: &str, v: i32) {
    if let Some(loc) = gl.get_uniform_location(prog, name) {
        gl.uniform_1_i32(Some(&loc), v);
    }
}
