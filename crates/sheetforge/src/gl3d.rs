//! The graphics-card renderer behind the 3D view: depth-tested solids with edge lines, a water
//! surface, and thick lines, drawn into an off-screen picture and laid over the egui window.
//!
//! Runs on desktop OpenGL 3.1+ and WebGL 2. When neither is there `Renderer::failed` turns true
//! and the 3D view falls back to its simple painter.

use eframe::egui_glow::ShaderVersion;
use eframe::glow::{self, HasContext as _, PixelUnpackData};
use machine_model::Model;

pub type M4 = [f32; 16];

/// Solid triangles and their edge lines. 20 bytes a corner: position, normal, colour + metalness.
#[derive(Clone, Default, PartialEq)]
pub struct Solid {
    v: Vec<u8>,
    n: u32,
    tri: Vec<u32>,
    edge: Vec<u32>,
}

const SOLID_STRIDE: i32 = 20;
const LINE_STRIDE: i32 = 40;

impl Solid {
    pub fn corner(&mut self, p: [f32; 3], normal: [f32; 3], color: [u8; 3], metal: u8) -> u32 {
        p.iter().for_each(|c| self.v.extend(c.to_le_bytes()));
        self.v.extend(normal.map(|c| (c * 127.0).round() as i8 as u8));
        self.v.push(0);
        self.v.extend([color[0], color[1], color[2], metal]);
        self.n += 1;
        self.n - 1
    }
    /// A flat convex polygon, counter-clockwise from outside.
    pub fn face(&mut self, pts: &[[f32; 3]], normal: [f32; 3], color: [u8; 3], metal: u8, edges: bool) {
        let first = self.n;
        for p in pts {
            self.corner(*p, normal, color, metal);
        }
        let n = pts.len() as u32;
        for k in 1..n.saturating_sub(1) {
            self.tri.extend([first, first + k, first + k + 1]);
        }
        if edges {
            (0..n).for_each(|k| self.edge.extend([first + k, first + (k + 1) % n]));
        }
    }
}

/// Thick lines, widened on the graphics card so they face the viewer.
#[derive(Clone, Default, PartialEq)]
pub struct Lines {
    v: Vec<u8>,
    n: u32,
}

/// How wide a line is: at least `px` points on screen, and `mm` in the drawing.
#[derive(Clone, Copy)]
pub struct Width {
    pub px: f32,
    pub mm: f32,
}

impl Lines {
    /// `color` is premultiplied (alpha 0 adds light). A soft line fades out sideways; a soft line
    /// of no length is a round glow.
    pub fn add(&mut self, a: [f32; 3], b: [f32; 3], color: [u8; 4], w: Width, soft: bool) {
        for (end, side) in [(0i8, -1i8), (0, 1), (1, 1), (1, -1)] {
            a.iter().chain(&b).for_each(|c| self.v.extend(c.to_le_bytes()));
            self.v.extend(color);
            self.v.extend([end as u8, side as u8, soft as u8, 0]);
            self.v.extend(w.px.to_le_bytes());
            self.v.extend(w.mm.to_le_bytes());
        }
        self.n += 1;
    }
}

/// Which parts of which table model to show, and where they stand.
#[derive(Clone, PartialEq)]
pub struct Table {
    /// Tells one model from another: the card holds one at a time.
    pub model: usize,
    /// One bit each: size of table, torch, and off or on for the model's two options.
    pub size: u8,
    pub torch: u8,
    pub opts: [u8; 2],
    /// One placement per group of the model; none hides it.
    pub groups: Vec<Option<M4>>,
}

/// Everything one picture needs: plain data, handed to the paint callback.
#[derive(Clone, PartialEq)]
pub struct Frame {
    pub view_proj: M4,
    pub eye: [f32; 3],
    /// Screen height over distance: pixels per mm one mm away, for a picture 1 px tall.
    pub focal: f32,
    /// The plasma arc: where, and how bright.
    pub arc: [f32; 4],
    /// Width and depth of the plate, from zero.
    pub sheet: [f32; 2],
    pub table: Option<Table>,
    pub solid: Solid,
    /// See-through surface (water), drawn after the solids.
    pub water: Solid,
    pub lines: Lines,
}

