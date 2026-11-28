#![windows_subsystem = "windows"]

//! Forja de Reinos — protótipo nativo em Rust.
//! Renderização 3D por rasterizador próprio em CPU; minifb é usado apenas
//! para a janela e entrada. Não há engine de jogo nem runtime externo.

use minifb::{Key, KeyRepeat, MouseButton, MouseMode, Scale, ScaleMode, Window, WindowOptions};
use std::time::{Instant};

const WIDTH: usize = 960;
const HEIGHT: usize = 540;
const FOV: f32 = 1.05;
const NEAR: f32 = 0.12;

#[derive(Clone, Copy, Debug, Default)]
struct V3 { x: f32, y: f32, z: f32 }
impl V3 {
    const fn new(x: f32, y: f32, z: f32) -> Self { Self { x, y, z } }
    fn dot(self, b: Self) -> f32 { self.x*b.x + self.y*b.y + self.z*b.z }
    fn cross(self, b: Self) -> Self { Self::new(self.y*b.z-self.z*b.y, self.z*b.x-self.x*b.z, self.x*b.y-self.y*b.x) }
    fn len(self) -> f32 { self.dot(self).sqrt() }
    fn norm(self) -> Self { let l=self.len().max(0.00001); self*(1.0/l) }
    fn rotate_y(self, a: f32) -> Self { let (s,c)=a.sin_cos(); Self::new(self.x*c+self.z*s, self.y, -self.x*s+self.z*c) }
}
use std::ops::{Add, AddAssign, Mul, Sub};
impl Add for V3 { type Output=Self; fn add(self,b:Self)->Self { Self::new(self.x+b.x,self.y+b.y,self.z+b.z) } }
impl AddAssign for V3 { fn add_assign(&mut self,b:Self) { *self=*self+b; } }
impl Sub for V3 { type Output=Self; fn sub(self,b:Self)->Self { Self::new(self.x-b.x,self.y-b.y,self.z-b.z) } }
impl Mul<f32> for V3 { type Output=Self; fn mul(self,s:f32)->Self { Self::new(self.x*s,self.y*s,self.z*s) } }

#[derive(Clone, Copy)]
struct Color { r:f32, g:f32, b:f32 }
impl Color {
    const fn rgb(r:u8,g:u8,b:u8)->Self { Self{r:r as f32/255.0,g:g as f32/255.0,b:b as f32/255.0} }
    fn shade(self,k:f32)->Self { Self{r:self.r*k,g:self.g*k,b:self.b*k} }
    fn pack(self)->u32 { let r=(self.r.clamp(0.0,1.0)*255.0) as u32; let g=(self.g.clamp(0.0,1.0)*255.0) as u32; let b=(self.b.clamp(0.0,1.0)*255.0) as u32; (r<<16)|(g<<8)|b }
    fn mix(self,b:Self,t:f32)->Self { Self{r:self.r+(b.r-self.r)*t,g:self.g+(b.g-self.g)*t,b:self.b+(b.b-self.b)*t} }
}

