//! The same pictures as the core makes, drawn by the graphics card.
//!
//! One moment of a scene goes through three steps: the solid field (`field.wgsl`),
//! the flat things over it (`sheet.wgsl`), and adding it to the frame, bent by
//! waves and shakes (`frame.wgsl`). After the last moment the halo is laid on and
//! the frame comes out as bytes.

pub mod card;

use bytemuck::{Pod, Zeroable};
use eframe::wgpu;
use glam::{Vec2, Vec3};
use lepka_core::field::Grid;
use lepka_core::film::{Bend, Warp, halo_levels};
use lepka_core::render::{FILL, Lens, Stage};
use lepka_core::sheet::{Sheet, sheets};
use lepka_core::shelf::Image;
use lepka_core::world::{Camera, WAVES};
use std::collections::HashMap;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    v: [[f32; 4]; 12],
    lamps: [[[f32; 4]; 2]; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Frame {
    size: [f32; 4],
    shake: [f32; 4],
    more: [u32; 4],
    bends: [Bend; WAVES],
}

/// What comes out: the four bytes of a dot.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Colours on the way there.
const FINE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Distances need more digits.
const FAR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// What the shader needs from a graphics card, or why it won't do.
pub fn limits(adapter: &wgpu::Adapter) -> Result<wgpu::Limits, String> {
    let l = adapter.limits();
    if l.max_storage_buffers_per_shader_stage < 8 || l.max_color_attachment_bytes_per_sample < 40 {
        return Err(lepka_core::tr!(
            "видеокарта слишком старая: {}. Без неё работают look и shot, а movie считает процессором",
            "this graphics card is too old: {}. look and shot work without one, and movie uses the processor",
            adapter.get_info().name
        ));
    }
    Ok(l)
}

/// Everything whose size depends on the picture's.
struct Canvas {
    size: (u32, u32),
    paint: wgpu::TextureView,
    light: wgpu::TextureView,
    depth: wgpu::TextureView,
    body: wgpu::TextureView,
    sum: [wgpu::TextureView; 2],
    levels: u32,
    /// Halved again and again, then widened back.
    small: Vec<wgpu::TextureView>,
    wide: Vec<wgpu::TextureView>,
    bend: wgpu::BindGroup,
    down: Vec<wgpu::BindGroup>,
    up: Vec<wgpu::BindGroup>,
    develop: wgpu::BindGroup,
}

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    field: wgpu::RenderPipeline,
    film: wgpu::RenderPipeline,
    bend: wgpu::RenderPipeline,
    smaller: wgpu::RenderPipeline,
    wider: wgpu::RenderPipeline,
    develop: wgpu::RenderPipeline,
    field_layout: wgpu::BindGroupLayout,
    film_layout: wgpu::BindGroupLayout,
    frame_layout: wgpu::BindGroupLayout,
    view: wgpu::Buffer,
    frame: wgpu::Buffer,
    size: wgpu::Buffer,
    /// prims, joins, posts, warps, mats, outline, cells, code
    data: Vec<wgpu::Buffer>,
    field_bind: Option<wgpu::BindGroup>,
    /// The grid the card has now.
    grid: Option<Arc<Grid>>,
    sheets: wgpu::Buffer,
    images: wgpu::Buffer,
    dots: wgpu::Buffer,
    /// Pictures the card has, and where their lines in `images` begin.
    shown: HashMap<*const Image, (u32, Arc<Image>)>,
    film_bind: Option<wgpu::BindGroup>,
    canvas: Option<Canvas>,
    /// Something in the frame shines.
    glows: bool,
}