struct Batch {
    group: usize,
    /// Bits of the sizes, torches and options that show it.
    show: [u8; 4],
    tri: (i32, i32),
    edge: (i32, i32),
}

struct Buffers {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
}

struct Target {
    size: (i32, i32),
    msaa: glow::Framebuffer,
    color: glow::Renderbuffer,
    depth: glow::Renderbuffer,
    out: glow::Framebuffer,
    tex: glow::Texture,
}

struct Gpu {
    solid: glow::Program,
    edge: glow::Program,
    line: glow::Program,
    screen: glow::Program,
    empty: glow::VertexArray,
    /// The table model on the card, and which one it is.
    table: Option<(usize, Buffers, Vec<Batch>)>,
    loose: Buffers,
    lines: Buffers,
    target: Option<Target>,
    last: Option<Frame>,
}

#[derive(Default)]
pub struct Renderer {
    gpu: Option<Gpu>,
    pub failed: Option<String>,
}

const SOLID_VS: &str = "
in vec3 a_pos; in vec4 a_nor; in vec4 a_col;
uniform mat4 u_vp; uniform mat4 u_m;
out vec3 v_pos; out vec3 v_nor; out vec4 v_col;
void main() {
    vec4 w = u_m * vec4(a_pos, 1.0);
    // (A stretched part's normals lean the other way.)
    vec3 k = vec3(dot(u_m[0].xyz, u_m[0].xyz), dot(u_m[1].xyz, u_m[1].xyz), dot(u_m[2].xyz, u_m[2].xyz));
    v_pos = w.xyz; v_nor = mat3(u_m) * (a_nor.xyz / k); v_col = a_col;
    gl_Position = u_vp * w;
}";
const SOLID_FS: &str = "
in vec3 v_pos; in vec3 v_nor; in vec4 v_col;
uniform vec3 u_eye; uniform vec4 u_arc; uniform float u_alpha;
out vec4 o_col;
void main() {
    vec3 base = pow(v_col.rgb, vec3(2.2));
    float metal = v_col.a;
    vec3 v = normalize(u_eye - v_pos);
    vec3 n = normalize(v_nor);
    if (dot(n, v) < 0.0) n = -n;
    // Shop light: a bright ceiling, a key light from the front left, a weak one from behind.
    vec3 k = normalize(vec3(-0.45, -0.7, 0.9));
    vec3 b = normalize(vec3(0.7, 0.55, 0.35));
    vec3 amb = mix(vec3(0.20, 0.20, 0.22), vec3(0.62, 0.66, 0.72), n.z * 0.5 + 0.5);
    float kd = max(dot(n, k), 0.0), bd = max(dot(n, b), 0.0);
    vec3 c = (base * mix(1.0, 0.8, metal) + 0.012) * (amb + 0.85 * kd + 0.28 * bd);
    float shine = mix(24.0, 60.0, metal);
    float s = pow(max(dot(n, normalize(k + v)), 0.0), shine) + 0.4 * pow(max(dot(n, normalize(b + v)), 0.0), shine);
    float rim = pow(1.0 - max(dot(n, v), 0.0), 4.0);
    vec3 f = mix(vec3(0.05), base, metal);
    c += f * (s * mix(1.0, 0.9, metal) + rim * 0.6);
    // Light thrown by the arc.
    vec3 d = u_arc.xyz - v_pos;
    float r2 = dot(d, d);
    c += u_arc.w * (base + 0.03) * vec3(0.75, 0.88, 1.0) * (0.25 + max(dot(n, d) * inversesqrt(r2 + 1.0), 0.0)) * 9000.0 / (r2 + 2500.0);
    c = c / (1.0 + max(max(c.r, max(c.g, c.b)) - 0.8, 0.0));
    o_col = vec4(pow(c, vec3(1.0 / 2.2)) * u_alpha, u_alpha);
}";
const EDGE_VS: &str = "
in vec3 a_pos; in vec4 a_col;
uniform mat4 u_vp; uniform mat4 u_m;
out vec4 v_col; out vec3 v_pos;
void main() {
    vec4 w = u_m * vec4(a_pos, 1.0);
    v_pos = w.xyz;
    gl_Position = u_vp * w;
    // A hair nearer than the faces it borders.
    gl_Position.z -= 0.000012 * gl_Position.w;
    // Dark outlines on bright parts, light ones on black parts, so both show their shape.
    float l = dot(a_col.rgb, vec3(0.3, 0.59, 0.11));
    v_col = l < 0.25 ? vec4(vec3(0.13), 0.30) : vec4(0.0, 0.0, 0.0, 0.42);
}";
const EDGE_FS: &str = "
in vec4 v_col; in vec3 v_pos; uniform vec2 u_sheet; out vec4 o_col;
void main() {
    // From far away a pixel is deeper than the plate is thick, and the slats' edges would show
    // through it: leave out what lies right under the sheet.
    if (v_pos.z < 0.2 && v_pos.z > -120.0 && all(greaterThan(v_pos.xy, vec2(0.0))) && all(lessThan(v_pos.xy, u_sheet))) discard;
    o_col = v_col;
}";
const LINE_VS: &str = "
in vec3 a_a; in vec3 a_b; in vec4 a_col; in vec4 a_corner; in vec2 a_width;
uniform mat4 u_vp; uniform vec2 u_size; uniform float u_focal; uniform float u_dot;
out vec4 v_col; out vec3 v_uv; flat out float v_soft;
void main() {
    vec4 a = u_vp * vec4(a_a, 1.0), b = u_vp * vec4(a_b, 1.0);
    // Cut the line off where it passes behind the viewer.
    float near = 1.0;
    if (a.w < near && b.w > near) a = mix(a, b, (near - a.w) / (b.w - a.w));
    else if (b.w < near && a.w > near) b = mix(b, a, (near - b.w) / (a.w - b.w));
    vec2 pa = a.xy / a.w * u_size * 0.5, pb = b.xy / b.w * u_size * 0.5;
    vec2 d = pb - pa;
    float len = length(d);
    d = len > 1e-4 ? d / len : vec2(1.0, 0.0);
    vec4 p = a_corner.x > 0.5 ? b : a;
    float half_w = 0.5 * max(a_width.x * u_dot, a_width.y * u_focal * u_size.y / max(p.w, near)) + (a_corner.z > 0.5 ? 0.0 : 0.5);
    float along = a_corner.x > 0.5 ? 1.0 : -1.0;
    vec2 off = (vec2(-d.y, d.x) * a_corner.y + d * along) * half_w;
    gl_Position = a.w < near && b.w < near ? vec4(2.0, 2.0, 2.0, 1.0) : vec4(p.xy + off * 2.0 / u_size * p.w, p.z - 0.00003 * p.w, p.w);
    v_col = a_col; v_soft = a_corner.z;
    // Distance from the line in half widths; past an end the cap counts too.
    v_uv = vec3(a_corner.y, a_corner.x > 0.5 ? len / half_w + 1.0 : -1.0, len / half_w);
}";
const LINE_FS: &str = "
in vec4 v_col; in vec3 v_uv; flat in float v_soft; out vec4 o_col;
void main() {
    float y = max(max(-v_uv.y, v_uv.y - v_uv.z), 0.0);
    float r = length(vec2(v_uv.x, y));
    if (r > 1.0) discard;
    float f = v_soft > 0.5 ? (1.0 - r) * (1.0 - r) : 1.0;
    o_col = v_col * f;
}";
const SCREEN_VS: &str = "
out vec2 v_uv;
void main() {
    v_uv = vec2(float((gl_VertexID & 1) * 2), float((gl_VertexID >> 1) * 2));
    gl_Position = vec4(v_uv * 2.0 - 1.0, 0.0, 1.0);
}";
const SCREEN_FS: &str = "
in vec2 v_uv; uniform sampler2D u_tex; uniform float u_backdrop; out vec4 o_col;
void main() {
    if (u_backdrop > 0.5) {
        float d = length((v_uv - vec2(0.5, 0.55)) * vec2(1.0, 0.8));
        o_col = vec4(mix(vec3(0.255, 0.285, 0.335), vec3(0.105, 0.120, 0.150), smoothstep(0.0, 0.85, d)), 1.0);
    } else {
        o_col = vec4(texture(u_tex, v_uv).rgb, 1.0);
    }
}";