#[derive(Clone, Copy)]
struct Vertex { p:V3, color:Color }
#[derive(Clone, Copy)]
struct Triangle { a:Vertex, b:Vertex, c:Vertex }
#[derive(Default)]
struct Mesh { tris:Vec<Triangle> }
impl Mesh {
    fn tri(&mut self,a:V3,b:V3,c:V3,color:Color) {
        self.tris.push(Triangle{a:Vertex{p:a,color},b:Vertex{p:b,color},c:Vertex{p:c,color}});
    }
    fn quad(&mut self,a:V3,b:V3,c:V3,d:V3,color:Color) { self.tri(a,b,c,color); self.tri(a,c,d,color); }
    fn cube(size:V3,color:Color)->Self {
        let mut m=Self::default(); let x=size.x*0.5; let y=size.y*0.5; let z=size.z*0.5;
        let p=[V3::new(-x,-y,-z),V3::new(x,-y,-z),V3::new(x,y,-z),V3::new(-x,y,-z),V3::new(-x,-y,z),V3::new(x,-y,z),V3::new(x,y,z),V3::new(-x,y,z)];
        m.quad(p[0],p[3],p[2],p[1],color); m.quad(p[4],p[5],p[6],p[7],color);
        m.quad(p[0],p[4],p[7],p[3],color.shade(0.78)); m.quad(p[1],p[2],p[6],p[5],color.shade(0.68));
        m.quad(p[3],p[7],p[6],p[2],color.shade(1.12)); m.quad(p[0],p[1],p[5],p[4],color.shade(0.86)); m
    }
    fn cylinder(radius:f32,height:f32,color:Color,n:usize)->Self {
        let mut m=Self::default(); let y0=0.0; let y1=height;
        for i in 0..n { let a=i as f32/n as f32*std::f32::consts::TAU; let b=(i+1) as f32/n as f32*std::f32::consts::TAU;
            let p0=V3::new(a.cos()*radius,y0,a.sin()*radius); let p1=V3::new(b.cos()*radius,y0,b.sin()*radius);
            let p2=V3::new(b.cos()*radius,y1,b.sin()*radius); let p3=V3::new(a.cos()*radius,y1,a.sin()*radius);
            let k=0.82+0.18*((a+b)*0.5).cos().abs(); m.quad(p0,p1,p2,p3,color.shade(k));
            m.tri(V3::new(0.0,y0,0.0),p1,p0,color.shade(0.72));
            m.tri(V3::new(0.0,y1,0.0),p3,p2,color.shade(1.12));
        } m
    }
    fn cone(radius:f32,height:f32,color:Color,n:usize)->Self {
        let mut m=Self::default(); let tip=V3::new(0.0,height,0.0);
        for i in 0..n { let a=i as f32/n as f32*std::f32::consts::TAU; let b=(i+1) as f32/n as f32*std::f32::consts::TAU;
            let p=V3::new(a.cos()*radius,0.0,a.sin()*radius); let q=V3::new(b.cos()*radius,0.0,b.sin()*radius);
            m.tri(p,q,tip,color.shade(0.82+0.18*a.cos().abs()));
        } m
    }
    fn crystal(width:f32,height:f32,color:Color)->Self {
        let mut m=Self::default(); let r=width*0.5; let top=V3::new(0.0,height,0.0); let bot=V3::new(0.0,0.0,0.0);
        let p=[V3::new(0.0,height*0.48,-r),V3::new(r,height*0.48,0.0),V3::new(0.0,height*0.48,r),V3::new(-r,height*0.48,0.0)];
        for i in 0..4 { let j=(i+1)%4; m.tri(p[i],p[j],top,color.shade(if i%2==0 {1.2}else{0.86})); m.tri(p[j],p[i],bot,color.shade(0.55)); }
        m
    }
    fn roof()->Self {
        let mut m=Self::default(); let c=Color::rgb(91,48,42);
        let a=V3::new(-1.15,0.0,-0.85); let b=V3::new(1.15,0.0,-0.85); let d=V3::new(-1.15,0.0,0.85); let e=V3::new(1.15,0.0,0.85);
        let ridge0=V3::new(0.0,0.85,-0.85); let ridge1=V3::new(0.0,0.85,0.85);
        m.quad(a,ridge0,ridge1,d,c.shade(1.08)); m.quad(ridge0,b,e,ridge1,c.shade(0.78));
        m.tri(a,b,ridge0,c.shade(0.9)); m.tri(d,ridge1,e,c.shade(0.72)); m
    }
}

#[derive(Clone, Copy)]
struct Transform { pos:V3, yaw:f32, scale:V3 }
impl Transform {
    fn point(self,p:V3)->V3 { V3::new(p.x*self.scale.x,p.y*self.scale.y,p.z*self.scale.z).rotate_y(self.yaw)+self.pos }
}
struct Object { mesh:Mesh, transform:Transform }
fn object(mesh:Mesh,pos:V3,yaw:f32,scale:V3)->Object { Object{mesh,transform:Transform{pos,yaw,scale}} }

