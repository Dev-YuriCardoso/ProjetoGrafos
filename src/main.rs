#![cfg_attr(not(test), windows_subsystem = "windows")]

//! Forja de Reinos — aventura 3D nativa em Rust.
//! Renderização direta via wgpu (API gráfica, não uma engine), janela nativa via winit.
//! Toda a cena é construída proceduralmente e não depende de assets externos.

use bytemuck::{Pod, Zeroable};
use glam::{EulerRot, Mat4, Quat, Vec2, Vec3};
use std::{collections::HashSet, sync::Arc, time::Instant};
use wgpu::util::DeviceExt;
use winit::{
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, Event, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowBuilder},
};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const MAX_SCENE_VERTICES: usize = 300_000;
const MAX_UI_VERTICES: usize = 50_000;
const WORLD_LIMIT: f32 = 29.0;

const SKY: Vec3 = Vec3::new(0.55, 0.78, 0.91);
const SUN_DIR: Vec3 = Vec3::new(-0.42, 0.82, -0.36);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuVertex {
    position: [f32; 3],
    normal: [f32; 3],
    color: [f32; 4],
    sway: f32,
}

impl GpuVertex {
    fn new(position: Vec3, normal: Vec3, color: Color, sway: f32) -> Self {
        Self {
            position: position.to_array(),
            normal: normal.to_array(),
            color: [color.r, color.g, color.b, color.emission],
            sway,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    camera: [f32; 4],
    sun_time: [f32; 4],
    fog: [f32; 4],
}

#[derive(Clone, Copy)]
struct Color {
    r: f32,
    g: f32,
    b: f32,
    emission: f32,
}

impl Color {
    const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, emission: 0.0 }
    }
    const fn glow(r: u8, g: u8, b: u8, strength: f32) -> Self {
        Self { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, emission: strength }
    }
    fn shade(self, k: f32) -> Self {
        Self { r: self.r * k, g: self.g * k, b: self.b * k, emission: self.emission }
    }
    fn mix(self, b: Self, t: f32) -> Self {
        Self {
            r: self.r + (b.r - self.r) * t,
            g: self.g + (b.g - self.g) * t,
            b: self.b + (b.b - self.b) * t,
            emission: self.emission + (b.emission - self.emission) * t,
        }
    }
}

#[derive(Default, Clone)]
struct Mesh {
    vertices: Vec<GpuVertex>,
}

impl Mesh {
    fn tri(&mut self, a: Vec3, b: Vec3, c: Vec3, color: Color) {
        self.tri_sway(a, b, c, color, 0.0);
    }
    fn tri_sway(&mut self, a: Vec3, b: Vec3, c: Vec3, color: Color, sway: f32) {
        let n = (b - a).cross(c - a).normalize_or_zero();
        self.vertices.push(GpuVertex::new(a, n, color, sway));
        self.vertices.push(GpuVertex::new(b, n, color, sway));
        self.vertices.push(GpuVertex::new(c, n, color, sway));
    }
    fn tri_colored(&mut self, a: Vec3, b: Vec3, c: Vec3, ca: Color, cb: Color, cc: Color) {
        let n = (b - a).cross(c - a).normalize_or_zero();
        self.vertices.push(GpuVertex::new(a, n, ca, 0.0));
        self.vertices.push(GpuVertex::new(b, n, cb, 0.0));
        self.vertices.push(GpuVertex::new(c, n, cc, 0.0));
    }
    fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, color: Color) {
        self.tri(a, b, c, color);
        self.tri(a, c, d, color);
    }
    fn quad_sway(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, color: Color, sway: f32) {
        self.tri_sway(a, b, c, color, sway);
        self.tri_sway(a, c, d, color, sway);
    }
    fn append(&mut self, other: &Mesh) {
        self.vertices.extend_from_slice(&other.vertices);
    }
    fn box_mesh(size: Vec3, color: Color) -> Self {
        let x = size.x * 0.5;
        let y = size.y * 0.5;
        let z = size.z * 0.5;
        let p = [
            Vec3::new(-x, -y, -z), Vec3::new(x, -y, -z), Vec3::new(x, y, -z), Vec3::new(-x, y, -z),
            Vec3::new(-x, -y, z), Vec3::new(x, -y, z), Vec3::new(x, y, z), Vec3::new(-x, y, z),
        ];
        let mut m = Self::default();
        m.quad(p[0], p[3], p[2], p[1], color.shade(0.78));
        m.quad(p[4], p[5], p[6], p[7], color.shade(0.94));
        m.quad(p[0], p[4], p[7], p[3], color.shade(0.72));
        m.quad(p[1], p[2], p[6], p[5], color.shade(0.86));
        m.quad(p[3], p[7], p[6], p[2], color.shade(1.14));
        m.quad(p[0], p[1], p[5], p[4], color.shade(0.82));
        m
    }
    fn cylinder(bottom: f32, top: f32, height: f32, sides: usize, color: Color) -> Self {
        let mut m = Self::default();
        let sides = sides.max(3);
        for i in 0..sides {
            let a = i as f32 * std::f32::consts::TAU / sides as f32;
            let b = (i + 1) as f32 * std::f32::consts::TAU / sides as f32;
            let p0 = Vec3::new(a.cos() * bottom, 0.0, a.sin() * bottom);
            let p1 = Vec3::new(b.cos() * bottom, 0.0, b.sin() * bottom);
            let p2 = Vec3::new(b.cos() * top, height, b.sin() * top);
            let p3 = Vec3::new(a.cos() * top, height, a.sin() * top);
            let k = 0.88 + 0.12 * ((a + b) * 0.5).cos().abs();
            m.quad(p0, p1, p2, p3, color.shade(k));
            m.tri(Vec3::ZERO, p1, p0, color.shade(0.66));
            m.tri(Vec3::new(0.0, height, 0.0), p3, p2, color.shade(1.13));
        }
        m
    }
    fn cone(radius: f32, height: f32, sides: usize, color: Color) -> Self {
        let mut m = Self::default();
        let tip = Vec3::new(0.0, height, 0.0);
        for i in 0..sides.max(3) {
            let a = i as f32 * std::f32::consts::TAU / sides.max(3) as f32;
            let b = (i + 1) as f32 * std::f32::consts::TAU / sides.max(3) as f32;
            let p = Vec3::new(a.cos() * radius, 0.0, a.sin() * radius);
            let q = Vec3::new(b.cos() * radius, 0.0, b.sin() * radius);
            m.tri(p, q, tip, color.shade(0.82 + 0.18 * a.cos().abs()));
        }
        m
    }
    fn ellipsoid(radii: Vec3, lat: usize, lon: usize, color: Color) -> Self {
        let mut m = Self::default();
        let lat = lat.max(3);
        let lon = lon.max(5);
        for y in 0..lat {
            let p0 = -std::f32::consts::FRAC_PI_2 + y as f32 * std::f32::consts::PI / lat as f32;
            let p1 = -std::f32::consts::FRAC_PI_2 + (y + 1) as f32 * std::f32::consts::PI / lat as f32;
            for x in 0..lon {
                let t0 = x as f32 * std::f32::consts::TAU / lon as f32;
                let t1 = (x + 1) as f32 * std::f32::consts::TAU / lon as f32;
                let point = |p: f32, t: f32| Vec3::new(p.cos() * t.cos() * radii.x, p.sin() * radii.y, p.cos() * t.sin() * radii.z);
                let a = point(p0, t0); let b = point(p0, t1); let c = point(p1, t1); let d = point(p1, t0);
                m.quad(a, b, c, d, color.shade(0.93 + 0.07 * p1.sin().max(0.0)));
            }
        }
        m
    }
    fn torus(major: f32, minor: f32, segments: usize, sides: usize, color: Color) -> Self {
        let mut m = Self::default();
        let point = |u: f32, v: f32| {
            let r = major + minor * v.cos();
            Vec3::new(r * u.cos(), minor * v.sin(), r * u.sin())
        };
        for i in 0..segments {
            let u0 = i as f32 * std::f32::consts::TAU / segments as f32;
            let u1 = (i + 1) as f32 * std::f32::consts::TAU / segments as f32;
            for j in 0..sides {
                let v0 = j as f32 * std::f32::consts::TAU / sides as f32;
                let v1 = (j + 1) as f32 * std::f32::consts::TAU / sides as f32;
                m.quad(point(u0, v0), point(u1, v0), point(u1, v1), point(u0, v1), color);
            }
        }
        m
    }
    fn crystal(width: f32, height: f32, color: Color) -> Self {
        let mut m = Self::default();
        let r = width * 0.5;
        let top = Vec3::new(0.0, height, 0.0);
        let bottom = Vec3::new(0.0, 0.0, 0.0);
        let p = [Vec3::new(0.0, height * 0.48, -r), Vec3::new(r, height * 0.48, 0.0), Vec3::new(0.0, height * 0.48, r), Vec3::new(-r, height * 0.48, 0.0)];
        for i in 0..4 {
            let j = (i + 1) % 4;
            m.tri(p[i], p[j], top, color.shade(if i % 2 == 0 { 1.17 } else { 0.84 }));
            m.tri(p[j], p[i], bottom, color.shade(0.55));
        }
        m
    }
    fn roof() -> Self {
        let mut m = Self::default();
        let a = Vec3::new(-1.4, 0.0, -1.0); let b = Vec3::new(1.4, 0.0, -1.0);
        let c = Vec3::new(1.4, 0.0, 1.0); let d = Vec3::new(-1.4, 0.0, 1.0);
        let r0 = Vec3::new(0.0, 1.15, -1.0); let r1 = Vec3::new(0.0, 1.15, 1.0);
        m.quad(a, r0, r1, d, Color::rgb(125, 55, 46));
        m.quad(r0, b, c, r1, Color::rgb(91, 43, 42));
        m.tri(a, b, r0, Color::rgb(105, 45, 39));
        m.tri(d, r1, c, Color::rgb(82, 39, 39));
        m
    }
    fn blade(height: f32, width: f32, color: Color) -> Self {
        let mut m = Self::default();
        let a = Vec3::new(-width * 0.5, 0.0, 0.0);
        let b = Vec3::new(width * 0.5, 0.0, 0.0);
        let tip = Vec3::new(width * 0.11, height, 0.02);
        let back = Vec3::new(-width * 0.10, height * 0.72, -0.01);
        m.quad_sway(a, b, tip, back, color, 1.0);
        m
    }
}

#[derive(Clone, Copy)]
struct Transform {
    position: Vec3,
    rotation: Vec3,
    scale: Vec3,
}
impl Transform {
    fn new(position: Vec3, rotation: Vec3, scale: Vec3) -> Self { Self { position, rotation, scale } }
    fn point(self, p: Vec3) -> Vec3 {
        let q = Quat::from_euler(EulerRot::XYZ, self.rotation.x, self.rotation.y, self.rotation.z);
        self.position + q * (p * self.scale)
    }
    fn normal(self, n: Vec3) -> Vec3 {
        let q = Quat::from_euler(EulerRot::XYZ, self.rotation.x, self.rotation.y, self.rotation.z);
        let inv = Vec3::new(1.0 / self.scale.x.abs().max(0.0001), 1.0 / self.scale.y.abs().max(0.0001), 1.0 / self.scale.z.abs().max(0.0001));
        (q * (n * inv)).normalize_or_zero()
    }
}