unsafe fn program(gl: &glow::Context, vs: &str, fs: &str, attribs: &[&str]) -> Result<glow::Program, String> {
    let ver = ShaderVersion::get(gl);
    if !ver.is_new_shader_interface() {
        return Err(format!("OpenGL is too old here ({ver:?})"));
    }
    unsafe {
        let p = gl.create_program()?;
        let mut parts = vec![];
        for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
            let s = gl.create_shader(kind)?;
            gl.shader_source(s, &format!("{}precision highp float;\n{src}", ver.version_declaration()));
            gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) {
                return Err(gl.get_shader_info_log(s));
            }
            gl.attach_shader(p, s);
            parts.push(s);
        }
        for (k, a) in attribs.iter().enumerate() {
            gl.bind_attrib_location(p, k as u32, a);
        }
        gl.link_program(p);
        if !gl.get_program_link_status(p) {
            return Err(gl.get_program_info_log(p));
        }
        for s in parts {
            gl.detach_shader(p, s);
            gl.delete_shader(s);
        }
        Ok(p)
    }
}

/// A vertex array over one buffer: (components, type, normalised, offset) per attribute.
unsafe fn buffers(gl: &glow::Context, stride: i32, attribs: &[(i32, u32, bool, i32)]) -> Result<Buffers, String> {
    unsafe {
        let b = Buffers { vao: gl.create_vertex_array()?, vbo: gl.create_buffer()?, ebo: gl.create_buffer()? };
        gl.bind_vertex_array(Some(b.vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(b.vbo));
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(b.ebo));
        for (k, (n, ty, norm, off)) in attribs.iter().enumerate() {
            gl.enable_vertex_attrib_array(k as u32);
            gl.vertex_attrib_pointer_f32(k as u32, *n, *ty, *norm, stride, *off);
        }
        gl.bind_vertex_array(None);
        Ok(b)
    }
}