struct Camera { pos:V3, target:V3, yaw:f32, pitch:f32, distance:f32 }
impl Camera {
    fn basis(&self)->(V3,V3,V3) {
        let forward=(self.target-self.pos).norm(); let right=V3::new(0.0,1.0,0.0).cross(forward).norm(); let up=forward.cross(right).norm(); (right,up,forward)
    }
    fn project(&self,p:V3)->Option<(f32,f32,f32)> {
        let (right,up,forward)=self.basis(); let d=p-self.pos; let x=d.dot(right); let y=d.dot(up); let z=d.dot(forward);
        if z<NEAR { return None; } let focal=(HEIGHT as f32*0.5)/(FOV*0.5).tan();
        Some((WIDTH as f32*0.5+x*focal/z,HEIGHT as f32*0.5-y*focal/z,z))
    }
    fn update(&mut self,player:V3) {
        self.target=player+V3::new(0.0,1.25,0.0);
        let horizontal=self.distance*self.pitch.cos();
        self.pos=self.target+V3::new(self.yaw.sin()*horizontal,self.distance*self.pitch.sin()+1.0,-self.yaw.cos()*horizontal);
    }
}

struct Renderer { pixels:Vec<u32>, depth:Vec<f32> }
impl Renderer {
    fn new()->Self { Self{pixels:vec![0;WIDTH*HEIGHT],depth:vec![f32::INFINITY;WIDTH*HEIGHT]} }
    fn clear(&mut self) {
        for y in 0..HEIGHT { let t=y as f32/HEIGHT as f32; let c=Color::rgb(37,74,105).mix(Color::rgb(145,174,174),t); let p=c.pack();
            let row=y*WIDTH; self.pixels[row..row+WIDTH].fill(p);
        }
        self.depth.fill(f32::INFINITY);
    }
    fn draw(&mut self,mesh:&Mesh,transform:Transform,camera:&Camera) {
        for tri in &mesh.tris {
            let wa=transform.point(tri.a.p); let wb=transform.point(tri.b.p); let wc=transform.point(tri.c.p);
            let pa=camera.project(wa); let pb=camera.project(wb); let pc=camera.project(wc);
            let (Some(a),Some(b),Some(c))=(pa,pb,pc) else { continue; };
            let normal=(wb-wa).cross(wc-wa).norm(); let light=V3::new(-0.45,0.9,-0.35).norm();
            let mut brightness=0.34+0.66*normal.dot(light).max(0.0);
            brightness*=1.0-(a.2.min(b.2).min(c.2)/75.0).clamp(0.0,0.26);
            let base=tri.a.color.mix(tri.b.color,0.5).mix(tri.c.color,0.333); let shaded=base.shade(brightness);
            self.raster((a.0,a.1,a.2),(b.0,b.1,b.2),(c.0,c.1,c.2),shaded);
        }
    }
    fn raster(&mut self,a:(f32,f32,f32),b:(f32,f32,f32),c:(f32,f32,f32),color:Color) {
        let edge=|p:(f32,f32),q:(f32,f32),r:(f32,f32)| (r.0-p.0)*(q.1-p.1)-(r.1-p.1)*(q.0-p.0);
        let area=edge((a.0,a.1),(b.0,b.1),(c.0,c.1)); if area.abs()<0.01 { return; }
        let minx=a.0.min(b.0).min(c.0).floor().max(0.0) as usize; let maxx=a.0.max(b.0).max(c.0).ceil().min((WIDTH-1) as f32) as usize;
        let miny=a.1.min(b.1).min(c.1).floor().max(0.0) as usize; let maxy=a.1.max(b.1).max(c.1).ceil().min((HEIGHT-1) as f32) as usize;
        if minx>maxx || miny>maxy { return; }
        let inv=1.0/area; let packed=color.pack();
        for y in miny..=maxy { for x in minx..=maxx {
            let p=(x as f32+0.5,y as f32+0.5); let w0=edge((b.0,b.1),(c.0,c.1),p)*inv; let w1=edge((c.0,c.1),(a.0,a.1),p)*inv; let w2=1.0-w0-w1;
            if w0>=-0.001 && w1>=-0.001 && w2>=-0.001 {
                let z=a.2*w0+b.2*w1+c.2*w2; let idx=y*WIDTH+x;
                if z<self.depth[idx] { self.depth[idx]=z; self.pixels[idx]=packed; }
            }
        }}
    }
    fn rect(&mut self,x:usize,y:usize,w:usize,h:usize,color:u32) {
        let x1=(x+w).min(WIDTH); let y1=(y+h).min(HEIGHT);
        for yy in y.min(HEIGHT)..y1 { let start=yy*WIDTH+x.min(WIDTH); self.pixels[start..yy*WIDTH+x1].fill(color); }
    }
    fn hud(&mut self,hp:i32,attack:f32) {
        // Painel translúcido simulado e cinco corações pixelados.
        self.rect(19,18,176,35,0x16262e);
        let heart:[[u8;9];8]=[
            [0,1,1,0,0,1,1,0,0],[1,1,1,1,1,1,1,1,0],[1,1,1,1,1,1,1,1,1],
            [1,1,1,1,1,1,1,1,1],[0,1,1,1,1,1,1,1,0],[0,0,1,1,1,1,1,0,0],
            [0,0,0,1,1,1,0,0,0],[0,0,0,0,1,0,0,0,0]];
        for i in 0..5 { let color=if i<hp as usize {0xef5965}else{0x59636a}; for (y,row) in heart.iter().enumerate(){ for (x,v) in row.iter().enumerate(){ if *v!=0 { self.rect(31+i*29+x*2,27+y*2,2,2,color); } } } }
        if attack>0.0 { self.rect(32,75,((attack.clamp(0.0,1.0))*90.0) as usize,4,0xe8bd68); }
    }
}