struct Object {
    mesh: Mesh,
    transform: Transform,
    sway: f32,
}

fn append_object(out: &mut Vec<GpuVertex>, obj: &Object, time: f32) {
    let phase = time;
    for v in &obj.mesh.vertices {
        let p = Vec3::from_array(v.position);
        let mut wp = obj.transform.point(p);
        let sway = if v.sway.abs() > 0.001 { v.sway * obj.sway } else { obj.sway };
        if sway.abs() > 0.001 {
            wp.x += (phase * 1.6 + wp.x * 0.31 + wp.z * 0.19).sin() * sway * p.y.max(0.0) * 0.035;
            wp.z += (phase * 2.1 + wp.z * 0.23).cos() * sway * p.y.max(0.0) * 0.018;
        }
        let n = obj.transform.normal(Vec3::from_array(v.normal));
        out.push(GpuVertex::new(wp, n, Color { r: v.color[0], g: v.color[1], b: v.color[2], emission: v.color[3] }, sway));
    }
}

fn add_object(target: &mut Vec<Object>, mesh: Mesh, pos: Vec3, rot: Vec3, scale: Vec3, sway: f32) {
    target.push(Object { mesh, transform: Transform::new(pos, rot, scale), sway });
}

fn hash2(x: i32, z: i32) -> f32 {
    let mut n = (x as u32).wrapping_mul(374_761_393).wrapping_add((z as u32).wrapping_mul(668_265_263));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) as f32) / u32::MAX as f32
}

fn terrain_height(x: f32, z: f32) -> f32 {
    0.08 * (x * 0.23).sin() * (z * 0.19).cos() + 0.035 * (z * 0.57 + x * 0.31).sin()
}

fn build_sky() -> Mesh {
    let mut mesh = Mesh::default();
    let center = Vec3::new(0.0, -18.0, 0.0);
    let radius = 118.0;
    let latitudes = 18;
    let longitudes = 40;
    let sky_color = |normal_y: f32| {
        let t = ((normal_y + 0.04) / 1.04).clamp(0.0, 1.0).powf(0.72);
        let mut c = Color::rgb(190, 218, 222).mix(Color::rgb(58, 126, 194), t);
        c.emission = -1.0; // marcador: não aplicar iluminação/fog ao céu
        c
    };
    for iy in 0..latitudes {
        let p0 = -std::f32::consts::FRAC_PI_2 + iy as f32 * std::f32::consts::PI / latitudes as f32;
        let p1 = -std::f32::consts::FRAC_PI_2 + (iy + 1) as f32 * std::f32::consts::PI / latitudes as f32;
        for ix in 0..longitudes {
            let t0 = ix as f32 * std::f32::consts::TAU / longitudes as f32;
            let t1 = (ix + 1) as f32 * std::f32::consts::TAU / longitudes as f32;
            let point = |p: f32, t: f32| center + Vec3::new(p.cos() * t.cos(), p.sin(), p.cos() * t.sin()) * radius;
            let a = point(p0, t0); let b = point(p0, t1); let c = point(p1, t1); let d = point(p1, t0);
            let ca = sky_color(p0.sin()); let cb = sky_color(p0.sin());
            let cc = sky_color(p1.sin()); let cd = sky_color(p1.sin());
            mesh.tri_colored(a, b, c, ca, cb, cc);
            mesh.tri_colored(a, c, d, ca, cc, cd);
        }
    }
    mesh
}

fn set_sky_material(mesh: &mut Mesh) {
    for v in &mut mesh.vertices { v.color[3] = -1.0; }
}

fn build_terrain(mesh: &mut Mesh) {
    let step = 1.5;
    let min_x = -33.0;
    let max_x = 33.0;
    let min_z = -25.0;
    let max_z = 37.0;
    let nx = ((max_x - min_x) / step) as usize;
    let nz = ((max_z - min_z) / step) as usize;
    for iz in 0..nz {
        for ix in 0..nx {
            let x0 = min_x + ix as f32 * step;
            let x1 = x0 + step;
            let z0 = min_z + iz as f32 * step;
            let z1 = z0 + step;
            let center = Vec2::new((x0 + x1) * 0.5, (z0 + z1) * 0.5);
            let fountain_dist = center.distance(Vec2::new(0.0, 3.0));
            let path_line = segment_distance(center, Vec2::new(0.0, -8.0), Vec2::new(0.0, 3.0));
            let house_path = segment_distance(center, Vec2::new(-10.8, 9.5), Vec2::new(0.0, 3.0));
            let ground_hash = hash2(ix as i32, iz as i32);
            let base = if fountain_dist < 5.4 || (path_line < 1.7 && center.y < 3.0) || (house_path < 1.2 && center.y > 3.0) {
                let k = 0.85 + ground_hash * 0.22;
                Color::rgb(126, 133, 119).shade(k)
            } else if center.distance(Vec2::new(14.0, 2.0)) < 7.0 {
                Color::rgb(147, 165, 119).shade(0.93 + ground_hash * 0.16)
            } else {
                Color::rgb(112, 181, 88).shade(0.91 + ground_hash * 0.16)
            };
            let p00 = Vec3::new(x0, terrain_height(x0, z0), z0);
            let p10 = Vec3::new(x1, terrain_height(x1, z0), z0);
            let p11 = Vec3::new(x1, terrain_height(x1, z1), z1);
            let p01 = Vec3::new(x0, terrain_height(x0, z1), z1);
            mesh.quad(p00, p01, p11, p10, base);
        }
    }
}

fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(0.0001)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

fn build_grass(target: &mut Vec<Object>) {
    let green_a = Color::rgb(72, 151, 66);
    let green_b = Color::rgb(107, 177, 74);
    let green_c = Color::rgb(45, 128, 67);
    for i in 0..260 {
        let x = (hash2(i, 13) - 0.5) * 49.0;
        let z = (hash2(i, 97) - 0.5) * 48.0;
        if Vec2::new(x, z).distance(Vec2::new(0.0, 3.0)) < 5.7 { continue; }
        if Vec2::new(x, z).distance(Vec2::new(14.0, 2.0)) < 7.0 { continue; }
        if x.abs() < 2.0 && z < 4.0 && z > -9.0 { continue; }
        let mut grass = Mesh::default();
        let h = 0.27 + hash2(i, 5) * 0.45;
        let w = 0.11 + hash2(i, 6) * 0.12;
        let col = match i % 3 { 0 => green_a, 1 => green_b, _ => green_c };
        for blade in 0..4 {
            let a = blade as f32 * std::f32::consts::FRAC_PI_2 + hash2(i, blade) * 0.5;
            let dir = Vec3::new(a.cos(), 0.0, a.sin());
            let side = Vec3::new(-dir.z, 0.0, dir.x) * w;
            let base = dir * (0.05 + (blade as f32) * 0.015);
            let tip = dir * (0.12 + hash2(i, blade + 30) * 0.16) + Vec3::Y * h;
            grass.tri_sway(base - side, base + side, tip, col.shade(0.92 + blade as f32 * 0.035), 1.0);
        }
        add_object(target, grass, Vec3::new(x, terrain_height(x, z), z), Vec3::ZERO, Vec3::ONE, 0.9);
    }
}

fn build_tree(target: &mut Vec<Object>, pos: Vec3, size: f32, autumn: bool, phase: f32) {
    let bark = Color::rgb(106, 70, 47);
    let trunk = Mesh::cylinder(0.34 * size, 0.19 * size, 3.3 * size, 9, bark);
    add_object(target, trunk, pos, Vec3::new(0.0, phase, 0.08), Vec3::ONE, 0.0);
    let branch = Mesh::cylinder(0.13 * size, 0.08 * size, 1.5 * size, 7, bark.shade(1.08));
    add_object(target, branch.clone(), pos + Vec3::new(0.0, 1.55 * size, 0.0), Vec3::new(0.0, phase + 0.55, -0.82), Vec3::ONE, 0.0);
    add_object(target, branch, pos + Vec3::new(0.0, 2.0 * size, 0.0), Vec3::new(0.0, phase - 1.0, 0.74), Vec3::ONE, 0.0);
    let leaves = if autumn { [Color::rgb(205, 81, 61), Color::rgb(231, 120, 66), Color::rgb(166, 61, 75)] }
        else { [Color::rgb(63, 142, 78), Color::rgb(87, 166, 91), Color::rgb(44, 119, 78)] };
    let clusters = [
        (Vec3::new(0.0, 3.75, 0.0), Vec3::new(1.45, 1.05, 1.28)),
        (Vec3::new(-0.86, 3.30, 0.12), Vec3::new(0.92, 0.76, 0.91)),
        (Vec3::new(0.82, 3.38, -0.15), Vec3::new(1.00, 0.81, 0.96)),
        (Vec3::new(0.15, 4.45, 0.24), Vec3::new(0.90, 0.72, 0.94)),
        (Vec3::new(-0.36, 3.60, -0.84), Vec3::new(0.78, 0.67, 0.76)),
    ];
    for (i, (offset, radii)) in clusters.iter().enumerate() {
        let mut foliage = Mesh::ellipsoid(*radii * size, 6, 8, leaves[i % leaves.len()]);
        if i == 0 { foliage.append(&Mesh::ellipsoid(Vec3::new(0.45, 0.25, 0.48) * size, 5, 7, leaves[1])); }
        add_object(target, foliage, pos + *offset * size, Vec3::new(0.0, phase * 0.2, 0.0), Vec3::ONE, 0.18);
    }
}

fn build_pine(target: &mut Vec<Object>, pos: Vec3, size: f32, phase: f32) {
    add_object(target, Mesh::cylinder(0.26 * size, 0.15 * size, 3.8 * size, 8, Color::rgb(112, 76, 49)), pos, Vec3::ZERO, Vec3::ONE, 0.0);
    let layers = [
        (1.1, 2.45, 1.55, Color::rgb(48, 117, 85)),
        (2.0, 2.05, 1.30, Color::rgb(56, 136, 91)),
        (2.85, 1.55, 1.05, Color::rgb(70, 151, 100)),
        (3.55, 1.0, 0.73, Color::rgb(85, 162, 101)),
    ];
    for (y, h, r, c) in layers {
        add_object(target, Mesh::cone(r * size, h * size, 9, c), pos + Vec3::Y * y * size, Vec3::new(0.0, phase, 0.0), Vec3::ONE, 0.05);
    }
}

fn add_flower(target: &mut Vec<Object>, pos: Vec3, scale: f32, color: Color, index: usize) {
    let mut mesh = Mesh::cylinder(0.025 * scale, 0.016 * scale, 0.42 * scale, 5, Color::rgb(56, 125, 64));
    let head = Vec3::new(0.0, 0.43 * scale, 0.0);
    let petal = Mesh::ellipsoid(Vec3::new(0.14, 0.07, 0.10) * scale, 4, 6, color);
    for i in 0..5 {
        let a = i as f32 * std::f32::consts::TAU / 5.0;
        let t = Transform::new(head + Vec3::new(a.cos() * 0.13 * scale, 0.0, a.sin() * 0.13 * scale), Vec3::new(0.0, -a, 0.2), Vec3::ONE);
        let mut petal_copy = petal.clone();
        for v in petal_copy.vertices.iter_mut() {
            let p = t.point(Vec3::from_array(v.position)); v.position = p.to_array();
            v.normal = (Quat::from_rotation_y(-a) * Vec3::from_array(v.normal)).to_array();
        }
        mesh.append(&petal_copy);
    }
    mesh.append(&Mesh::ellipsoid(Vec3::splat(0.09 * scale), 5, 7, Color::rgb(244, 195, 80)));
    add_object(target, mesh, pos, Vec3::new(0.0, index as f32 * 0.4, 0.0), Vec3::ONE, 0.1);
}