const SOLID_ATTRIBS: [(i32, u32, bool, i32); 3] = [(3, glow::FLOAT, false, 0), (4, glow::BYTE, true, 12), (4, glow::UNSIGNED_BYTE, true, 16)];

unsafe fn fill(gl: &glow::Context, b: &Buffers, v: &[u8], idx: &[u32], usage: u32) {
    unsafe {
        gl.bind_vertex_array(Some(b.vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(b.vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, v, usage);
        let raw: Vec<u8> = idx.iter().flat_map(|i| i.to_le_bytes()).collect();
        gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, &raw, usage);
    }
}

fn unoct(n: [i8; 2]) -> [f32; 3] {
    let (mut x, mut y) = (n[0] as f32 / 127.0, n[1] as f32 / 127.0);
    let z = 1.0 - x.abs() - y.abs();
    if z < 0.0 {
        (x, y) = ((1.0 - y.abs()) * x.signum(), (1.0 - x.abs()) * y.signum());
    }
    let l = (x * x + y * y + z * z).sqrt().max(1e-6);
    [x / l, y / l, z / l]
}

/// Lay every part of the model out in one buffer, in runs that show and move together.
fn lay_out(m: &Model) -> (Vec<u8>, Vec<u32>, Vec<Batch>) {
    let key = |k: usize| {
        let p = &m.parts[k];
        (p.group, [p.sizes, p.torch, p.opts[0], p.opts[1]])
    };
    let mut order: Vec<usize> = (0..m.parts.len()).collect();
    order.sort_by_key(|k| key(*k));
    let mut all = Solid::default();
    let mut idx = vec![];
    let mut out = vec![];
    for run in order.chunk_by(|a, b| key(*a) == key(*b)) {
        let (group, show) = key(run[0]);
        let (mut tri, mut edge) = (vec![], vec![]);
        for k in run {
            let p = &m.parts[*k];
            let q = &m.meshes[p.mesh as usize];
            let first = all.n;
            let turn = |v: [f32; 3], w: f32| p.xf.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2] + r[3] * w);
            for (c, n) in q.pos.iter().zip(&q.normal) {
                let v = [0, 1, 2].map(|a| q.lo[a] + q.step * c[a] as f32);
                all.corner(turn(v, 1.0), turn(unoct(*n), 0.0), [p.mat[0], p.mat[1], p.mat[2]], p.mat[3]);
            }
            tri.extend(q.tri.iter().flatten().map(|i| first + i));
            edge.extend(q.edge.iter().flatten().map(|i| first + i));
        }
        let t0 = idx.len() as i32;
        idx.extend(&tri);
        let e0 = idx.len() as i32;
        idx.extend(&edge);
        out.push(Batch { group: group as usize, show, tri: (t0, tri.len() as i32), edge: (e0, edge.len() as i32) });
    }
    (all.v, idx, out)
}