struct Game {
    world:Vec<Object>,
    hero:V3,
    hero_yaw:f32,
    hp:i32,
    attack:f32,
    attack_cooldown:f32,
    move_phase:f32,
    camera:Camera,
    renderer:Renderer,
    last_mouse:Option<(f32,f32)>,
}
impl Game {
    fn new()->Self {
        let mut g=Self {world:Vec::new(),hero:V3::new(0.0,0.0,1.0),hero_yaw:0.0,hp:5,attack:0.0,attack_cooldown:0.0,move_phase:0.0,
            camera:Camera{pos:V3::new(0.0,4.0,-6.0),target:V3::new(0.0,1.0,0.0),yaw:0.0,pitch:0.28,distance:7.5},renderer:Renderer::new(),last_mouse:None};
        g.build_world(); g
    }
    fn add(&mut self,mesh:Mesh,pos:V3,yaw:f32,scale:V3) { self.world.push(object(mesh,pos,yaw,scale)); }
    fn build_world(&mut self) {
        // Clareira e caminho de pedra até a praça.
        let grass=Color::rgb(80,125,76); let dirt=Color::rgb(126,104,69); let stone=Color::rgb(139,143,132);
        self.add(Mesh::cube(V3::new(80.0,0.3,80.0),grass),V3::new(0.0,-0.18,12.0),0.0,V3::new(1.0,1.0,1.0));
        for i in -3..=3 { for j in 0..10 { let c=if (i+j)%3==0 {stone.shade(0.9)}else{stone}; self.add(Mesh::cube(V3::new(0.94,0.10,0.92),c),V3::new(i as f32*0.98,-0.02,j as f32*1.0-3.0),0.0,V3::new(1.0,1.0,1.0)); } }
        // Praça central, fonte rúnica e cristais.
        self.add(Mesh::cylinder(2.15,0.22,Color::rgb(116,125,127),28),V3::new(0.0,0.0,7.0),0.0,V3::new(1.0,1.0,1.0));
        self.add(Mesh::cylinder(1.55,0.48,Color::rgb(145,150,145),28),V3::new(0.0,0.18,7.0),0.0,V3::new(1.0,1.0,1.0));
        self.add(Mesh::cylinder(1.23,0.10,Color::rgb(54,130,151),28),V3::new(0.0,0.62,7.0),0.0,V3::new(1.0,1.0,1.0));
        self.add(Mesh::cylinder(0.28,1.05,Color::rgb(147,158,157),16),V3::new(0.0,0.64,7.0),0.0,V3::new(1.0,1.0,1.0));
        self.add(Mesh::crystal(0.62,1.45,Color::rgb(79,209,229)),V3::new(0.0,1.58,7.0),0.0,V3::new(1.0,1.0,1.0));
        self.add(Mesh::crystal(0.35,0.95,Color::rgb(160,111,232)),V3::new(-2.4,0.42,8.3),0.2,V3::new(1.0,1.0,1.0));
        self.add(Mesh::crystal(0.30,0.75,Color::rgb(87,219,175)),V3::new(2.4,0.35,6.2),-0.4,V3::new(1.0,1.0,1.0));
        // Chalé medieval: paredes, telhado, porta e janelas.
        let wall=Color::rgb(205,180,139); let wood=Color::rgb(91,58,39); let roof=Mesh::roof();
        self.add(Mesh::cube(V3::new(4.3,2.45,3.3),wall),V3::new(-7.5,1.22,11.0),0.0,V3::new(1.0,1.0,1.0));
        self.add(roof,V3::new(-7.5,2.42,11.0),0.0,V3::new(1.0,1.0,1.0));
        self.add(Mesh::cube(V3::new(0.9,1.65,0.10),wood),V3::new(-7.5,0.82,9.30),0.0,V3::new(1.0,1.0,1.0));
        for x in [-8.75,-6.25] { self.add(Mesh::cube(V3::new(0.66,0.66,0.12),Color::rgb(91,174,191)),V3::new(x,1.55,9.28),0.0,V3::new(1.0,1.0,1.0)); }
        // Árvores e arbustos em distribuição definida, formando uma borda de floresta.
        let trees=[(-15.0,2.0,1.0),(15.0,4.0,1.4),(-18.0,10.0,1.7),(18.0,12.0,1.5),(-13.0,18.0,1.4),(13.0,20.0,1.8),(-7.0,24.0,1.0),(7.0,26.0,1.2),(-21.0,22.0,1.7),(21.0,3.0,1.6),(-22.0,-3.0,1.5),(22.0,-5.0,1.4),(-10.0,-8.0,1.3),(11.0,-9.0,1.1),(-17.0,30.0,1.6),(17.0,32.0,1.5)];
        for (i,(x,z,s)) in trees.iter().enumerate() {
            let trunk=Color::rgb(104,72,48); let leaves=if i%3==0 {Color::rgb(55,113,79)}else if i%3==1 {Color::rgb(67,133,84)}else{Color::rgb(83,145,86)};
            self.add(Mesh::cylinder(0.22*s,2.35*s,trunk,8),V3::new(*x,0.0,*z),0.0,V3::new(1.0,1.0,1.0));
            self.add(Mesh::cone(1.25*s,2.7*s,leaves,10),V3::new(*x,1.55*s,*z),0.0,V3::new(1.0,1.0,1.0));
            self.add(Mesh::cone(0.88*s,2.0*s,leaves.shade(1.08),10),V3::new(*x,2.7*s,*z),0.0,V3::new(1.0,1.0,1.0));
        }
        // Pedras, cogumelos e pontos de luz na trilha.
        for i in 0..18 { let x=((i*37)%23) as f32-11.0; let z=((i*19)%31) as f32-5.0; if x.abs()<3.5 && z<10.0 {continue;}
            let rock=Color::rgb(103+(i%4) as u8*7,111+(i%3) as u8*6,103+(i%5) as u8*5);
            self.add(Mesh::cube(V3::new(0.42+(i%3) as f32*0.12,0.22,0.38),rock),V3::new(x,0.08,z),i as f32*0.31,V3::new(1.0,0.7,1.0));
        }
        for i in 0..8 { let x=if i%2==0 {-4.4}else{4.4}; let z=1.0+i as f32*2.0;
            self.add(Mesh::cylinder(0.08,1.05,wood,8),V3::new(x,0.0,z),0.0,V3::new(1.0,1.0,1.0));
            self.add(Mesh::cube(V3::new(0.28,0.25,0.28),Color::rgb(255,187,89)),V3::new(x,1.15,z),0.0,V3::new(1.0,1.0,1.0));
        }
        // Ruínas baixas ao fundo e pequenas flores coloridas.
        for i in 0..9 { let x=(i as f32-4.0)*2.4; self.add(Mesh::cube(V3::new(1.2,0.7+(i%3) as f32*0.32,0.75),Color::rgb(119,123,116)),V3::new(x,0.3,25.0+(i%2) as f32*0.8),0.0,V3::new(1.0,1.0,1.0)); }
        for i in 0..24 { let x=((i*13)%19) as f32-9.0; let z=((i*11)%22) as f32-4.0; let col=if i%3==0 {Color::rgb(222,154,179)}else if i%3==1 {Color::rgb(240,204,113)}else{Color::rgb(166,154,225)};
            self.add(Mesh::cylinder(0.035,0.18,col,5),V3::new(x,0.0,z),0.0,V3::new(1.0,1.0,1.0));
        }
    }
    fn update(&mut self,dt:f32,window:&Window,pressed:&[Key]) {
        let mut dx=0.0; let mut dz=0.0;
        let forward=V3::new(self.camera.yaw.sin(),0.0,self.camera.yaw.cos()); let right=V3::new(forward.z,0.0,-forward.x);
        if window.is_key_down(Key::W) || window.is_key_down(Key::Up) { dx+=forward.x; dz+=forward.z; }
        if window.is_key_down(Key::S) || window.is_key_down(Key::Down) { dx-=forward.x; dz-=forward.z; }
        if window.is_key_down(Key::D) || window.is_key_down(Key::Right) { dx+=right.x; dz+=right.z; }
        if window.is_key_down(Key::A) || window.is_key_down(Key::Left) { dx-=right.x; dz-=right.z; }
        if window.is_key_down(Key::Q) { self.camera.yaw-=dt*1.45; }
        if window.is_key_down(Key::E) { self.camera.yaw+=dt*1.45; }
        if window.is_key_down(Key::Equal) { self.camera.distance=(self.camera.distance-dt*4.0).clamp(4.0,12.0); }
        if window.is_key_down(Key::Minus) { self.camera.distance=(self.camera.distance+dt*4.0).clamp(4.0,12.0); }
        // Arraste com botão direito para orbitar a câmera.
        if window.get_mouse_down(MouseButton::Right) {
            if let Some((mx,my))=window.get_mouse_pos(MouseMode::Pass) { if let Some((ox,oy))=self.last_mouse { self.camera.yaw-=(mx-ox)*0.008; self.camera.pitch=((self.camera.pitch+(my-oy)*0.005).clamp(0.08,0.72)); } self.last_mouse=Some((mx,my)); }
        } else { self.last_mouse=None; }
        let moving=(dx*dx+dz*dz)>0.001;
        if moving { let l=(dx*dx+dz*dz).sqrt(); dx/=l; dz/=l; let speed=if window.is_key_down(Key::LeftShift)||window.is_key_down(Key::RightShift){6.0}else{3.5};
            self.hero.x=(self.hero.x+dx*speed*dt).clamp(-24.0,24.0); self.hero.z=(self.hero.z+dz*speed*dt).clamp(-12.0,34.0); self.hero_yaw=dx.atan2(dz); self.move_phase+=dt*if speed>4.0{13.0}else{8.0};
        }
        self.attack=(self.attack-dt*1.65).max(0.0); self.attack_cooldown=(self.attack_cooldown-dt).max(0.0);
        let attack_pressed=pressed.iter().any(|k|matches!(k,Key::J|Key::Space)) || window.get_mouse_down(MouseButton::Left);
        if attack_pressed && self.attack_cooldown<=0.0 { self.attack=1.0; self.attack_cooldown=0.48; }
        self.camera.update(self.hero);
    }
    fn render(&mut self) {
        self.renderer.clear();
        for obj in &self.world { self.renderer.draw(&obj.mesh,obj.transform,&self.camera); }
        self.draw_hero();
        self.renderer.hud(self.hp,self.attack);
    }
    fn draw_hero(&mut self) {
        let bob=if self.move_phase>0.0 {self.move_phase.sin().abs()*0.045}else{0.0};
        let base=self.hero+V3::new(0.0,bob,0.0); let yaw=self.hero_yaw;
        let skin=Color::rgb(219,169,126); let tunic=Color::rgb(54,98,146); let dark=Color::rgb(39,51,67); let gold=Color::rgb(216,174,91); let metal=Color::rgb(173,190,197);
        let parts=[
            (Mesh::cube(V3::new(0.62,0.78,0.38),tunic),V3::new(0.0,1.05,0.0),V3::new(1.0,1.0,1.0),0.0),
            (Mesh::cube(V3::new(0.42,0.44,0.42),skin),V3::new(0.0,1.68,0.0),V3::new(1.0,1.0,1.0),0.0),
            (Mesh::cube(V3::new(0.22,0.53,0.25),dark),V3::new(-0.19,0.39,0.0),V3::new(1.0,1.0,1.0),0.0),
            (Mesh::cube(V3::new(0.22,0.53,0.25),dark),V3::new(0.19,0.39,0.0),V3::new(1.0,1.0,1.0),0.0),
            (Mesh::cube(V3::new(0.23,0.58,0.25),skin),V3::new(-0.43,1.08,0.0),V3::new(1.0,1.0,1.0),0.0),
            (Mesh::cube(V3::new(0.23,0.58,0.25),skin),V3::new(0.43,1.08,0.0),V3::new(1.0,1.0,1.0),0.0),
            (Mesh::cube(V3::new(0.22,0.18,0.25),gold),V3::new(0.0,0.72,0.205),V3::new(1.0,1.0,1.0),0.0),
        ];
        for (mesh,offset,scale,extra) in parts { let tr=Transform{pos:base+offset.rotate_y(yaw),yaw:yaw+extra,scale}; self.renderer.draw(&mesh,tr,&self.camera); }
        // Espada simples com guarda dourada durante o golpe.
        let swing=if self.attack>0.0 { (1.0-self.attack)*2.2-0.65 } else {-0.35};
        let sword=Mesh::cube(V3::new(0.10,0.88,0.12),metal); let sword_pos=base+V3::new(0.52,1.08,0.22).rotate_y(yaw+swing);
        self.renderer.draw(&sword,Transform{pos:sword_pos,yaw:yaw+swing,scale:V3::new(1.0,1.0,1.0)},&self.camera);
        let guard=Mesh::cube(V3::new(0.36,0.08,0.16),gold); self.renderer.draw(&guard,Transform{pos:sword_pos+V3::new(0.0,-0.24,0.0),yaw:yaw+swing,scale:V3::new(1.0,1.0,1.0)},&self.camera);
    }
}

fn main() {
    let opts=WindowOptions{resize:true,scale:Scale::X1,scale_mode:ScaleMode::AspectRatioStretch,..WindowOptions::default()};
    let mut window=match Window::new("Forja de Reinos | WASD mover · Shift correr · J/Espaço atacar · Botão direito orbitar · Q/E girar · Esc sair",WIDTH,HEIGHT,opts) {
        Ok(w)=>w, Err(e)=>{ eprintln!("Não foi possível criar a janela: {e}"); return; }
    };
    window.set_target_fps(60);
    let mut game=Game::new(); let mut last=Instant::now();
    while window.is_open() && !window.is_key_down(Key::Escape) {
        let now=Instant::now(); let dt=(now-last).as_secs_f32().clamp(0.0,0.05); last=now;
        let pressed=window.get_keys_pressed(KeyRepeat::No);
        game.update(dt,&window,&pressed); game.render();
        if let Err(e)=window.update_with_buffer(&game.renderer.pixels,WIDTH,HEIGHT) { eprintln!("Falha ao atualizar a janela: {e}"); break; }
    }
}