fn build_house(target: &mut Vec<Object>) {
    let base = Vec3::new(-11.0, terrain_height(-11.0, 10.5), 10.5);
    add_object(target, Mesh::box_mesh(Vec3::new(4.8, 2.7, 3.9), Color::rgb(218, 190, 151)), base + Vec3::new(0.0, 1.35, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::roof(), base + Vec3::new(0.0, 2.65, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
    // Cumeeira, beirais e caibros aparentes.
    add_object(target, Mesh::cylinder(0.11, 0.11, 2.9, 8, Color::rgb(92, 54, 43)), base + Vec3::new(0.0, 3.83, -1.45), Vec3::new(std::f32::consts::FRAC_PI_2, 0.0, 0.0), Vec3::ONE, 0.0);
    let wood = Color::rgb(91, 57, 43);
    for x in [-2.12, 2.12] {
        add_object(target, Mesh::box_mesh(Vec3::new(0.18, 2.6, 0.16), wood), base + Vec3::new(x, 1.35, -1.98), Vec3::ZERO, Vec3::ONE, 0.0);
    }
    add_object(target, Mesh::box_mesh(Vec3::new(0.98, 1.9, 0.15), Color::rgb(101, 65, 46)), base + Vec3::new(0.0, 0.96, -1.99), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::ellipsoid(Vec3::new(0.07, 0.07, 0.07), 5, 7, Color::rgb(226, 185, 87)), base + Vec3::new(0.34, 1.0, -2.09), Vec3::ZERO, Vec3::ONE, 0.0);
    // Janelas quentes com moldura de madeira.
    for x in [-1.52, 1.52] {
        add_object(target, Mesh::box_mesh(Vec3::new(0.9, 0.82, 0.12), wood), base + Vec3::new(x, 1.75, -2.0), Vec3::ZERO, Vec3::ONE, 0.0);
        add_object(target, Mesh::box_mesh(Vec3::new(0.68, 0.61, 0.08), Color::glow(247, 194, 112, 0.65)), base + Vec3::new(x, 1.75, -2.09), Vec3::ZERO, Vec3::ONE, 0.0);
        add_object(target, Mesh::box_mesh(Vec3::new(0.08, 0.82, 0.10), wood), base + Vec3::new(x, 1.75, -2.16), Vec3::ZERO, Vec3::ONE, 0.0);
        add_object(target, Mesh::box_mesh(Vec3::new(0.9, 0.08, 0.10), wood), base + Vec3::new(x, 1.75, -2.16), Vec3::ZERO, Vec3::ONE, 0.0);
    }
    // Chaminé e telhas individuais para dar escala e ritmo ao telhado.
    add_object(target, Mesh::box_mesh(Vec3::new(0.55, 1.05, 0.58), Color::rgb(147, 91, 74)), base + Vec3::new(1.05, 3.12, 0.52), Vec3::ZERO, Vec3::ONE, 0.0);
    for row in 0..4 {
        for col in 0..6 {
            let x = -1.17 + col as f32 * 0.47;
            let z = -0.76 + row as f32 * 0.46;
            let tile = Mesh::box_mesh(Vec3::new(0.43, 0.06, 0.38), if (row + col) % 2 == 0 { Color::rgb(147, 62, 53) } else { Color::rgb(120, 51, 48) });
            add_object(target, tile, base + Vec3::new(x, 3.15 - x.abs() * 0.43, z), Vec3::new(0.0, 0.0, if x < 0.0 { -0.69 } else { 0.69 }), Vec3::ONE, 0.0);
        }
    }
    // Jardim de entrada e cercado baixo.
    for x in [-3.3, -2.4, 2.4, 3.3] {
        add_object(target, Mesh::cylinder(0.09, 0.07, 0.82, 7, wood), base + Vec3::new(x, 0.0, 2.5), Vec3::ZERO, Vec3::ONE, 0.0);
    }
    add_object(target, Mesh::box_mesh(Vec3::new(2.0, 0.10, 0.10), wood), base + Vec3::new(-2.85, 0.54, 2.5), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::box_mesh(Vec3::new(2.0, 0.10, 0.10), wood), base + Vec3::new(2.85, 0.54, 2.5), Vec3::ZERO, Vec3::ONE, 0.0);
}

fn build_fountain(target: &mut Vec<Object>, dynamic: &mut Vec<Object>) {
    let center = Vec3::new(0.0, terrain_height(0.0, 3.0), 3.0);
    let stone = Color::rgb(191, 198, 184);
    let dark_stone = Color::rgb(118, 143, 144);
    add_object(target, Mesh::cylinder(3.3, 3.15, 0.35, 48, dark_stone), center, Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::torus(2.75, 0.24, 48, 8, stone), center + Vec3::new(0.0, 0.33, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::cylinder(2.35, 2.27, 0.20, 48, stone.shade(0.95)), center + Vec3::new(0.0, 0.42, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::cylinder(0.72, 0.63, 1.15, 32, dark_stone), center + Vec3::new(0.0, 0.57, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::torus(0.66, 0.10, 32, 8, stone), center + Vec3::new(0.0, 1.72, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(dynamic, Mesh::cylinder(0.54, 0.44, 0.035, 36, Color::glow(80, 192, 211, 0.4)), center + Vec3::new(0.0, 1.67, 0.0), Vec3::ZERO, Vec3::ONE, -0.7);
    add_object(target, Mesh::cylinder(0.17, 0.11, 1.18, 12, Color::rgb(192, 190, 162)), center + Vec3::new(0.0, 1.74, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::ellipsoid(Vec3::new(0.22, 0.34, 0.22), 6, 8, Color::rgb(204, 194, 160)), center + Vec3::new(0.0, 2.87, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::torus(1.62, 0.045, 60, 6, Color::glow(130, 217, 224, 0.7)), center + Vec3::new(0.0, 0.48, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
}

fn build_ruins(target: &mut Vec<Object>) {
    let stone = Color::rgb(139, 149, 137);
    for i in 0..9 {
        let x = (i as f32 - 4.0) * 3.4;
        let z = 28.0 + (i % 2) as f32 * 0.6;
        let h = 1.5 + (i % 3) as f32 * 0.45;
        add_object(target, Mesh::box_mesh(Vec3::new(1.2, h, 1.0), stone.shade(0.9 + (i % 3) as f32 * 0.08)), Vec3::new(x, h * 0.5, z), Vec3::new(0.0, i as f32 * 0.2, 0.0), Vec3::ONE, 0.0);
        if i % 2 == 0 {
            add_object(target, Mesh::ellipsoid(Vec3::new(0.8, 0.65, 0.7), 5, 7, Color::rgb(120, 134, 124)), Vec3::new(x + 0.3, h + 0.3, z), Vec3::new(0.0, i as f32, 0.1), Vec3::ONE, 0.0);
        }
    }
    // Portão antigo com runa central.
    for x in [-5.1, 5.1] {
        add_object(target, Mesh::box_mesh(Vec3::new(0.62, 6.0, 0.78), Color::rgb(122, 139, 132)), Vec3::new(x, 3.0, 27.4), Vec3::ZERO, Vec3::ONE, 0.0);
    }
    add_object(target, Mesh::box_mesh(Vec3::new(10.8, 0.75, 0.85), Color::rgb(126, 141, 136)), Vec3::new(0.0, 5.8, 27.4), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::crystal(0.62, 1.65, Color::glow(111, 228, 218, 1.3)), Vec3::new(0.0, 4.1, 27.0), Vec3::ZERO, Vec3::ONE, 0.0);
}

fn build_lake(target: &mut Vec<Object>, dynamic: &mut Vec<Object>) {
    let center = Vec3::new(14.0, 0.16, 2.0);
    // Superfície elíptica feita por anéis triangulados; a ondulação é animada no shader.
    let mut water = Mesh::default();
    let rings = 5;
    let segments = 56;
    for ring in 0..rings {
        let r0 = ring as f32 * 0.20;
        let r1 = (ring + 1) as f32 * 0.20;
        for s in 0..segments {
            let a = s as f32 * std::f32::consts::TAU / segments as f32;
            let b = (s + 1) as f32 * std::f32::consts::TAU / segments as f32;
            let p = |r: f32, t: f32| Vec3::new(t.cos() * 6.2 * r, 0.0, t.sin() * 4.3 * r);
            water.quad(p(r0, a), p(r1, a), p(r1, b), p(r0, b), Color::glow(53, 163, 190, 0.24 + ring as f32 * 0.025));
        }
    }
    add_object(target, Mesh::torus(1.0, 0.12, 56, 7, Color::rgb(144, 174, 140)), center, Vec3::ZERO, Vec3::new(6.2, 1.0, 4.3), 0.0);
    add_object(dynamic, water, center, Vec3::ZERO, Vec3::ONE, -0.6);
    // Pedras claras na margem.
    for i in 0..30 {
        let a = i as f32 * std::f32::consts::TAU / 30.0;
        let pos = center + Vec3::new(a.cos() * (6.55 + hash2(i, 77) * 0.6), 0.12, a.sin() * (4.55 + hash2(i, 18) * 0.6));
        add_object(target, Mesh::ellipsoid(Vec3::new(0.36, 0.20, 0.32), 4, 6, Color::rgb(147, 158, 143)), pos, Vec3::new(0.0, a, 0.2), Vec3::ONE, 0.0);
    }
}

fn build_torch(target: &mut Vec<Object>, dynamic: &mut Vec<Object>, pos: Vec3) {
    add_object(target, Mesh::cylinder(0.13, 0.09, 1.45, 8, Color::rgb(100, 61, 43)), pos, Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::box_mesh(Vec3::new(0.42, 0.10, 0.42), Color::rgb(85, 55, 44)), pos + Vec3::new(0.0, 1.42, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(dynamic, Mesh::ellipsoid(Vec3::new(0.17, 0.30, 0.17), 6, 7, Color::glow(255, 175, 74, 1.9)), pos + Vec3::new(0.0, 1.75, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(dynamic, Mesh::cone(0.14, 0.46, 8, Color::glow(255, 225, 141, 2.0)), pos + Vec3::new(0.0, 1.78, 0.0), Vec3::ZERO, Vec3::ONE, 0.0);
}

fn build_crystal_target(target: &mut Vec<Object>, dynamic: &mut Vec<Object>, position: Vec3, color: Color, seed: usize) {
    let stone = Color::rgb(104, 124, 126);
    add_object(target, Mesh::cylinder(0.62, 0.48, 0.40, 8, stone), position, Vec3::ZERO, Vec3::ONE, 0.0);
    add_object(target, Mesh::torus(0.46, 0.07, 20, 6, Color::rgb(180, 176, 144)), position + Vec3::Y * 0.39, Vec3::ZERO, Vec3::ONE, 0.0);
    let crystal = Mesh::crystal(0.72, 1.42, color);
    add_object(dynamic, crystal, position + Vec3::Y * 0.52, Vec3::ZERO, Vec3::ONE, 0.0);
    for i in 0..3 {
        let a = (i as f32 / 3.0) * std::f32::consts::TAU + seed as f32;
        let shard = Mesh::crystal(0.24, 0.48, color.shade(0.85));
        add_object(dynamic, shard, position + Vec3::new(a.cos() * 0.88, 0.65 + i as f32 * 0.18, a.sin() * 0.88), Vec3::new(0.0, a, 0.2), Vec3::splat(0.75), 0.0);
    }
}

fn build_world() -> (Vec<GpuVertex>, Vec<Object>, Vec<Vec3>) {
    let mut ground = Mesh::default();
    build_terrain(&mut ground);
    let sky = build_sky();
    let mut static_objects = Vec::new();
    let mut dynamic_objects = Vec::new();
    let mut obstacles = Vec::new();
    build_grass(&mut static_objects);
    build_fountain(&mut static_objects, &mut dynamic_objects);
    build_house(&mut static_objects);
    obstacles.push(Vec3::new(-11.0, 10.5, 2.8));
    build_lake(&mut static_objects, &mut dynamic_objects);
    build_ruins(&mut static_objects);

    // Bosque com árvores de copas arredondadas e pinheiros, em vez de cones genéricos.
    let trees = [
        (-24.0, -8.0, 1.35, false), (-19.0, -16.0, 1.45, true), (-12.0, -18.0, 1.05, false),
        (-5.0, -20.0, 1.5, true), (5.0, -20.0, 1.25, false), (14.0, -17.0, 1.45, true),
        (22.0, -13.0, 1.5, false), (25.0, -4.0, 1.1, true), (25.0, 11.0, 1.6, false),
        (20.0, 21.0, 1.2, true), (13.0, 29.0, 1.45, false), (5.0, 32.0, 1.25, true),
        (-5.0, 31.0, 1.5, false), (-16.0, 28.0, 1.35, true), (-24.0, 21.0, 1.4, false),
        (-27.0, 9.0, 1.5, true), (-23.0, 2.0, 1.25, false), (-16.0, -3.0, 1.0, true),
        (17.0, -7.0, 1.2, false), (23.0, 3.0, 1.1, true), (-18.0, 16.0, 1.2, false),
    ];
    for (i, (x, z, s, autumn)) in trees.iter().enumerate() {
        let pos = Vec3::new(*x, terrain_height(*x, *z), *z);
        add_object(&mut static_objects, Mesh::ellipsoid(Vec3::new(1.12 * *s, 0.035, 0.94 * *s), 4, 10, Color::rgb(48, 76, 58)), pos + Vec3::Y * 0.035, Vec3::ZERO, Vec3::ONE, 0.0);
        build_tree(&mut static_objects, pos, *s, *autumn, i as f32 * 0.7);
        obstacles.push(Vec3::new(*x, *z, 1.3 * s));
    }
    let pines = [(-27.0, -2.0), (-20.0, 32.0), (26.0, 28.0), (28.0, 17.0), (7.0, 34.0), (-8.0, -20.0), (18.0, -18.0)];
    for (i, (x, z)) in pines.iter().enumerate() {
        let pos = Vec3::new(*x, terrain_height(*x, *z), *z);
        let size = 0.9 + (i % 3) as f32 * 0.2;
        add_object(&mut static_objects, Mesh::ellipsoid(Vec3::new(0.88 * size, 0.03, 0.82 * size), 4, 9, Color::rgb(48, 76, 58)), pos + Vec3::Y * 0.035, Vec3::ZERO, Vec3::ONE, 0.0);
        build_pine(&mut static_objects, pos, size, i as f32 * 0.5);
        obstacles.push(Vec3::new(*x, *z, 0.9));
    }

    // Runas flutuantes que o jogador pode despertar.
    let crystal_positions = [Vec3::new(-5.0, 0.0, 10.5), Vec3::new(5.6, 0.0, 10.0), Vec3::new(0.0, 0.0, 18.5)];
    let crystal_colors = [Color::glow(106, 221, 245, 1.35), Color::glow(197, 126, 246, 1.4), Color::glow(244, 190, 95, 1.35)];
    for i in 0..3 {
        let p = crystal_positions[i];
        let p = Vec3::new(p.x, terrain_height(p.x, p.z), p.z);
        build_crystal_target(&mut static_objects, &mut dynamic_objects, p, crystal_colors[i], i);
        obstacles.push(Vec3::new(p.x, p.z, 0.95));
    }

    // Flores, cogumelos, pedras, samambaias e pequenas clareiras.
    for i in 0..90 {
        let x = (hash2(i, 4) - 0.5) * 39.0;
        let z = (hash2(i, 21) - 0.5) * 39.0;
        let d = Vec2::new(x, z).distance(Vec2::new(0.0, 3.0));
        if d < 6.0 || Vec2::new(x, z).distance(Vec2::new(14.0, 2.0)) < 7.5 || (x.abs() < 1.7 && z < 3.0 && z > -8.5) { continue; }
        let color = match i % 5 {
            0 => Color::rgb(248, 157, 175), 1 => Color::rgb(245, 208, 112), 2 => Color::rgb(177, 154, 235),
            3 => Color::rgb(239, 235, 213), _ => Color::rgb(238, 129, 97),
        };
        add_flower(&mut static_objects, Vec3::new(x, terrain_height(x, z), z), 0.65 + hash2(i, 32) * 0.6, color, i as usize);
    }
    for i in 0..35 {
        let x = (hash2(i, 61) - 0.5) * 50.0;
        let z = (hash2(i, 74) - 0.5) * 42.0;
        let pos = Vec3::new(x, terrain_height(x, z), z);
        let col = Color::rgb(119 + (i % 4) as u8 * 7, 122 + (i % 3) as u8 * 7, 112 + (i % 5) as u8 * 7);
        add_object(&mut static_objects, Mesh::ellipsoid(Vec3::new(0.38, 0.22, 0.31) * (0.75 + hash2(i, 101) * 0.9), 4, 6, col), pos, Vec3::new(0.0, i as f32 * 0.7, 0.2), Vec3::ONE, 0.0);
    }
    for i in 0..14 {
        let x = if i % 2 == 0 { -4.6 } else { 4.6 };
        let z = -2.0 + i as f32 * 2.25;
        build_torch(&mut static_objects, &mut dynamic_objects, Vec3::new(x, terrain_height(x, z), z));
    }
    build_torch(&mut static_objects, &mut dynamic_objects, Vec3::new(-13.0, terrain_height(-13.0, 9.0), 9.0));
    build_torch(&mut static_objects, &mut dynamic_objects, Vec3::new(-9.0, terrain_height(-9.0, 9.0), 9.0));

    // Ruínas laterais e penhascos em camadas no horizonte.
    for side in [-1.0_f32, 1.0] {
        for i in 0..10 {
            let z = -18.0 + i as f32 * 5.8;
            let x = side * (30.0 + (i % 3) as f32 * 1.1);
            let h = 4.5 + hash2(i, if side < 0.0 { 9 } else { 12 }) * 4.0;
            add_object(&mut static_objects, Mesh::ellipsoid(Vec3::new(2.7, h, 2.6), 5, 7, Color::rgb(121, 149, 140)), Vec3::new(x, h * 0.45, z), Vec3::new(0.0, i as f32, 0.0), Vec3::ONE, 0.0);
        }
    }

    // Nuvens e sol no domo celeste: ficam atrás dos elementos do vale e não recebem fog.
    let mut cloud_a = Mesh::ellipsoid(Vec3::new(7.5, 1.8, 3.1), 5, 9, Color::rgb(234, 242, 232));
    set_sky_material(&mut cloud_a);
    add_object(&mut static_objects, cloud_a, Vec3::new(-27.0, 22.0, 30.0), Vec3::new(0.0, 0.4, 0.1), Vec3::ONE, 0.0);
    let mut cloud_b = Mesh::ellipsoid(Vec3::new(6.0, 1.4, 2.8), 5, 9, Color::rgb(244, 244, 231));
    set_sky_material(&mut cloud_b);
    add_object(&mut static_objects, cloud_b, Vec3::new(22.0, 25.0, 14.0), Vec3::new(0.0, -0.5, 0.0), Vec3::ONE, 0.0);
    let mut sun = Mesh::ellipsoid(Vec3::new(2.3, 2.3, 2.3), 8, 12, Color::glow(255, 239, 188, 1.5));
    set_sky_material(&mut sun);
    add_object(&mut static_objects, sun, Vec3::new(-39.0, 48.0, 52.0), Vec3::ZERO, Vec3::ONE, 0.0);

    let mut world_vertices = sky.vertices;
    world_vertices.extend_from_slice(&ground.vertices);
    for obj in &static_objects { append_object(&mut world_vertices, obj, 0.0); }
    (world_vertices, dynamic_objects, obstacles)
}

#[derive(Default)]
struct InputState {
    down: HashSet<KeyCode>,
    just_pressed: HashSet<KeyCode>,
    right_mouse: bool,
    left_clicked: bool,
    mouse_delta: Vec2,
    wheel: f32,
}
impl InputState {
    fn begin_frame(&mut self) {
        self.just_pressed.clear();
        self.left_clicked = false;
        self.mouse_delta = Vec2::ZERO;
        self.wheel = 0.0;
    }
    fn pressed(&self, key: KeyCode) -> bool { self.down.contains(&key) }
    fn tapped(&self, key: KeyCode) -> bool { self.just_pressed.contains(&key) }
}

struct Camera {
    yaw: f32,
    pitch: f32,
    distance: f32,
    position: Vec3,
    target: Vec3,
}
impl Camera {
    fn new() -> Self {
        Self { yaw: 0.0, pitch: 0.30, distance: 8.4, position: Vec3::new(0.0, 5.0, -14.0), target: Vec3::new(0.0, 1.3, -6.0) }
    }
    fn update(&mut self, hero: Vec3, dt: f32) {
        let target = hero + Vec3::new(0.0, 1.36, 0.0);
        self.target = self.target.lerp(target, 1.0 - (-9.0 * dt).exp());
        let horizontal = self.distance * self.pitch.cos();
        let desired = self.target + Vec3::new(self.yaw.sin() * horizontal, self.distance * self.pitch.sin() + 0.5, -self.yaw.cos() * horizontal);
        self.position = self.position.lerp(desired, 1.0 - (-7.5 * dt).exp());
    }
    fn view_proj(&self, aspect: f32) -> Mat4 {
        Mat4::perspective_rh(56.0_f32.to_radians(), aspect.max(0.2), 0.08, 150.0)
            * Mat4::look_at_rh(self.position, self.target, Vec3::Y)
    }
}

struct Hero {
    pos: Vec3,
    velocity: Vec3,
    yaw: f32,
    move_phase: f32,
    attack: f32,
    attack_cooldown: f32,
    stamina: f32,
    health: i32,
    grounded: bool,
    invulnerability: f32,
}
impl Hero {
    fn new() -> Self {
        Self { pos: Vec3::new(0.0, terrain_height(0.0, -7.0), -7.0), velocity: Vec3::ZERO, yaw: 0.0,
            move_phase: 0.0, attack: 0.0, attack_cooldown: 0.0, stamina: 100.0, health: 5, grounded: true, invulnerability: 0.0 }
    }
}

struct Particle {
    pos: Vec3,
    velocity: Vec3,
    life: f32,
    max_life: f32,
    color: Color,
    size: f32,
}

struct Game {
    world_vertices: Vec<GpuVertex>,
    dynamic_objects: Vec<Object>,
    obstacles: Vec<Vec3>,
    hero: Hero,
    camera: Camera,
    crystals: [bool; 3],
    crystal_positions: [Vec3; 3],
    particles: Vec<Particle>,
    elapsed: f32,
    objective_complete: bool,
    show_help: f32,
}
impl Game {
    fn new() -> Self {
        let (world_vertices, dynamic_objects, obstacles) = build_world();
        Self {
            world_vertices, dynamic_objects, obstacles,
            hero: Hero::new(), camera: Camera::new(), crystals: [false; 3],
            crystal_positions: [Vec3::new(-5.0, 0.0, 10.5), Vec3::new(5.6, 0.0, 10.0), Vec3::new(0.0, 0.0, 18.5)],
            particles: Vec::new(), elapsed: 0.0, objective_complete: false, show_help: 9.0,
        }
    }
    fn update(&mut self, dt: f32, input: &InputState) {
        self.elapsed += dt;
        self.show_help = (self.show_help - dt).max(0.0);
        self.hero.attack_cooldown = (self.hero.attack_cooldown - dt).max(0.0);
        self.hero.attack = (self.hero.attack - dt / 0.62).max(0.0);
        self.hero.invulnerability = (self.hero.invulnerability - dt).max(0.0);

        if input.right_mouse {
            self.camera.yaw -= input.mouse_delta.x * 0.0065;
            self.camera.pitch = (self.camera.pitch + input.mouse_delta.y * 0.0045).clamp(0.10, 0.72);
        }
        self.camera.yaw += (input.pressed(KeyCode::KeyQ) as i32 as f32 - input.pressed(KeyCode::KeyC) as i32 as f32) * dt * 1.5;
        self.camera.distance = (self.camera.distance - input.wheel * 0.8).clamp(4.6, 13.5);

        let forward = Vec3::new(self.camera.yaw.sin(), 0.0, self.camera.yaw.cos());
        let right = Vec3::new(forward.z, 0.0, -forward.x);
        let mut movement = Vec3::ZERO;
        if input.pressed(KeyCode::KeyW) || input.pressed(KeyCode::ArrowUp) { movement += forward; }
        if input.pressed(KeyCode::KeyS) || input.pressed(KeyCode::ArrowDown) { movement -= forward; }
        if input.pressed(KeyCode::KeyD) || input.pressed(KeyCode::ArrowRight) { movement += right; }
        if input.pressed(KeyCode::KeyA) || input.pressed(KeyCode::ArrowLeft) { movement -= right; }
        if movement.length_squared() > 0.001 { movement = movement.normalize(); }
        let sprinting = (input.pressed(KeyCode::ShiftLeft) || input.pressed(KeyCode::ShiftRight)) && self.hero.stamina > 1.0 && movement.length_squared() > 0.0;
        let speed = if sprinting { 6.7 } else { 4.1 };
        if sprinting { self.hero.stamina = (self.hero.stamina - dt * 22.0).max(0.0); }
        else { self.hero.stamina = (self.hero.stamina + dt * 15.0).min(100.0); }
        let desired = movement * speed;
        let accel = if movement.length_squared() > 0.0 { 13.0 } else { 17.0 };
        self.hero.velocity.x += (desired.x - self.hero.velocity.x) * (1.0 - (-accel * dt).exp());
        self.hero.velocity.z += (desired.z - self.hero.velocity.z) * (1.0 - (-accel * dt).exp());
        if movement.length_squared() > 0.0 {
            self.hero.yaw = self.hero.yaw.lerp_angle(movement.x.atan2(movement.z), 1.0 - (-13.0 * dt).exp());
            self.hero.move_phase += dt * if sprinting { 13.0 } else { 9.0 };
        }
        if input.tapped(KeyCode::Space) && self.hero.grounded {
            self.hero.velocity.y = 6.2;
            self.hero.grounded = false;
        }
        self.hero.velocity.y -= 17.5 * dt;
        let mut next = self.hero.pos + self.hero.velocity * dt;
        next.x = next.x.clamp(-WORLD_LIMIT, WORLD_LIMIT);
        next.z = next.z.clamp(-21.5, 30.5);
        self.resolve_collisions(&mut next);
        let floor = terrain_height(next.x, next.z);
        if next.y <= floor {
            next.y = floor;
            self.hero.velocity.y = 0.0;
            self.hero.grounded = true;
        }
        self.hero.pos = next;

        if (input.tapped(KeyCode::KeyJ) || input.left_clicked) && self.hero.attack_cooldown <= 0.0 {
            self.hero.attack = 1.0;
            self.hero.attack_cooldown = 0.57;
        }
        if input.tapped(KeyCode::KeyE) {
            self.interact_crystal();
        }
        self.update_particles(dt);
        self.camera.update(self.hero.pos, dt);
    }
    fn resolve_collisions(&self, candidate: &mut Vec3) {
        for obstacle in &self.obstacles {
            let center = Vec2::new(obstacle.x, obstacle.y);
            let mut delta = Vec2::new(candidate.x, candidate.z) - center;
            let minimum = obstacle.z + 0.48;
            let d2 = delta.length_squared();
            if d2 < minimum * minimum {
                if d2 < 0.0001 { delta = Vec2::X; }
                let push = delta.normalize() * (minimum - d2.sqrt().max(0.001));
                candidate.x += push.x;
                candidate.z += push.y;
            }
        }
        // A fonte é uma estrutura sólida; a área interna permanece alcançável pelo caminho ao sul.
        let mut d = Vec2::new(candidate.x, candidate.z) - Vec2::new(0.0, 3.0);
        if d.length_squared() < 2.35 * 2.35 {
            if d.length_squared() < 0.001 { d = Vec2::new(0.0, -1.0); }
            let p = d.normalize() * 2.35;
            candidate.x = p.x;
            candidate.z = 3.0 + p.y;
        }
    }
    fn interact_crystal(&mut self) {
        if self.objective_complete { return; }
        for i in 0..3 {
            let p = self.crystal_positions[i];
            let d = Vec2::new(self.hero.pos.x - p.x, self.hero.pos.z - p.z).length();
            if d < 2.2 && !self.crystals[i] {
                self.crystals[i] = true;
                self.spawn_burst(p + Vec3::Y * 1.2, i);
                if self.crystals.iter().all(|v| *v) {
                    self.objective_complete = true;
                    self.spawn_victory();
                }
                return;
            }
        }
    }
    fn spawn_burst(&mut self, center: Vec3, index: usize) {
        let palette = [Color::rgb(104, 223, 245), Color::rgb(204, 133, 247), Color::rgb(255, 207, 106)];
        let color = palette[index % 3];
        for i in 0..42 {
            let a = i as f32 * 2.399_963_1;
            let up = (hash2(i, index as i32 + 14) * 2.0 - 0.35).clamp(-0.3, 1.4);
            let dir = Vec3::new(a.cos(), up, a.sin()).normalize();
            let speed = 1.2 + hash2(i, index as i32 + 41) * 3.8;
            self.particles.push(Particle { pos: center, velocity: dir * speed, life: 0.85 + hash2(i, 9) * 0.65, max_life: 1.5, color, size: 0.045 + hash2(i, 23) * 0.07 });
        }
    }
    fn spawn_victory(&mut self) {
        for i in 0..110 {
            let a = i as f32 * 2.399_963_1;
            let y = (hash2(i, 88) * 2.0 - 0.2).clamp(-0.1, 1.6);
            let d = Vec3::new(a.cos(), y, a.sin()).normalize();
            self.particles.push(Particle { pos: Vec3::new(0.0, 3.5, 3.0), velocity: d * (2.0 + hash2(i, 17) * 4.2), life: 2.2, max_life: 2.2, color: Color::rgb(255, 222, 136), size: 0.035 + hash2(i, 5) * 0.06 });
        }
    }
    fn update_particles(&mut self, dt: f32) {
        for p in &mut self.particles {
            p.life -= dt;
            p.velocity.y -= 2.0 * dt;
            p.pos += p.velocity * dt;
        }
        self.particles.retain(|p| p.life > 0.0);
    }
    fn dynamic_vertices(&self) -> Vec<GpuVertex> {
        let mut out = Vec::with_capacity(self.dynamic_objects.iter().map(|o| o.mesh.vertices.len()).sum::<usize>() + 9_000);
        for (i, obj) in self.dynamic_objects.iter().enumerate() {
            let mut animated = Object {
                mesh: obj.mesh.clone(),
                transform: obj.transform,
                sway: obj.sway,
            };
            // Cristais e chamas têm leve levitação, sem afetar as bases.
            if i < 15 { animated.transform.position.y += (self.elapsed * 1.8 + i as f32).sin() * 0.09; animated.transform.rotation.y += self.elapsed * 0.28; }
            append_object(&mut out, &animated, self.elapsed);
        }
        self.append_hero(&mut out);
        for p in &self.particles {
            let fade = (p.life / p.max_life).clamp(0.0, 1.0);
            let color = Color { r: p.color.r * fade, g: p.color.g * fade, b: p.color.b * fade, emission: 1.8 * fade };
            let mesh = Mesh::ellipsoid(Vec3::splat(p.size * (0.65 + fade * 0.35)), 4, 5, color);
            append_object(&mut out, &Object { mesh, transform: Transform::new(p.pos, Vec3::ZERO, Vec3::ONE), sway: 0.0 }, self.elapsed);
        }
        out
    }
    fn append_hero(&self, out: &mut Vec<GpuVertex>) {
        let hero = &self.hero;
        let phase = hero.move_phase;
        let moving = hero.velocity.xz().length() > 0.25;
        let stride = if moving { phase.sin() * 0.38 } else { 0.0 };
        let bob = if moving { phase.mul_add(2.0, 0.0).cos().abs() * 0.055 } else { 0.0 };
        let root = hero.pos + Vec3::Y * bob;
        let yaw = hero.yaw;
        let base = Quat::from_rotation_y(yaw);
        let local = |p: Vec3| root + base * p;
        let draw = |out: &mut Vec<GpuVertex>, mesh: Mesh, pos: Vec3, rot: Vec3, scale: Vec3| {
            let q = base * Quat::from_euler(EulerRot::XYZ, rot.x, rot.y, rot.z);
            for v in &mesh.vertices {
                let p = q * (Vec3::from_array(v.position) * scale) + pos;
                let n = (q * Vec3::from_array(v.normal)).normalize_or_zero();
                out.push(GpuVertex::new(p, n, Color { r: v.color[0], g: v.color[1], b: v.color[2], emission: v.color[3] }, v.sway));
            }
        };
        let tunic = Color::rgb(58, 132, 88);
        let tunic_light = Color::rgb(86, 167, 105);
        let leather = Color::rgb(106, 67, 44);
        let skin = Color::rgb(235, 186, 145);
        let hair = Color::rgb(112, 67, 45);
        let gold = Color::rgb(225, 184, 91);
        let metal = Color::rgb(197, 213, 219);
        // Sombra de contato estilizada sob o herói.
        draw(out, Mesh::ellipsoid(Vec3::new(0.48, 0.018, 0.36), 4, 8, Color::rgb(49, 71, 56)), root + Vec3::Y * 0.035, Vec3::ZERO, Vec3::ONE);
        // Botas e pernas articuladas.
        for side in [-1.0_f32, 1.0] {
            let swing = if side < 0.0 { stride } else { -stride };
            let leg_pos = local(Vec3::new(side * 0.20, 0.50, 0.0));
            draw(out, Mesh::ellipsoid(Vec3::new(0.19, 0.35, 0.20), 6, 8, Color::rgb(75, 81, 70)), leg_pos + Vec3::new(0.0, -0.08, 0.0), Vec3::new(swing, 0.0, 0.0), Vec3::ONE);
            draw(out, Mesh::ellipsoid(Vec3::new(0.22, 0.14, 0.31), 5, 7, leather), leg_pos + Vec3::new(0.0, -0.32, 0.11), Vec3::new(swing, 0.0, 0.0), Vec3::ONE);
        }
        // Túnica arredondada com gola, faixa e fivela.
        draw(out, Mesh::ellipsoid(Vec3::new(0.47, 0.57, 0.34), 8, 10, tunic), local(Vec3::new(0.0, 1.05, 0.0)), Vec3::ZERO, Vec3::ONE);
        draw(out, Mesh::cone(0.52, 0.42, 10, tunic_light), local(Vec3::new(0.0, 0.72, 0.0)), Vec3::ZERO, Vec3::ONE);
        draw(out, Mesh::cylinder(0.34, 0.34, 0.10, 12, leather), local(Vec3::new(0.0, 0.86, 0.0)), Vec3::ZERO, Vec3::ONE);
        draw(out, Mesh::box_mesh(Vec3::new(0.18, 0.18, 0.08), gold), local(Vec3::new(0.0, 0.87, 0.35)), Vec3::ZERO, Vec3::ONE);
        // Cachecol vermelho e ombreiras.
        draw(out, Mesh::ellipsoid(Vec3::new(0.50, 0.13, 0.36), 5, 8, Color::rgb(181, 76, 62)), local(Vec3::new(0.0, 1.48, 0.0)), Vec3::ZERO, Vec3::ONE);
        draw(out, Mesh::ellipsoid(Vec3::new(0.24, 0.18, 0.28), 5, 7, gold.shade(0.94)), local(Vec3::new(-0.40, 1.34, 0.0)), Vec3::ZERO, Vec3::ONE);
        draw(out, Mesh::ellipsoid(Vec3::new(0.24, 0.18, 0.28), 5, 7, gold.shade(0.94)), local(Vec3::new(0.40, 1.34, 0.0)), Vec3::ZERO, Vec3::ONE);
        // Cabeça expressiva, cabelo e capuz.
        let head = local(Vec3::new(0.0, 1.95, 0.0));
        draw(out, Mesh::ellipsoid(Vec3::new(0.44, 0.48, 0.41), 9, 12, skin), head, Vec3::ZERO, Vec3::ONE);
        draw(out, Mesh::ellipsoid(Vec3::new(0.45, 0.22, 0.43), 6, 9, hair), head + base * Vec3::new(0.0, 0.30, -0.10), Vec3::ZERO, Vec3::ONE);
        draw(out, Mesh::ellipsoid(Vec3::new(0.46, 0.16, 0.43), 6, 9, tunic.shade(0.9)), head + base * Vec3::new(0.0, 0.42, -0.01), Vec3::new(-0.12, 0.0, 0.0), Vec3::ONE);
        // Olhos e sobrancelhas posicionados à frente do rosto.
        for side in [-1.0_f32, 1.0] {
            draw(out, Mesh::ellipsoid(Vec3::new(0.045, 0.068, 0.025), 5, 6, Color::rgb(46, 54, 52)), head + base * Vec3::new(side * 0.15, 0.02, 0.382), Vec3::ZERO, Vec3::ONE);
            draw(out, Mesh::ellipsoid(Vec3::new(0.064, 0.018, 0.025), 4, 6, hair), head + base * Vec3::new(side * 0.15, 0.12, 0.38), Vec3::ZERO, Vec3::ONE);
        }
        draw(out, Mesh::ellipsoid(Vec3::new(0.075, 0.045, 0.035), 4, 6, skin.shade(0.84)), head + base * Vec3::new(0.0, -0.12, 0.405), Vec3::ZERO, Vec3::ONE);
        // Braços e luvas.
        let attack_t = hero.attack;
        let swing = if attack_t > 0.0 { (1.0 - attack_t) * 2.5 - 0.5 } else { -0.28 };
        let right_arm_pos = local(Vec3::new(0.54, 1.25, 0.06));
        let left_arm_pos = local(Vec3::new(-0.54, 1.24, 0.04));
        draw(out, Mesh::ellipsoid(Vec3::new(0.19, 0.37, 0.20), 6, 8, skin), right_arm_pos, Vec3::new(swing, 0.0, -0.30), Vec3::ONE);
        draw(out, Mesh::ellipsoid(Vec3::new(0.19, 0.36, 0.20), 6, 8, skin), left_arm_pos, Vec3::new(-0.12, 0.0, 0.35), Vec3::ONE);
        draw(out, Mesh::ellipsoid(Vec3::new(0.17, 0.16, 0.17), 5, 7, leather), right_arm_pos + base * Vec3::new(0.02, -0.27, 0.04), Vec3::ZERO, Vec3::ONE);
        draw(out, Mesh::ellipsoid(Vec3::new(0.17, 0.16, 0.17), 5, 7, leather), left_arm_pos + base * Vec3::new(-0.02, -0.27, 0.04), Vec3::ZERO, Vec3::ONE);
        // Espada: lâmina facetada, guarda dourada e pomo.
        let sword_angle = swing + 0.28;
        let sword_pos = local(Vec3::new(0.72, 1.03, 0.25));
        draw(out, Mesh::box_mesh(Vec3::new(0.105, 0.98, 0.10), metal), sword_pos, Vec3::new(0.0, sword_angle, -0.38), Vec3::ONE);
        draw(out, Mesh::box_mesh(Vec3::new(0.34, 0.085, 0.14), gold), sword_pos + base * Vec3::new(0.0, -0.30, 0.0), Vec3::new(0.0, sword_angle, -0.38), Vec3::ONE);
        draw(out, Mesh::cylinder(0.075, 0.065, 0.32, 7, leather), sword_pos + base * Vec3::new(0.0, -0.60, 0.0), Vec3::new(0.0, sword_angle, 0.0), Vec3::ONE);
        // Escudo redondo nas costas/lado esquerdo.
        let shield = Mesh::ellipsoid(Vec3::new(0.34, 0.42, 0.13), 7, 9, Color::rgb(143, 91, 57));
        draw(out, shield, local(Vec3::new(-0.60, 1.08, -0.18)), Vec3::new(0.0, 0.0, -0.12), Vec3::ONE);
        draw(out, Mesh::ellipsoid(Vec3::new(0.22, 0.28, 0.045), 6, 8, Color::rgb(87, 130, 139)), local(Vec3::new(-0.60, 1.08, -0.29)), Vec3::ZERO, Vec3::ONE);
    }
}

trait LerpAngle { fn lerp_angle(self, target: f32, t: f32) -> f32; }
impl LerpAngle for f32 {
    fn lerp_angle(self, target: f32, t: f32) -> f32 {
        let delta = (target - self + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        self + delta * t
    }
}
trait Vec3XZ { fn xz(self) -> Vec2; }
impl Vec3XZ for Vec3 { fn xz(self) -> Vec2 { Vec2::new(self.x, self.z) } }

struct UiBuilder {
    vertices: Vec<GpuVertex>,
}
impl UiBuilder {
    fn new() -> Self { Self { vertices: Vec::new() } }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color, screen: Vec2) {
        if w <= 0.0 || h <= 0.0 { return; }
        let x0 = x / screen.x * 2.0 - 1.0;
        let x1 = (x + w) / screen.x * 2.0 - 1.0;
        let y0 = 1.0 - y / screen.y * 2.0;
        let y1 = 1.0 - (y + h) / screen.y * 2.0;
        let c = color;        let a = Vec3::new(x0, y0, 0.0); let b = Vec3::new(x1, y0, 0.0); let d = Vec3::new(x0, y1, 0.0); let e = Vec3::new(x1, y1, 0.0);
        self.vertices.push(GpuVertex::new(a, Vec3::Z, c, 0.0)); self.vertices.push(GpuVertex::new(d, Vec3::Z, c, 0.0)); self.vertices.push(GpuVertex::new(b, Vec3::Z, c, 0.0));
        self.vertices.push(GpuVertex::new(b, Vec3::Z, c, 0.0)); self.vertices.push(GpuVertex::new(d, Vec3::Z, c, 0.0)); self.vertices.push(GpuVertex::new(e, Vec3::Z, c, 0.0));
    }
    fn panel(&mut self, x: f32, y: f32, w: f32, h: f32, screen: Vec2) {
        self.rect(x + 3.0, y + 4.0, w, h, Color::rgb(15, 32, 35), screen);
        self.rect(x, y, w, h, Color::rgb(27, 49, 47), screen);
        self.rect(x + 2.0, y + 2.0, w - 4.0, 2.0, Color::rgb(119, 151, 120), screen);
    }
    fn text(&mut self, text: &str, x: f32, y: f32, scale: f32, color: Color, screen: Vec2) {
        let mut cursor = x;
        for ch in text.chars() {
            if ch == ' ' { cursor += scale * 4.0; continue; }
            let rows = glyph(ch);
            for (ry, row) in rows.iter().enumerate() {
                for rx in 0..5 {
                    if row & (1 << (4 - rx)) != 0 {
                        self.rect(cursor + rx as f32 * scale, y + ry as f32 * scale, scale, scale, color, screen);
                    }
                }
            }
            cursor += scale * 6.0;
        }
    }
    fn heart(&mut self, x: f32, y: f32, scale: f32, active: bool, screen: Vec2) {
        let rows: [u16; 7] = [0b01100110, 0b11111111, 0b11111111, 0b11111111, 0b01111110, 0b00111100, 0b00011000];
        let color = if active { Color::rgb(232, 84, 87) } else { Color::rgb(88, 103, 100) };
        for (ry, row) in rows.iter().enumerate() {
            for rx in 0..8 {
                if row & (1 << (7 - rx)) != 0 { self.rect(x + rx as f32 * scale, y + ry as f32 * scale, scale, scale, color, screen); }
            }
        }
    }
    fn build(game: &Game, width: u32, height: u32, fps: f32) -> Vec<GpuVertex> {
        let screen = Vec2::new(width as f32, height as f32);
        let mut ui = Self::new();
        let s = (width as f32 / 1280.0).clamp(0.72, 1.35);
        // HUD de vida e resistência.
        ui.panel(24.0 * s, 22.0 * s, 253.0 * s, 82.0 * s, screen);
        ui.text("CORACAO", 43.0 * s, 33.0 * s, 2.0 * s, Color::rgb(230, 224, 192), screen);
        for i in 0..5 { ui.heart(45.0 * s + i as f32 * 28.0 * s, 58.0 * s, 2.35 * s, i < game.hero.health as usize, screen); }
        ui.text("FOLEGO", 43.0 * s, 113.0 * s, 1.6 * s, Color::rgb(213, 221, 194), screen);
        ui.rect(43.0 * s, 128.0 * s, 185.0 * s, 9.0 * s, Color::rgb(32, 54, 48), screen);
        ui.rect(45.0 * s, 130.0 * s, 181.0 * s * game.hero.stamina / 100.0, 5.0 * s, Color::rgb(210, 185, 99), screen);

        // Objetivo e progresso das três runas.
        ui.panel(width as f32 - 330.0 * s, 22.0 * s, 306.0 * s, 90.0 * s, screen);
        ui.text("A LENDA DA FONTE", width as f32 - 310.0 * s, 34.0 * s, 1.85 * s, Color::rgb(236, 213, 151), screen);
        ui.text(if game.objective_complete { "RUNAS DESPERTAS" } else { "DESPERTE AS RUNAS" }, width as f32 - 310.0 * s, 61.0 * s, 1.65 * s, Color::rgb(224, 232, 210), screen);
        for i in 0..3 {
            let x = width as f32 - (74.0 - i as f32 * 0.0) * s - (2 - i) as f32 * 28.0 * s;
            let c = match i { 0 => Color::rgb(104, 221, 241), 1 => Color::rgb(197, 126, 236), _ => Color::rgb(243, 188, 91) };
            ui.rect(x, 86.0 * s, 15.0 * s, 10.0 * s, if game.crystals[i] { c } else { Color::rgb(64, 83, 79) }, screen);
        }

        // Bússola e marcador de direção.
        ui.panel(width as f32 * 0.5 - 92.0 * s, 20.0 * s, 184.0 * s, 37.0 * s, screen);
        ui.text("N", width as f32 * 0.5 - 7.0 * s, 30.0 * s, 2.0 * s, Color::rgb(244, 220, 159), screen);
        ui.rect(width as f32 * 0.5 - 1.0 * s, 45.0 * s, 2.0 * s, 6.0 * s, Color::rgb(228, 117, 85), screen);

        // Minimap simples com a posição do herói, fonte, chalé e cristais.
        let mx = width as f32 - 173.0 * s; let my = 135.0 * s; let mw = 148.0 * s;
        ui.panel(mx, my, mw, mw, screen);
        ui.rect(mx + 10.0 * s, my + 10.0 * s, 128.0 * s, 128.0 * s, Color::rgb(60, 103, 76), screen);
        ui.rect(mx + 61.0 * s, my + 61.0 * s, 26.0 * s, 26.0 * s, Color::rgb(145, 153, 130), screen);
        ui.rect(mx + 71.0 * s, my + 72.0 * s, 7.0 * s, 7.0 * s, Color::rgb(228, 217, 177), screen);
        ui.rect(mx + 32.0 * s, my + 89.0 * s, 10.0 * s, 8.0 * s, Color::rgb(192, 130, 94), screen);
        for i in 0..3 {
            let p = game.crystal_positions[i];
            let px = mx + (64.0 + p.x * 2.0) * s;
            let py = my + (74.0 - p.z * 2.0) * s;
            let c = if game.crystals[i] { Color::rgb(101, 112, 92) } else { Color::rgb(133, 220, 225) };
            ui.rect(px, py, 5.0 * s, 5.0 * s, c, screen);
        }
        let hx = mx + (64.0 + game.hero.pos.x * 2.0) * s;
        let hy = my + (74.0 - game.hero.pos.z * 2.0) * s;
        ui.rect(hx - 3.0 * s, hy - 3.0 * s, 8.0 * s, 8.0 * s, Color::rgb(255, 232, 160), screen);

        // Faixa inferior com contexto e controles.
        let bottom_y = height as f32 - 66.0 * s;
        ui.panel(width as f32 * 0.5 - 275.0 * s, bottom_y, 550.0 * s, 42.0 * s, screen);
        let hint = nearest_hint(game);
        ui.text(hint, width as f32 * 0.5 - 255.0 * s, bottom_y + 14.0 * s, 1.55 * s, Color::rgb(239, 225, 190), screen);
        ui.text("WASD MOVER   SHIFT CORRER   ESPACO PULAR   J GOLPE   E RITUAL   Q/C CAMERA", 28.0 * s, height as f32 - 19.0 * s, 1.15 * s, Color::rgb(224, 228, 204), screen);

        if game.show_help > 0.0 {
            let alpha = (game.show_help / 1.3).clamp(0.0, 1.0);
            ui.panel(width as f32 * 0.5 - 208.0 * s, height as f32 * 0.5 + 100.0 * s, 416.0 * s, 54.0 * s, screen);
            ui.text("EXPLORE E DESPERTE AS TRES RUNAS", width as f32 * 0.5 - 184.0 * s, height as f32 * 0.5 + 120.0 * s, 1.65 * s,
                Color { r: 0.94 * alpha, g: 0.88 * alpha, b: 0.69 * alpha, emission: 0.0 }, screen);
        }
        if game.objective_complete {
            ui.panel(width as f32 * 0.5 - 185.0 * s, 78.0 * s, 370.0 * s, 54.0 * s, screen);
            ui.text("A FONTE VOLTOU A BRILHAR!", width as f32 * 0.5 - 162.0 * s, 97.0 * s, 1.8 * s, Color::rgb(255, 227, 151), screen);
        }
        // Indicador discreto de FPS no canto inferior direito.
        if fps > 0.0 {
            ui.text(&format!("{:02} FPS", fps.round() as u32), width as f32 - 81.0 * s, height as f32 - 20.0 * s, 1.15 * s, Color::rgb(195, 213, 187), screen);
        }
        ui.vertices
    }
}

fn nearest_hint(game: &Game) -> &'static str {
    for i in 0..3 {
        if game.crystals[i] { continue; }
        let p = game.crystal_positions[i];
        if Vec2::new(game.hero.pos.x - p.x, game.hero.pos.z - p.z).length() < 2.7 { return "E  DESPERTAR RUNA"; }
    }
    "A FONTE AGUARDA POR VOCE"
}

fn glyph(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [14, 17, 17, 31, 17, 17, 17], 'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14], 'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31], 'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15], 'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14], 'J' => [7, 2, 2, 2, 18, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17], 'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17], 'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14], 'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13], 'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30], 'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14], 'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10], 'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4], 'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14], '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31], '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2], '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14], '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14], '9' => [14, 17, 17, 15, 1, 1, 14],
        '!' => [4, 4, 4, 4, 4, 0, 4], ':' => [0, 4, 4, 0, 4, 4, 0],
        '.' => [0, 0, 0, 0, 0, 6, 6], ',' => [0, 0, 0, 0, 4, 4, 8],
        '-' => [0, 0, 0, 31, 0, 0, 0], '+' => [0, 4, 4, 31, 4, 4, 0],
        _ => [0; 7],
    }
}

const SHADER: &str = r#"
struct Globals {
    view_proj: mat4x4<f32>,
    camera: vec4<f32>,
    sun_time: vec4<f32>,
    fog: vec4<f32>,
};
@group(0) @binding(0) var<uniform> globals: Globals;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) sway: f32,
};
struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
};
struct FragmentIn {
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @builtin(front_facing) front_facing: bool,
};
@vertex
fn vs_main(input: VertexIn) -> VertexOut {
    var out: VertexOut;
    var p = input.position;
    if (input.sway > 0.001) {
        let wind = sin(globals.sun_time.w * 1.7 + p.x * 0.35 + p.z * 0.26);
        p.x = p.x + wind * input.sway * max(p.y, 0.0) * 0.035;
        p.z = p.z + cos(globals.sun_time.w * 2.1 + p.z * 0.22) * input.sway * max(p.y, 0.0) * 0.018;
    } else if (input.sway < -0.001) {
        p.y = p.y + sin(globals.sun_time.w * 2.4 + p.x * 0.8 + p.z * 0.6) * abs(input.sway) * 0.075;
    }
    out.world = p;
    out.normal = normalize(input.normal);
    out.color = input.color;
    out.clip = globals.view_proj * vec4<f32>(p, 1.0);
    return out;
}
@fragment
fn fs_main(input: FragmentIn) -> @location(0) vec4<f32> {
    var n = normalize(input.normal);
    if (!input.front_facing) { n = -n; }
    let sun = normalize(globals.sun_time.xyz);
    let ndl = max(dot(n, sun), 0.0);
    let wrap = max((dot(n, sun) + 0.25) / 1.25, 0.0) * 0.22;
    let ambient = mix(vec3<f32>(0.23, 0.30, 0.24), vec3<f32>(0.59, 0.70, 0.70), clamp(n.y * 0.5 + 0.5, 0.0, 1.0));
    let band = select(0.58, select(0.82, 1.04, ndl > 0.72), ndl > 0.28);
    let light = ambient + vec3<f32>(1.0, 0.92, 0.79) * (0.68 * band + wrap);
    let view_dir = normalize(globals.camera.xyz - input.world);
    let rim = pow(1.0 - max(dot(n, view_dir), 0.0), 3.0) * 0.075;
    var color = input.color.rgb * light + input.color.rgb * max(input.color.a, 0.0) * 1.2 + vec3<f32>(0.54, 0.78, 0.77) * rim;
    if (input.color.a < -0.5) { color = input.color.rgb; }
    let dist = distance(input.world, globals.camera.xyz);
    let fog = select(smoothstep(globals.fog.w, globals.fog.w + 42.0, dist), 0.0, input.color.a < -0.5);
    color = mix(color, globals.fog.rgb, fog);
    return vec4<f32>(color, 1.0);
}

struct UiOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};
@vertex
fn ui_vs(input: VertexIn) -> UiOut {
    var out: UiOut;
    out.clip = vec4<f32>(input.position.xy, 0.0, 1.0);
    out.color = input.color;
    return out;
}
@fragment
fn ui_fs(input: UiOut) -> @location(0) vec4<f32> {
    return vec4<f32>(input.color.rgb, 1.0);
}
"#;

struct App {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    depth_view: wgpu::TextureView,
    scene_pipeline: wgpu::RenderPipeline,
    ui_pipeline: wgpu::RenderPipeline,
    globals_buffer: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    world_buffer: wgpu::Buffer,
    world_vertex_count: u32,
    scene_buffer: wgpu::Buffer,
    scene_capacity: usize,
    ui_buffer: wgpu::Buffer,
    ui_capacity: usize,
    game: Game,
    input: InputState,
    last_frame: Instant,
    fps_timer: f32,
    fps_frames: u32,
    fps: f32,
    last_cursor: Option<PhysicalPosition<f64>>,
}

impl App {
    async fn new(window: Arc<Window>) -> Result<Self, String> {
        let size = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            dx12_shader_compiler: Default::default(),
            flags: wgpu::InstanceFlags::default(),
            gles_minor_version: wgpu::Gles3MinorVersion::Automatic,
        });
        let surface = instance.create_surface(window.clone()).map_err(|e| format!("Falha ao criar superfície gráfica: {e}"))?;
        let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }).await.ok_or_else(|| "Nenhum adaptador gráfico compatível foi encontrado. Atualize o driver de vídeo.".to_string())?;
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("Forja de Reinos GPU"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
        }, None).await.map_err(|e| format!("Falha ao inicializar GPU: {e}"))?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps.formats.iter().copied().find(|f| f.is_srgb()).unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);
        let depth_view = create_depth_view(&device, config.width, config.height);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("Forja shader"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let globals_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Uniformes de cena"), size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Layout de uniformes"), entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None,
            }],
        });
        let globals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Bind de uniformes"), layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals_buffer.as_entire_binding() }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Layout principal"), bind_group_layouts: &[&globals_layout], push_constant_ranges: &[],
        });
        let vertex_layout = vertex_layout();
        let scene_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Cena 3D estilizada"), layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: "vs_main", buffers: &[vertex_layout.clone()] },
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: "fs_main", targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::REPLACE), write_mask: wgpu::ColorWrites::ALL })] }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth24Plus, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::Less, stencil: Default::default(), bias: Default::default() }),
            multisample: wgpu::MultisampleState::default(), multiview: None,
        });
        let ui_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Interface 2D"), layout: None,
            vertex: wgpu::VertexState { module: &shader, entry_point: "ui_vs", buffers: &[vertex_layout] },
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: "ui_fs", targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })] }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: None, multisample: wgpu::MultisampleState::default(), multiview: None,
        });

        let game = Game::new();
        let world_bytes = bytemuck::cast_slice(&game.world_vertices);
        let world_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("Geometria estática do mundo"), contents: world_bytes, usage: wgpu::BufferUsages::VERTEX });
        let world_vertex_count = game.world_vertices.len() as u32;
        let scene_buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("Vertices dinâmicos"), size: 4 * 1024 * 1024, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let ui_buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("Vertices HUD"), size: 512 * 1024, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Ok(Self {
            window, surface, device, queue, config, depth_view, scene_pipeline, ui_pipeline, globals_buffer, globals_bind,
            world_buffer, world_vertex_count, scene_buffer, scene_capacity: 4 * 1024 * 1024, ui_buffer, ui_capacity: 512 * 1024,
            game, input: InputState::default(), last_frame: Instant::now(), fps_timer: 0.0, fps_frames: 0, fps: 60.0, last_cursor: None,
        })
    }
    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 { return; }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.depth_view = create_depth_view(&self.device, width, height);
    }
    fn frame(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.04);
        self.last_frame = now;
        self.fps_timer += dt;
        self.fps_frames += 1;
        if self.fps_timer >= 0.5 {
            self.fps = self.fps_frames as f32 / self.fps_timer.max(0.001);
            self.fps_timer = 0.0;
            self.fps_frames = 0;
        }
        self.game.update(dt, &self.input);
        self.input.begin_frame();

        let aspect = self.config.width as f32 / self.config.height.max(1) as f32;
        let globals = Globals {
            view_proj: self.game.camera.view_proj(aspect).to_cols_array_2d(),
            camera: [self.game.camera.position.x, self.game.camera.position.y, self.game.camera.position.z, 1.0],
            sun_time: [SUN_DIR.x, SUN_DIR.y, SUN_DIR.z, self.game.elapsed],
            fog: [SKY.x * 0.92, SKY.y * 0.94, SKY.z, 31.0],
        };
        self.queue.write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        let mut dynamic = self.game.dynamic_vertices();
        if dynamic.len() > MAX_SCENE_VERTICES { dynamic.truncate(MAX_SCENE_VERTICES); }
        let scene_bytes = bytemuck::cast_slice(&dynamic);
        if scene_bytes.len() > self.scene_capacity {
            self.scene_capacity = scene_bytes.len().next_power_of_two();
            self.scene_buffer = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("Vertices dinâmicos redimensionados"), size: self.scene_capacity as u64, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        }
        if !scene_bytes.is_empty() { self.queue.write_buffer(&self.scene_buffer, 0, scene_bytes); }

        let ui = UiBuilder::build(&self.game, self.config.width, self.config.height, self.fps);
        let ui_bytes = bytemuck::cast_slice(&ui);
        if ui_bytes.len() > self.ui_capacity {
            self.ui_capacity = ui_bytes.len().next_power_of_two();
            self.ui_buffer = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("HUD redimensionado"), size: self.ui_capacity as u64, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        }
        if !ui_bytes.is_empty() { self.queue.write_buffer(&self.ui_buffer, 0, ui_bytes); }

        let output = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => { self.resize(self.config.width, self.config.height); return; }
            Err(wgpu::SurfaceError::OutOfMemory) => { eprintln!("Memória de vídeo esgotada."); return; }
            Err(wgpu::SurfaceError::Timeout) => return,
        };
        let view = output.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("Frame Forja") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Renderização do mundo"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.58, g: 0.79, b: 0.91, a: 1.0 }), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &self.depth_view, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
                timestamp_writes: None, occlusion_query_set: None,
            });
            // A cena está em um único lote de vértices; HUD é desenhado por cima sem profundidade.
            pass.set_pipeline(&self.scene_pipeline);
            pass.set_bind_group(0, &self.globals_bind, &[]);
            pass.set_vertex_buffer(0, self.world_buffer.slice(..));
            pass.draw(0..self.world_vertex_count, 0..1);
            pass.set_vertex_buffer(0, self.scene_buffer.slice(..));
            pass.draw(0..dynamic.len() as u32, 0..1);
            pass.set_pipeline(&self.ui_pipeline);
            pass.set_vertex_buffer(0, self.ui_buffer.slice(..));
            pass.draw(0..ui.len() as u32, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
        output.present();
    }
}

fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32];
    wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<GpuVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &ATTRS }
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Depth buffer"), size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Depth24Plus,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[],
    });
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn handle_key(input: &mut InputState, key: KeyCode, state: ElementState, repeat: bool) {
    match state {
        ElementState::Pressed => {
            if !repeat && !input.down.contains(&key) { input.just_pressed.insert(key); }
            input.down.insert(key);
        }
        ElementState::Released => { input.down.remove(&key); }
    }
}

fn main() {
    let event_loop = match EventLoop::new() {
        Ok(loop_) => loop_,
        Err(e) => { eprintln!("Não foi possível iniciar o loop do Windows: {e}"); return; }
    };
    let window = match WindowBuilder::new()
        .with_title("Forja de Reinos | A Lenda da Fonte")
        .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
        .with_min_inner_size(LogicalSize::new(960, 540))
        .with_resizable(true)
        .build(&event_loop) {
        Ok(w) => Arc::new(w),
        Err(e) => { eprintln!("Não foi possível criar a janela: {e}"); return; }
    };
    let mut app = match pollster::block_on(App::new(window.clone())) {
        Ok(app) => app,
        Err(e) => { eprintln!("Falha ao iniciar Forja de Reinos: {e}"); return; }
    };

    let _ = event_loop.run(move |event, target| {
        target.set_control_flow(ControlFlow::Poll);
        match event {
            Event::WindowEvent { window_id, event } if window_id == app.window.id() => match event {
                WindowEvent::CloseRequested => target.exit(),
                WindowEvent::Resized(size) => app.resize(size.width, size.height),
                WindowEvent::ScaleFactorChanged { .. } => {
                    let size = app.window.inner_size(); app.resize(size.width, size.height);
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    if let PhysicalKey::Code(code) = event.physical_key {
                        handle_key(&mut app.input, code, event.state, event.repeat);
                        if code == KeyCode::Escape && event.state == ElementState::Pressed { target.exit(); }
                    }
                }
                WindowEvent::MouseInput { state, button, .. } => match button {
                    MouseButton::Right => {
                        app.input.right_mouse = state == ElementState::Pressed;
                        if app.input.right_mouse {
                            let _ = app.window.set_cursor_grab(CursorGrabMode::Confined).or_else(|_| app.window.set_cursor_grab(CursorGrabMode::Locked));
                            app.window.set_cursor_visible(false);
                        } else {
                            let _ = app.window.set_cursor_grab(CursorGrabMode::None);
                            app.window.set_cursor_visible(true);
                            app.last_cursor = None;
                        }
                    }
                    MouseButton::Left => { app.input.left_clicked = state == ElementState::Pressed; }
                    _ => {}
                },
                WindowEvent::CursorMoved { position, .. } => {
                    if let Some(last) = app.last_cursor {
                        if app.input.right_mouse {
                            app.input.mouse_delta += Vec2::new((position.x - last.x) as f32, (position.y - last.y) as f32);
                        }
                    }
                    app.last_cursor = Some(position);
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    app.input.wheel += match delta { MouseScrollDelta::LineDelta(_, y) => y, MouseScrollDelta::PixelDelta(p) => (p.y / 42.0) as f32 };
                }
                WindowEvent::RedrawRequested => app.frame(),
                _ => {}
            },
            Event::AboutToWait => app.window.request_redraw(),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_world_has_finite_geometry_and_expected_scale() {
        let (vertices, dynamic, obstacles) = build_world();
        assert!(vertices.len() > 35_000, "o vale precisa conter terreno e estruturas suficientes");
        assert!(vertices.len() < 1_000_000, "o orçamento de geometria estática não pode explodir");
        assert!(!dynamic.is_empty(), "a cena precisa ter água, runas e luzes animadas");
        assert!(obstacles.len() >= 20, "as árvores e estruturas precisam registrar colisores");
        assert!(vertices.iter().all(|v| v.position.iter().all(|n| n.is_finite())));
        assert!(vertices.iter().all(|v| v.normal.iter().all(|n| n.is_finite())));
    }

    #[test]
    fn game_starts_with_consistent_quest_state() {
        let game = Game::new();
        assert_eq!(game.hero.health, 5);
        assert_eq!(game.hero.stamina, 100.0);
        assert_eq!(game.crystals, [false, false, false]);
        assert!(!game.objective_complete);
        assert!(game.hero.pos.x.is_finite() && game.hero.pos.z.is_finite());
    }

    #[test]
    fn angle_interpolation_takes_short_path_across_wrap() {
        let a = 3.10_f32;
        let b = -3.10_f32;
        let mid = a.lerp_angle(b, 0.5);
        assert!(mid.abs() > 3.0, "a interpolação deve cruzar o limite de PI pelo caminho curto");
    }

    #[test]
    fn waking_three_runes_completes_the_objective() {
        let mut game = Game::new();
        for i in 0..3 {
            let p = game.crystal_positions[i];
            game.hero.pos = Vec3::new(p.x, terrain_height(p.x, p.z), p.z - 1.8);
            game.interact_crystal();
            assert!(game.crystals[i], "a runa {i} deveria ser ativada ao chegar perto");
        }
        assert!(game.objective_complete);
        assert_eq!(game.crystals, [true, true, true]);
    }

    #[test]
    fn jump_starts_only_when_grounded() {
        let mut game = Game::new();
        let mut input = InputState::default();
        input.just_pressed.insert(winit::keyboard::KeyCode::Space);
        game.update(1.0 / 60.0, &input);
        assert!(game.hero.velocity.y > 0.0);
        assert!(!game.hero.grounded);
    }

    #[test]
    fn wgsl_shader_parses_and_validates() {
        let module = naga::front::wgsl::parse_str(SHADER).expect("shader WGSL precisa ser sintaticamente valido");
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        validator.validate(&module).expect("shader precisa passar pela validacao de tipos e estagios");
    }
}