impl Gpu {
    unsafe fn new(gl: &glow::Context) -> Result<Gpu, String> {
        unsafe {
            let s = ["a_pos", "a_nor", "a_col"];
            Ok(Gpu {
                solid: program(gl, SOLID_VS, SOLID_FS, &s)?,
                edge: program(gl, EDGE_VS, EDGE_FS, &s)?,
                line: program(gl, LINE_VS, LINE_FS, &["a_a", "a_b", "a_col", "a_corner", "a_width"])?,
                screen: program(gl, SCREEN_VS, SCREEN_FS, &[])?,
                empty: gl.create_vertex_array()?,
                table: None,
                loose: buffers(gl, SOLID_STRIDE, &SOLID_ATTRIBS)?,
                lines: buffers(gl, LINE_STRIDE, &[(3, glow::FLOAT, false, 0), (3, glow::FLOAT, false, 12), (4, glow::UNSIGNED_BYTE, true, 24), (4, glow::BYTE, false, 28), (2, glow::FLOAT, false, 32)])?,
                target: None,
                last: None,
            })
        }
    }

    unsafe fn drop_target(&mut self, gl: &glow::Context) {
        if let Some(t) = self.target.take() {
            unsafe {
                gl.delete_framebuffer(t.msaa);
                gl.delete_framebuffer(t.out);
                gl.delete_renderbuffer(t.color);
                gl.delete_renderbuffer(t.depth);
                gl.delete_texture(t.tex);
            }
        }
    }