impl Gpu {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Gpu {
        let shader = |label, parts: &[&str]| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(parts.concat().into()) })
        };
        let common = include_str!("common.wgsl");
        let field_s = shader("field", &[include_str!("field.wgsl"), common]);
        let film_s = shader("sheet", &[include_str!("sheet.wgsl"), common]);
        let frame_s = shader("frame", &[include_str!("frame.wgsl")]);
        let buffer = |binding: u32, uniform: bool, both: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: if both { wgpu::ShaderStages::VERTEX_FRAGMENT } else { wgpu::ShaderStages::FRAGMENT },
            ty: wgpu::BindingType::Buffer {
                ty: if uniform { wgpu::BufferBindingType::Uniform } else { wgpu::BufferBindingType::Storage { read_only: true } },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let picture = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let field_layout = layout("field", &(0..9).map(|i| buffer(i, i == 0, false)).collect::<Vec<_>>());
        let film_layout = layout(
            "sheet",
            &[buffer(0, true, true), buffer(1, false, true), buffer(2, false, false), buffer(3, false, false), picture(4), picture(5)],
        );
        let frame_layout = layout("frame", &[buffer(0, true, false), picture(1), picture(2)]);

        let over = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let part = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let add = wgpu::BlendState { color: part, alpha: part };
        let pipeline = |module: &wgpu::ShaderModule, layout: &wgpu::BindGroupLayout, fragment: &str, targets: &[(wgpu::TextureFormat, Option<wgpu::BlendState>)]| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(fragment),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            let targets: Vec<_> = targets.iter().map(|(format, blend)| Some(wgpu::ColorTargetState { format: *format, blend: *blend, write_mask: wgpu::ColorWrites::ALL })).collect();
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module, entry_point: Some("corner"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState { module, entry_point: Some(fragment), compilation_options: Default::default(), targets: &targets }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let uniform = |label, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Gpu {
            field: pipeline(&field_s, &field_layout, "dot_", &[(FINE, None), (FINE, None), (FAR, None), (FINE, None)]),
            film: pipeline(&film_s, &film_layout, "film", &[(FINE, Some(over)), (FINE, Some(over))]),
            bend: pipeline(&frame_s, &frame_layout, "bend", &[(FINE, Some(add)), (FINE, Some(add))]),
            smaller: pipeline(&frame_s, &frame_layout, "smaller", &[(FINE, None)]),
            wider: pipeline(&frame_s, &frame_layout, "wider", &[(FINE, None)]),
            develop: pipeline(&frame_s, &frame_layout, "develop", &[(FORMAT, None)]),
            field_layout,
            film_layout,
            frame_layout,
            view: uniform("view", size_of::<View>()),
            frame: uniform("frame", size_of::<Frame>()),
            size: uniform("size", 16),
            data: (0..8).map(|_| storage(device, 256)).collect(),
            field_bind: None,
            grid: None,
            sheets: storage(device, 256),
            images: storage(device, 256),
            dots: storage(device, 256),
            shown: HashMap::new(),
            film_bind: None,
            canvas: None,
            glows: false,
            device: device.clone(),
            queue: queue.clone(),
        }
    }

    /// Hand a buffer's content over. True when the buffer had to be replaced.
    fn fill(&self, b: &mut wgpu::Buffer, d: &[u8]) -> bool {
        let more = b.size() < d.len() as u64;
        if more {
            *b = storage(&self.device, (d.len() as u64 * 3 / 2).next_multiple_of(256));
        }
        if !d.is_empty() {
            self.queue.write_buffer(b, 0, d);
        }
        more
    }

    /// Hand the solid part of a scene over. Needed again only when something in it has changed.
    pub fn load(&mut self, stage: &Stage, picked: &dyn Fn(u32) -> bool) {
        let f = &stage.body.field;
        let mut prims = f.prims.clone();
        for p in &mut prims {
            p.pad[0] = u32::from(picked(p.item));
        }
        // the moments of a frame often share one grid: it is the largest part
        let same = self.grid.as_ref().is_some_and(|g| Arc::ptr_eq(g, &stage.body.grid));
        let parts: [&[u8]; 8] = [
            bytemuck::cast_slice(&prims),
            bytemuck::cast_slice(&f.joins),
            bytemuck::cast_slice(&f.posts),
            bytemuck::cast_slice(&f.warps),
            bytemuck::cast_slice(&f.mats),
            bytemuck::cast_slice(&f.outline),
            bytemuck::cast_slice(&stage.body.grid.cells),
            bytemuck::cast_slice(&stage.body.grid.code),
        ];
        let mut data = std::mem::take(&mut self.data);
        for (b, d) in data.iter_mut().zip(parts).take(if same { 6 } else { 8 }) {
            if self.fill(b, d) {
                self.field_bind = None;
            }
        }
        self.data = data;
        self.grid = Some(stage.body.grid.clone());
    }

    /// The pictures of a scene, once each. Returns where each one's lines begin.
    fn pictures(&mut self, list: &[Arc<Image>]) -> Vec<u32> {
        if list.iter().any(|p| !self.shown.contains_key(&Arc::as_ptr(p))) {
            // a new one: hand all of them over again
            let mut all: Vec<Arc<Image>> = self.shown.values().map(|v| v.1.clone()).collect();
            for p in list {
                if !all.iter().any(|a| Arc::ptr_eq(a, p)) {
                    all.push(p.clone());
                }
            }
            let mut lines: Vec<[u32; 4]> = Vec::new();
            let mut dots: Vec<u32> = Vec::new();
            for p in all {
                let base = dots.len() as u32;
                self.shown.insert(Arc::as_ptr(&p), (lines.len() as u32, p.clone()));
                lines.push([p.w, p.h, p.levels.len() as u32, p.soft.len() as u32]);
                lines.extend(p.levels.iter().chain(&p.soft).map(|l| [base + l.start, l.w, l.h, 0]));
                dots.extend(&p.dots);
            }
            let (mut a, mut b) = (self.images.clone(), self.dots.clone());
            self.fill(&mut a, bytemuck::cast_slice(&lines));
            self.fill(&mut b, bytemuck::cast_slice(&dots));
            (self.images, self.dots) = (a, b);
            self.film_bind = None;
        }
        list.iter().map(|p| self.shown[&Arc::as_ptr(p)].0).collect()
    }

    fn canvas(&mut self, size: (u32, u32), levels: u32) {
        if self.canvas.as_ref().is_some_and(|c| c.size == size && c.levels == levels) {
            return;
        }
        let view = |w: u32, h: u32, format| {
            self.device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("canvas"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let (w, h) = size;
        let mut sizes = Vec::new();
        let (mut sw, mut sh) = size;
        for k in 0..levels {
            if k > 0 && sw.max(sh) < 4 {
                break;
            }
            (sw, sh) = (sw.div_ceil(2), sh.div_ceil(2));
            sizes.push((sw, sh));
        }
        let small: Vec<_> = sizes.iter().map(|s| view(s.0, s.1, FINE)).collect();
        // the smallest needs no widening
        let wide: Vec<_> = sizes[..sizes.len() - 1].iter().map(|s| view(s.0, s.1, FINE)).collect();
        let (paint, light, depth, body) = (view(w, h, FINE), view(w, h, FINE), view(w, h, FAR), view(w, h, FINE));
        let sum = [view(w, h, FINE), view(w, h, FINE)];
        let bind = |a: &wgpu::TextureView, b: &wgpu::TextureView| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("frame"),
                layout: &self.frame_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.frame.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(a) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(b) },
                ],
            })
        };
        let n = small.len();
        let bend = bind(&paint, &light);
        let down = (0..n).map(|k| if k == 0 { bind(&sum[1], &sum[0]) } else { bind(&small[k - 1], &sum[0]) }).collect();
        let up = (0..n - 1).map(|k| bind(&small[k], if k + 2 == n { &small[n - 1] } else { &wide[k + 1] })).collect();
        let develop = bind(&sum[0], if n == 1 { &small[0] } else { &wide[0] });
        self.canvas = Some(Canvas { size, paint, light, depth, body, sum, levels, small, wide, bend, down, up, develop });
        self.film_bind = None;
    }

    fn frame(&self, stage: &Stage, cam: &Camera, (w, h): (u32, u32), seed: u32) {
        let f = &stage.world.finish;
        let bend = Warp::new(&stage.world, cam, w, h);
        let c = self.canvas.as_ref().unwrap();
        let mut u = Frame {
            size: [w as f32, h as f32, if self.glows { f.halo } else { 0.0 }, 1.0 / c.small.len() as f32],
            shake: [bend.by.x, bend.by.y, bend.zoom, bend.turn],
            more: [bend.bends.len() as u32, seed, u32::from(bend.by != Vec2::ZERO || bend.zoom != 1.0 || bend.turn != 0.0), 0],
            bends: [Bend::zeroed(); WAVES],
        };
        u.bends[..bend.bends.len()].copy_from_slice(&bend.bends);
        self.queue.write_buffer(&self.frame, 0, bytemuck::bytes_of(&u));
    }

    /// Add one moment to the frame: `part` of it, the first moment clearing what
    /// was there. `ray` is where in a dot the ray goes. The scene must be loaded.
    #[allow(clippy::too_many_arguments)]
    pub fn moment(&mut self, stage: &Stage, cam: &Camera, size: (u32, u32), ray: Vec2, part: f32, first: bool) {
        let (w, h) = size;
        let world = &stage.world;
        self.canvas(size, halo_levels(world.finish.halo_size, h));
        let mut list: Vec<Sheet> = sheets(world, cam, w, h);
        let base = self.pictures(&world.pictures);
        for s in list.iter_mut().filter(|s| matches!(s.kind, 0 | 7)) {
            s.tex = base[s.tex as usize];
        }
        self.glows = (!first && self.glows) || list.iter().any(|s| s.glow > 0.0) || stage.body.field.mats.iter().any(|m| m.glow > 0.0);
        let mut b = self.sheets.clone();
        if self.fill(&mut b, bytemuck::cast_slice(&list)) {
            self.film_bind = None;
        }
        self.sheets = b;
        self.view(stage, cam, size, ray);
        self.queue.write_buffer(&self.size, 0, bytemuck::bytes_of(&[w as f32, h as f32, 0.0, 0.0]));
        self.frame(stage, cam, size, 0);

        let field_bind = self.field_bind.get_or_insert_with(|| {
            let entries: Vec<_> = std::iter::once(&self.view)
                .chain(&self.data)
                .enumerate()
                .map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() })
                .collect();
            self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("field"), layout: &self.field_layout, entries: &entries })
        });
        let c = self.canvas.as_ref().unwrap();
        let film_bind = self.film_bind.get_or_insert_with(|| {
            let mut entries: Vec<_> = [&self.size, &self.sheets, &self.images, &self.dots]
                .into_iter()
                .enumerate()
                .map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() })
                .collect();
            entries.push(wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&c.depth) });
            entries.push(wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&c.body) });
            self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("sheet"), layout: &self.film_layout, entries: &entries })
        });
        let mut e = self.device.create_command_encoder(&Default::default());
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        pass(&mut e, &[&c.paint, &c.light, &c.depth, &c.body], clear, |p| {
            p.set_pipeline(&self.field);
            p.set_bind_group(0, &*field_bind, &[]);
            p.draw(0..3, 0..1);
        });
        if !list.is_empty() {
            pass(&mut e, &[&c.paint, &c.light], wgpu::LoadOp::Load, |p| {
                p.set_pipeline(&self.film);
                p.set_bind_group(0, &*film_bind, &[]);
                p.draw(0..6, 0..list.len() as u32);
            });
        }
        pass(&mut e, &[&c.sum[0], &c.sum[1]], if first { clear } else { wgpu::LoadOp::Load }, |p| {
            p.set_pipeline(&self.bend);
            p.set_blend_constant(wgpu::Color { r: part as f64, g: part as f64, b: part as f64, a: part as f64 });
            p.set_bind_group(0, &c.bend, &[]);
            p.draw(0..3, 0..1);
        });
        self.queue.submit([e.finish()]);
    }

    /// The sum of the moments, with its halo, as a picture. `then` can add a copy out.
    pub fn develop(&mut self, stage: &Stage, cam: &Camera, seed: u32, target: &wgpu::Texture, then: impl FnOnce(&mut wgpu::CommandEncoder)) -> wgpu::SubmissionIndex {
        let size = (target.width(), target.height());
        self.frame(stage, cam, size, seed);
        let c = self.canvas.as_ref().expect("a moment was drawn");
        let mut e = self.device.create_command_encoder(&Default::default());
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        if self.glows && stage.world.finish.halo > 0.0 {
            for (to, from) in c.small.iter().zip(&c.down) {
                pass(&mut e, &[to], clear, |p| {
                    p.set_pipeline(&self.smaller);
                    p.set_bind_group(0, from, &[]);
                    p.draw(0..3, 0..1);
                });
            }
            for (to, from) in c.wide.iter().zip(&c.up).rev() {
                pass(&mut e, &[to], clear, |p| {
                    p.set_pipeline(&self.wider);
                    p.set_bind_group(0, from, &[]);
                    p.draw(0..3, 0..1);
                });
            }
        }
        pass(&mut e, &[&target.create_view(&Default::default())], clear, |p| {
            p.set_pipeline(&self.develop);
            p.set_bind_group(0, &c.develop, &[]);
            p.draw(0..3, 0..1);
        });
        then(&mut e);
        self.queue.submit([e.finish()])
    }

    fn view(&self, stage: &Stage, cam: &Camera, (w, h): (u32, u32), ray: Vec2) {
        let (r, u, f, _) = cam.basis();
        let world = &stage.world;
        let g = &stage.body.grid;
        let v4 = |v: Vec3, w: f32| [v.x, v.y, v.z, w];
        let ground = world.ground;
        let mut view = View {
            v: [
                v4(cam.from, Lens::new(cam, w, h).cone),
                v4(r, w as f32),
                v4(u, h as f32),
                v4(f, world.lamps.len() as f32),
                v4(world.sky_top, ray.x),
                v4(world.sky_bottom, ray.y),
                v4(world.sun.dir, world.sun.soft),
                v4(world.sun.light, 0.0),
                ground.map_or([0.0; 4], |g| v4(g.color, g.rough)),
                [ground.map_or(0.0, |g| g.y), f32::from(ground.is_some()), stage.size, FILL],
                v4(g.min, g.cell),
                v4(stage.bounds.center(), g.n as f32),
            ],
            lamps: [[[0.0; 4]; 2]; 8],
        };
        for (a, l) in view.lamps.iter_mut().zip(&world.lamps) {
            *a = [v4(l.at, l.radius), v4(l.light, 0.0)];
        }
        self.queue.write_buffer(&self.view, 0, bytemuck::bytes_of(&view));
    }
}

fn pass(e: &mut wgpu::CommandEncoder, to: &[&wgpu::TextureView], load: wgpu::LoadOp<wgpu::Color>, draw: impl FnOnce(&mut wgpu::RenderPass)) {
    let to: Vec<_> = to
        .iter()
        .map(|view| {
            Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })
        })
        .collect();
    draw(&mut e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &to, ..Default::default() }));
}

fn storage(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scene"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub fn texture(device: &wgpu::Device, w: u32, h: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}