    /// An off-screen picture of this size, smoothed 4× where the card can.
    unsafe fn target(&mut self, gl: &glow::Context, size: (i32, i32)) -> Result<(), String> {
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return Ok(());
        }
        unsafe {
            self.drop_target(gl);
            self.last = None;
            let samples = gl.get_parameter_i32(glow::MAX_SAMPLES).clamp(0, 4);
            let (w, h) = size;
            let (color, depth) = (gl.create_renderbuffer()?, gl.create_renderbuffer()?);
            for (b, f) in [(color, glow::RGBA8), (depth, glow::DEPTH_COMPONENT24)] {
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(b));
                gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, f, w, h);
            }
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            let msaa = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(msaa));
            gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(color));
            gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, glow::RENDERBUFFER, Some(depth));
            let ok = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            let tex = gl.create_texture()?;
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w, h, 0, glow::RGBA, glow::UNSIGNED_BYTE, PixelUnpackData::Slice(None));
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            let out = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(out));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
            let ok2 = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            self.target = Some(Target { size, msaa, color, depth, out, tex });
            if ok != glow::FRAMEBUFFER_COMPLETE || ok2 != glow::FRAMEBUFFER_COMPLETE {
                return Err(format!("no off-screen picture ({ok:#x}, {ok2:#x})"));
            }
        }
        Ok(())
    }

    unsafe fn picture(&mut self, gl: &glow::Context, f: &Frame, model: &Model, dot: f32) -> Result<(), String> {
        let t = self.target.as_ref().ok_or("no target")?;
        let (w, h) = t.size;
        unsafe {
            if let Some(tb) = &f.table
                && self.table.as_ref().is_none_or(|t| t.0 != tb.model)
            {
                let (v, idx, runs) = lay_out(model);
                let b = match self.table.take() {
                    Some((_, b, _)) => b,
                    None => buffers(gl, SOLID_STRIDE, &SOLID_ATTRIBS)?,
                };
                fill(gl, &b, &v, &idx, glow::STATIC_DRAW);
                self.table = Some((tb.model, b, runs));
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.msaa));
            gl.viewport(0, 0, w, h);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.disable(glow::STENCIL_TEST);
            gl.color_mask(true, true, true, true);
            gl.depth_mask(true);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            // Backdrop.
            gl.disable(glow::DEPTH_TEST);
            gl.use_program(Some(self.screen));
            gl.uniform_1_f32(gl.get_uniform_location(self.screen, "u_backdrop").as_ref(), 1.0);
            gl.bind_vertex_array(Some(self.empty));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);

            const SAME: M4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
            let shown = |tb: &Table, b: &Batch| tb.groups.get(b.group).is_some_and(|g| g.is_some()) && b.show.iter().zip([tb.size, tb.torch, tb.opts[0], tb.opts[1]]).all(|(a, b)| a & b != 0);
            // Loose solids (sheet, simple tables), with the water after them in the same buffer.
            let mut idx = f.solid.tri.clone();
            let e0 = idx.len() as i32;
            idx.extend(&f.solid.edge);
            let w0 = idx.len() as i32;
            idx.extend(f.water.tri.iter().map(|i| i + f.solid.n));
            let v = [f.solid.v.as_slice(), f.water.v.as_slice()].concat();
            fill(gl, &self.loose, &v, &idx, glow::DYNAMIC_DRAW);

            // Faces, then edge lines over them.
            for (pass, prog) in [self.solid, self.edge].into_iter().enumerate() {
                gl.use_program(Some(prog));
                gl.uniform_matrix_4_f32_slice(gl.get_uniform_location(prog, "u_vp").as_ref(), false, &f.view_proj);
                let mode = if pass == 0 {
                    gl.uniform_3_f32_slice(gl.get_uniform_location(prog, "u_eye").as_ref(), &f.eye);
                    gl.uniform_4_f32_slice(gl.get_uniform_location(prog, "u_arc").as_ref(), &f.arc);
                    gl.uniform_1_f32(gl.get_uniform_location(prog, "u_alpha").as_ref(), 1.0);
                    glow::TRIANGLES
                } else {
                    gl.uniform_2_f32(gl.get_uniform_location(prog, "u_sheet").as_ref(), f.sheet[0], f.sheet[1]);
                    gl.enable(glow::BLEND);
                    gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
                    gl.depth_mask(false);
                    glow::LINES
                };
                let um = gl.get_uniform_location(prog, "u_m");
                if let (Some(tb), Some((_, b, runs))) = (&f.table, &self.table) {
                    gl.bind_vertex_array(Some(b.vao));
                    let mut at = usize::MAX;
                    for r in runs.iter().filter(|r| shown(tb, r)) {
                        if r.group != at {
                            at = r.group;
                            gl.uniform_matrix_4_f32_slice(um.as_ref(), false, tb.groups[at].as_ref().unwrap_or(&SAME));
                        }
                        let (first, n) = if pass == 0 { r.tri } else { r.edge };
                        if n > 0 {
                            gl.draw_elements(mode, n, glow::UNSIGNED_INT, first * 4);
                        }
                    }
                }
                gl.uniform_matrix_4_f32_slice(um.as_ref(), false, &SAME);
                gl.bind_vertex_array(Some(self.loose.vao));
                let (first, n) = if pass == 0 { (0, e0) } else { (e0, w0 - e0) };
                if n > 0 {
                    gl.draw_elements(mode, n, glow::UNSIGNED_INT, first * 4);
                }
            }
            // Water.
            if !f.water.tri.is_empty() {
                gl.use_program(Some(self.solid));
                gl.uniform_1_f32(gl.get_uniform_location(self.solid, "u_alpha").as_ref(), 0.72);
                gl.draw_elements(glow::TRIANGLES, f.water.tri.len() as i32, glow::UNSIGNED_INT, w0 * 4);
            }
            // Paths, sparks and glow.
            if f.lines.n > 0 {
                let idx: Vec<u32> = (0..f.lines.n).flat_map(|k| [0, 1, 2, 0, 2, 3].map(|i| k * 4 + i)).collect();
                fill(gl, &self.lines, &f.lines.v, &idx, glow::DYNAMIC_DRAW);
                gl.use_program(Some(self.line));
                gl.uniform_matrix_4_f32_slice(gl.get_uniform_location(self.line, "u_vp").as_ref(), false, &f.view_proj);
                gl.uniform_2_f32(gl.get_uniform_location(self.line, "u_size").as_ref(), w as f32, h as f32);
                gl.uniform_1_f32(gl.get_uniform_location(self.line, "u_focal").as_ref(), f.focal);
                gl.uniform_1_f32(gl.get_uniform_location(self.line, "u_dot").as_ref(), dot);
                gl.draw_elements(glow::TRIANGLES, idx.len() as i32, glow::UNSIGNED_INT, 0);
            }
            gl.depth_mask(true);
            gl.disable(glow::DEPTH_TEST);
            gl.bind_vertex_array(None);
            // Smooth it down into the texture.
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(t.msaa));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(t.out));
            gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
        }
        Ok(())
    }
}

impl Renderer {
    /// Draw `f` into the rectangle egui gave the callback.
    pub fn paint(&mut self, info: &egui::PaintCallbackInfo, painter: &eframe::egui_glow::Painter, f: &Frame, model: &Model) {
        if self.failed.is_some() {
            return;
        }
        let gl = painter.gl();
        let r = unsafe { self.paint_gl(gl, info, painter.intermediate_fbo(), f, model) };
        if let Err(e) = r {
            unsafe { gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo()) };
            eprintln!("3D view: {e}; drawing it the simple way");
            self.failed = Some(e);
        }
    }

    unsafe fn paint_gl(&mut self, gl: &glow::Context, info: &egui::PaintCallbackInfo, back: Option<glow::Framebuffer>, f: &Frame, model: &Model) -> Result<(), String> {
        let vp = info.viewport_in_pixels();
        if vp.width_px < 2 || vp.height_px < 2 {
            return Ok(());
        }
        // Very large windows draw a little coarser rather than fill the card's memory.
        let k = (6.0e6 / (vp.width_px as f32 * vp.height_px as f32)).sqrt().min(1.0);
        let size = ((vp.width_px as f32 * k) as i32, (vp.height_px as f32 * k) as i32);
        unsafe {
            if self.gpu.is_none() {
                self.gpu = Some(Gpu::new(gl)?);
            }
            let g = self.gpu.as_mut().ok_or("no renderer")?;
            g.target(gl, size)?;
            // The same picture again (the mouse moved elsewhere): it is still in the texture.
            if g.last.as_ref() != Some(f) {
                g.picture(gl, f, model, info.pixels_per_point * k)?;
                g.last = Some(f.clone());
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, back);
            gl.viewport(vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px);
            let c = info.clip_rect_in_pixels();
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(c.left_px, c.from_bottom_px, c.width_px, c.height_px);
            gl.disable(glow::BLEND);
            gl.use_program(Some(g.screen));
            gl.uniform_1_f32(gl.get_uniform_location(g.screen, "u_backdrop").as_ref(), 0.0);
            gl.uniform_1_i32(gl.get_uniform_location(g.screen, "u_tex").as_ref(), 0);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, g.target.as_ref().map(|t| t.tex));
            gl.bind_vertex_array(Some(g.empty));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_vertex_array(None);
            let e = gl.get_error();
            if e != glow::NO_ERROR {
                return Err(format!("graphics error {e:#x}"));
            }
        }
        Ok(())
    }
}
