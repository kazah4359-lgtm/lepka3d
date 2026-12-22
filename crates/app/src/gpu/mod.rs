//! The same pictures as the core makes, drawn by the graphics card.
//!
//! One moment of a scene goes through three steps: the solid field (`field.wgsl`),
//! the flat things over it (`sheet.wgsl`), and adding it to the frame, bent by
//! waves and shakes (`frame.wgsl`). After the last moment the halo is laid on and
//! the frame comes out as bytes.
//!
//! Only the first moment is drawn in full. `mark.wgsl` finds where the others may
//! look different: rays go there alone, and they take the light from the first.

pub mod card;
pub mod clock;

use bytemuck::{Pod, Zeroable};
use clock::{Clock, Step};
use eframe::wgpu;
use glam::{Vec2, Vec3};
use lepka_core::field::Grid;
use lepka_core::film::{self, Bend, Moment, Warp, halo_levels, jitter};
use lepka_core::render::{FILL, Lens, Stage};
use lepka_core::sheet::{Sheet, settle, sheets};
use lepka_core::shelf::Image;
use lepka_core::world::{Camera, WAVES};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    v: [[f32; 4]; 13],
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
/// One small number is all.
const FEW: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
/// Distances need more digits.
const FAR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
const WAY: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

/// What the shader needs from a graphics card, or why it won't do.
pub fn limits(adapter: &wgpu::Adapter) -> Result<wgpu::Limits, String> {
    let l = adapter.limits();
    if l.max_storage_buffers_per_shader_stage < 9 || l.max_color_attachment_bytes_per_sample < 40 {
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
    /// Where the rays of a square begin.
    starts: wgpu::TextureView,
    sum: [wgpu::TextureView; 2],
    levels: u32,
    /// Halved again and again, then widened back.
    small: Vec<wgpu::TextureView>,
    wide: Vec<wgpu::TextureView>,
    bend: wgpu::BindGroup,
    down: Vec<wgpu::BindGroup>,
    up: Vec<wgpu::BindGroup>,
    develop: wgpu::BindGroup,
    again: Option<Again>,
}

/// What the moments after the first one take from it.
struct Again {
    /// The solid shapes alone.
    paint: wgpu::TextureView,
    light: wgpu::TextureView,
    depth: wgpu::TextureView,
    body: wgpu::TextureView,
    /// With the flat things that never change.
    under: [wgpu::TextureView; 2],
    busy: wgpu::TextureView,
    squares: [wgpu::TextureView; 2],
    layers: Vec<[wgpu::TextureView; 2]>,
}

/// Flat things of a frame, cut into groups that move and groups that stay. What
/// stays is drawn once: the farthest group on the ground of the picture, the
/// others as layers to be laid over what moves behind them.
struct Runs {
    /// From the farthest: how many things, and where they are kept if they stay.
    list: Vec<(std::ops::Range<u32>, Kept)>,
    layers: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Kept {
    Not,
    Under,
    Layer(usize),
}

impl Runs {
    /// The most layers: each takes as much memory as the picture.
    const MOST: usize = 3;

    fn new(lists: &[Vec<Sheet>], fixed: &[Vec<bool>], (w, h): (u32, u32)) -> Runs {
        let end = lists[0].len() as u32;
        if lists.len() == 1 {
            return Runs { list: vec![(0..end, Kept::Under)], layers: 0 };
        }
        let alike = fixed.iter().all(|f| *f == fixed[0])
            && lists.iter().all(|l| l.iter().zip(&lists[0]).zip(&fixed[0]).all(|((a, b), f)| !f || Sheet { item: 0, ..*a } == Sheet { item: 0, ..*b }));
        let mut list: Vec<(std::ops::Range<u32>, Kept)> = Vec::new();
        if !alike {
            // things come and go: only what is behind all of them is sure to stay
            let calm = fixed.iter().map(|f| f.iter().take_while(|f| **f).count()).min().unwrap_or(0) as u32;
            return Runs { list: vec![(0..calm, Kept::Under), (calm..u32::MAX, Kept::Not)], layers: 0 };
        }
        for (i, f) in fixed[0].iter().enumerate() {
            let i = i as u32;
            let kept = if *f { Kept::Under } else { Kept::Not };
            match list.last_mut() {
                Some((r, k)) if *k == kept => r.end = i + 1,
                _ => list.push((i..i + 1, kept)),
            }
        }
        // the others pay off when they cover more than the picture
        let cost = |r: &std::ops::Range<u32>| -> f32 {
            let one = |s: &Sheet| {
                let [x0, y0, x1, y1] = lepka_core::sheet::frame_of(s);
                // smoke takes long to work out
                x1.min(w).saturating_sub(x0) as f32 * y1.min(h).saturating_sub(y0) as f32 * if matches!(s.kind, 2 | 3 | 8) { 4.0 } else { 1.0 }
            };
            lists[0][r.start as usize..r.end as usize].iter().map(one).sum::<f32>() / (w * h) as f32
        };
        let mut dear: Vec<(usize, f32)> = list.iter().enumerate().filter(|(_, (r, k))| r.start > 0 && *k == Kept::Under).map(|(i, (r, _))| (i, cost(r))).collect();
        dear.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (i, _) in &dear {
            list[*i].1 = Kept::Not;
        }
        let chosen: Vec<usize> = dear.iter().filter(|(_, c)| *c > 0.7).take(Self::MOST).map(|(i, _)| *i).collect();
        for (n, i) in chosen.iter().enumerate() {
            list[*i].1 = Kept::Layer(n);
        }
        Runs { list, layers: chosen.len() }
    }

    /// The same groups in the list that begins at `start` and ends at `end`.
    fn of(&self, start: u32, end: u32) -> impl Iterator<Item = (std::ops::Range<u32>, Kept)> {
        self.list.iter().map(move |(r, k)| (start + r.start..start.saturating_add(r.end).min(end), *k))
    }
}

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    way: wgpu::RenderPipeline,
    field: wgpu::RenderPipeline,
    film: wgpu::RenderPipeline,
    bend: wgpu::RenderPipeline,
    smaller: wgpu::RenderPipeline,
    wider: wgpu::RenderPipeline,
    develop: wgpu::RenderPipeline,
    again: wgpu::RenderPipeline,
    patch: wgpu::RenderPipeline,
    /// The steps of `mark.wgsl`: widest, across, down, busy, fill, lay.
    marks: [wgpu::RenderPipeline; 6],
    field_layout: wgpu::BindGroupLayout,
    film_layout: wgpu::BindGroupLayout,
    frame_layout: wgpu::BindGroupLayout,
    again_layout: wgpu::BindGroupLayout,
    mark_layout: wgpu::BindGroupLayout,
    view: wgpu::Buffer,
    frame: wgpu::Buffer,
    size: wgpu::Buffer,
    /// prims, joins, posts, warps, mats, outline, cells, code
    data: Vec<wgpu::Buffer>,
    /// Without the squares, to find them, and with them.
    field_bind: Option<[wgpu::BindGroup; 2]>,
    /// The grid the card has now.
    grid: Option<Arc<Grid>>,
    sheets: wgpu::Buffer,
    images: wgpu::Buffer,
    dots: wgpu::Buffer,
    /// Pictures the card has, and where their lines in `images` begin.
    shown: HashMap<*const Image, (u32, Arc<Image>)>,
    /// All of them one after another, as the card has them.
    lines: Vec<[u32; 4]>,
    all_dots: Vec<u32>,
    film_bind: Option<wgpu::BindGroup>,
    since: wgpu::Buffer,
    back: wgpu::Buffer,
    again_bind: Option<wgpu::BindGroup>,
    mark: wgpu::Buffer,
    far: wgpu::Buffer,
    /// Reading the second pair of squares, and the first.
    mark_bind: Option<[wgpu::BindGroup; 2]>,
    layer_binds: Vec<wgpu::BindGroup>,
    /// In place of a picture that is not needed.
    blank: wgpu::TextureView,
    canvas: Option<Canvas>,
    /// Something in the frame shines.
    glows: bool,
    /// Set while the steps of a frame are timed.
    pub clock: Option<Clock>,
}

impl Gpu {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Gpu {
        let shader = |label, parts: &[&str]| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(parts.concat().into()) })
        };
        let common = include_str!("common.wgsl");
        let field = include_str!("field.wgsl");
        let field_s = shader("field", &[field, common, "fn borrow(p: vec3f, item: u32, out: ptr<function, Seen>) -> bool { return false; }"]);
        let again_s = shader("again", &[field, common, include_str!("again.wgsl")]);
        let film_s = shader("sheet", &[include_str!("sheet.wgsl"), common]);
        let frame_s = shader("frame", &[include_str!("frame.wgsl")]);
        let mark_s = shader("mark", &[include_str!("mark.wgsl")]);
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
        let field_layout = layout("field", &(0..10).map(|i| if i < 9 { buffer(i, i == 0, false) } else { picture(i) }).collect::<Vec<_>>());
        let film_layout = layout(
            "sheet",
            &[buffer(0, true, true), buffer(1, false, true), buffer(2, false, false), buffer(3, false, false), picture(4), picture(5), picture(6)],
        );
        let frame_layout = layout("frame", &[buffer(0, true, false), picture(1), picture(2)]);
        let again_layout = layout("again", &(0..9).map(|i| if i < 2 { buffer(i, i == 0, false) } else { picture(i) }).collect::<Vec<_>>());
        let mark_layout = layout("mark", &[buffer(0, true, true), buffer(1, false, true), picture(2), picture(3), picture(4)]);

        let over = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let part = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let add = wgpu::BlendState { color: part, alpha: part };
        let build = |module: &wgpu::ShaderModule, layouts: &[&wgpu::BindGroupLayout], (vertex, fragment): (&str, &str), targets: &[(wgpu::TextureFormat, Option<wgpu::BlendState>)]| {
            let layouts: Vec<_> = layouts.iter().map(|l| Some(*l)).collect();
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(fragment), bind_group_layouts: &layouts, immediate_size: 0 });
            let targets: Vec<_> = targets.iter().map(|(format, blend)| Some(wgpu::ColorTargetState { format: *format, blend: *blend, write_mask: wgpu::ColorWrites::ALL })).collect();
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module, entry_point: Some(vertex), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState { module, entry_point: Some(fragment), compilation_options: Default::default(), targets: &targets }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = |module: &wgpu::ShaderModule, layout: &wgpu::BindGroupLayout, fragment: &str, targets: &[(wgpu::TextureFormat, Option<wgpu::BlendState>)]| {
            build(module, &[layout], ("corner", fragment), targets)
        };
        let solid = [(FINE, None), (FINE, None), (FAR, None), (FINE, None)];
        let uniform = |label, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Gpu {
            way: pipeline(&field_s, &field_layout, "way", &[(WAY, None)]),
            field: pipeline(&field_s, &field_layout, "dot_", &solid),
            again: build(&again_s, &[&field_layout, &again_layout], ("corner", "again"), &solid),
            patch: pipeline(&film_s, &film_layout, "patch_", &[(FINE, Some(over)), (FINE, Some(over))]),
            marks: [
                pipeline(&mark_s, &mark_layout, "widest", &[(FEW, None)]),
                pipeline(&mark_s, &mark_layout, "across", &[(FEW, None)]),
                pipeline(&mark_s, &mark_layout, "down", &[(FEW, None)]),
                pipeline(&mark_s, &mark_layout, "busy", &[(FEW, None)]),
                build(&mark_s, &[&mark_layout], ("frame_of", "fill"), &[(FEW, None)]),
                pipeline(&mark_s, &mark_layout, "lay", &[(FINE, Some(over)), (FINE, Some(over))]),
            ],
            film: pipeline(&film_s, &film_layout, "film", &[(FINE, Some(over)), (FINE, Some(over))]),
            bend: pipeline(&frame_s, &frame_layout, "bend", &[(FINE, Some(add)), (FINE, Some(add))]),
            smaller: pipeline(&frame_s, &frame_layout, "smaller", &[(FINE, None)]),
            wider: pipeline(&frame_s, &frame_layout, "wider", &[(FINE, None)]),
            develop: pipeline(&frame_s, &frame_layout, "develop", &[(FORMAT, None)]),
            field_layout,
            film_layout,
            frame_layout,
            again_layout,
            mark_layout,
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
            lines: Vec::new(),
            all_dots: Vec::new(),
            film_bind: None,
            since: uniform("since", 64),
            back: storage(device, 256),
            again_bind: None,
            mark: uniform("mark", 16),
            far: storage(device, 256),
            mark_bind: None,
            layer_binds: Vec::new(),
            blank: canvas(device, 1, 1, FEW),
            canvas: None,
            glows: false,
            clock: None,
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

    /// The pictures of a scene, once each. Returns where each one's lines begin: that
    /// place never changes, since other moments of the same frame already rely on it.
    fn pictures(&mut self, list: &[Arc<Image>]) -> Vec<u32> {
        let had = (self.lines.len(), self.all_dots.len());
        for p in list {
            if self.shown.contains_key(&Arc::as_ptr(p)) {
                continue;
            }
            let base = self.all_dots.len() as u32;
            self.shown.insert(Arc::as_ptr(p), (self.lines.len() as u32, p.clone()));
            self.lines.push([p.w, p.h, p.levels.len() as u32, p.soft.len() as u32]);
            self.lines.extend(p.levels.iter().chain(&p.soft).map(|l| [base + l.start, l.w, l.h, 0]));
            self.all_dots.extend(&p.dots);
        }
        if had.0 < self.lines.len() {
            let (mut a, mut b) = (self.images.clone(), self.dots.clone());
            let new = [
                self.add(&mut a, bytemuck::cast_slice(&self.lines), had.0 * size_of::<[u32; 4]>()),
                self.add(&mut b, bytemuck::cast_slice(&self.all_dots), had.1 * size_of::<u32>()),
            ];
            if new.contains(&true) {
                (self.images, self.dots) = (a, b);
                self.film_bind = None;
            }
        }
        list.iter().map(|p| self.shown[&Arc::as_ptr(p)].0).collect()
    }

    /// Like `fill`, when the first `had` bytes are there already.
    fn add(&self, b: &mut wgpu::Buffer, d: &[u8], had: usize) -> bool {
        if b.size() < d.len() as u64 {
            return self.fill(b, d);
        }
        self.queue.write_buffer(b, had as u64, &d[had..]);
        false
    }

    /// `again`: the number of layers, when the frame has more than one moment.
    fn canvas(&mut self, size: (u32, u32), levels: u32, again: Option<usize>) {
        let view = |w: u32, h: u32, format| canvas(&self.device, w, h, format);
        let more = |(w, h): (u32, u32)| Again {
            paint: view(w, h, FINE),
            light: view(w, h, FINE),
            depth: view(w, h, FAR),
            body: view(w, h, FINE),
            under: [view(w, h, FINE), view(w, h, FINE)],
            busy: view(w, h, FEW),
            squares: [view(w.div_ceil(4), h.div_ceil(4), FEW), view(w.div_ceil(4), h.div_ceil(4), FEW)],
            layers: Vec::new(),
        };
        if let Some(c) = self.canvas.as_mut().filter(|c| c.size == size && c.levels == levels) {
            if again.is_some() && c.again.is_none() {
                c.again = Some(more(size));
                (self.film_bind, self.again_bind, self.mark_bind) = (None, None, None);
            }
            if let (Some(n), Some(a)) = (again, &mut c.again) {
                while a.layers.len() < n {
                    a.layers.push([view(size.0, size.1, FINE), view(size.0, size.1, FINE)]);
                    self.mark_bind = None;
                }
            }
            return;
        }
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
        let starts = view(w.div_ceil(8), h.div_ceil(8), WAY);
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
        self.canvas = Some(Canvas { size, paint, light, depth, body, starts, sum, levels, small, wide, bend, down, up, develop, again: None });
        (self.film_bind, self.again_bind, self.mark_bind) = (None, None, None);
        self.field_bind = None;
        if again.is_some() {
            self.canvas(size, levels, again);
        }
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

    /// Hand over where things were at the first moment, for another one.
    fn since(&mut self, (first, cam): (&Stage, &Camera), now: &Stage, (w, h): (u32, u32)) {
        let (r, u, f, _) = cam.basis();
        let v4 = |v: Vec3, w: f32| [v.x, v.y, v.z, w];
        let back = film::back(&first.world, &now.world);
        let known = back.len() as f32 / 3.0;
        self.queue.write_buffer(&self.since, 0, bytemuck::bytes_of(&[v4(cam.from, Lens::new(cam, w, h).cone), v4(r, known), v4(u, 0.0), v4(f, 0.0)]));
        let mut b = self.back.clone();
        if self.fill(&mut b, bytemuck::cast_slice(&back)) {
            self.again_bind = None;
        }
        self.back = b;
    }

    /// Hand over how far things move while the shutter is open. Returns how far a
    /// mark spreads, in squares, and how many boxes are marked whole.
    fn far(&mut self, moments: &[Moment], (w, h): (u32, u32)) -> (u32, u32) {
        let (first, last) = (&moments[0], &moments[moments.len() - 1]);
        let mut far = Vec::new();
        if moments.len() > 1 {
            far = film::reach(&first.stage.world, &first.cam, &last.stage.world, &last.cam, w, h);
            if far.is_empty() {
                far = vec![24.0; first.stage.world.items.len()];
            }
        }
        let items = far.len() as u32;
        let most = 1.0 + far.iter().fold(0.0f32, |a, b| a.max(*b)).min(200.0);
        let n = if most > 1.5 { (most / 4.0).ceil() as u32 } else { 0 };
        let boxes = film::fresh(moments, w, h);
        far.extend(boxes.iter().flatten().map(|v| *v as f32));
        let mut b = self.far.clone();
        if self.fill(&mut b, bytemuck::cast_slice(&far)) {
            self.mark_bind = None;
        }
        self.far = b;
        self.queue.write_buffer(&self.mark, 0, bytemuck::bytes_of(&[w, h, n, items]));
        (n, boxes.len() as u32)
    }

    fn binds(&mut self) {
        let device = &self.device;
        let bind = |label, layout: &wgpu::BindGroupLayout, buffers: &[&wgpu::Buffer], pictures: &[&wgpu::TextureView]| {
            let entries: Vec<_> = buffers
                .iter()
                .map(|b| b.as_entire_binding())
                .chain(pictures.iter().map(|v| wgpu::BindingResource::TextureView(v)))
                .enumerate()
                .map(|(i, resource)| wgpu::BindGroupEntry { binding: i as u32, resource })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(label), layout, entries: &entries })
        };
        let c = self.canvas.as_ref().unwrap();
        self.field_bind.get_or_insert_with(|| {
            let all: Vec<_> = std::iter::once(&self.view).chain(&self.data).collect();
            [&self.blank, &c.starts].map(|s| bind("field", &self.field_layout, &all, &[s]))
        });
        self.film_bind.get_or_insert_with(|| {
            let busy = c.again.as_ref().map_or(&self.blank, |a| &a.busy);
            bind("sheet", &self.film_layout, &[&self.size, &self.sheets, &self.images, &self.dots], &[&c.depth, &c.body, busy])
        });
        if let Some(a) = &c.again {
            self.again_bind.get_or_insert_with(|| {
                let pictures = [&a.paint, &a.light, &a.depth, &a.body, &a.under[0], &a.under[1], &a.busy];
                bind("again", &self.again_layout, &[&self.since, &self.back], &pictures)
            });
            self.mark_bind.get_or_insert_with(|| {
                let mark = |p: &wgpu::TextureView, l: &wgpu::TextureView, s: &wgpu::TextureView| bind("mark", &self.mark_layout, &[&self.mark, &self.far], &[p, l, s]);
                self.layer_binds = a.layers.iter().map(|[p, l]| mark(p, l, &a.busy)).collect();
                [1, 0].map(|k| mark(&a.paint, &a.light, &a.squares[k]))
            });
        }
    }

    /// Put a frame together from its moments, with `rays` rays through every edge.
    /// `loaded`: the first moment has been handed over already.
    pub fn moments(&mut self, moments: &[Moment], size: (u32, u32), rays: u32, loaded: bool) {
        let (w, h) = size;
        let n = (moments.len() as u32).max(rays).max(1);
        let which = |k: u32| (k as usize * moments.len()) / n as usize;
        let mut lists: Vec<Vec<Sheet>> = moments.par_iter().map(|m| sheets(&m.stage.world, &m.cam, w, h)).collect();
        let fixed = settle(&mut lists);
        let runs = Runs::new(&lists, &fixed, size);
        for (m, l) in moments.iter().zip(&mut lists) {
            let base = self.pictures(&m.stage.world.pictures);
            for s in l.iter_mut().filter(|s| matches!(s.kind, 0 | 3 | 7 | 8)) {
                s.tex = base[s.tex as usize];
                if s.over != lepka_core::world::NO_PICTURE {
                    s.over = base[s.over as usize];
                }
            }
        }
        let has_solids = |m: &Moment| !m.stage.body.field.code.is_empty() || m.stage.world.ground.is_some();
        let solids = moments.iter().any(has_solids);
        self.glows = lists.iter().flatten().any(|s| s.glow > 0.0) || moments.iter().any(|m| m.stage.body.field.mats.iter().any(|m| m.glow > 0.0));
        self.canvas(size, halo_levels(moments[0].stage.world.finish.halo_size, h), (n > 1).then_some(runs.layers));
        // all lists one after another
        let mut starts = vec![0u32];
        starts.extend(lists.iter().scan(0, |at, l| {
            *at += l.len() as u32;
            Some(*at)
        }));
        let mut b = self.sheets.clone();
        if self.fill(&mut b, bytemuck::cast_slice(&lists.concat())) {
            self.film_bind = None;
        }
        self.sheets = b;
        self.queue.write_buffer(&self.size, 0, bytemuck::bytes_of(&[w as f32, h as f32, 0.0, 0.0]));
        let (spread, boxes) = if n > 1 && solids { self.far(moments, size) } else { (0, 0) };

        let part = 1.0 / n as f64;
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        for k in 0..n {
            let Moment { stage, cam } = &moments[which(k)];
            let fresh = k == 0 || which(k) != which(k - 1);
            if fresh {
                if k > 0 || !loaded {
                    self.load(stage, &|_| false);
                }
                self.frame(stage, cam, size, 0);
            }
            if k > 0 && (fresh || k == 1) {
                self.since((moments[0].stage, &moments[0].cam), stage, size);
            }
            self.view(stage, cam, size, jitter(k));
            self.binds();
            let c = self.canvas.as_ref().unwrap();
            let (all, end) = (starts[which(k)], starts[which(k) + 1]);
            let mut e = self.device.create_command_encoder(&Default::default());
            let look = |e: &mut wgpu::CommandEncoder, step| self.clock.iter().for_each(|c| c.look(e, step));
            look(&mut e, Step::Wait);
            let quad = |e: &mut wgpu::CommandEncoder, to: &[&wgpu::TextureView], load, what: &wgpu::RenderPipeline, binds: &[&wgpu::BindGroup]| {
                pass(e, to, load, |p| {
                    p.set_pipeline(what);
                    binds.iter().enumerate().for_each(|(i, b)| p.set_bind_group(i as u32, *b, &[]));
                    p.draw(0..3, 0..1);
                });
            };
            let flat = |e: &mut wgpu::CommandEncoder, to: &[&wgpu::TextureView], load, what: &wgpu::RenderPipeline, which: std::ops::Range<u32>| {
                if !which.is_empty() {
                    pass(e, to, load, |p| {
                        p.set_pipeline(what);
                        p.set_bind_group(0, self.film_bind.as_ref(), &[]);
                        p.draw(0..6, which);
                    });
                }
            };
            let [bare, field] = self.field_bind.as_ref().unwrap();
            quad(&mut e, &[&c.starts], clear, &self.way, &[bare]);
            let now = [&c.paint, &c.light, &c.depth, &c.body];
            match &c.again {
                Some(a) if n > 1 => {
                    let base = [&a.paint, &a.light, &a.depth, &a.body];
                    if k == 0 {
                        quad(&mut e, &base, clear, &self.field, &[field]);
                        look(&mut e, Step::Solids);
                        if solids {
                            let [odd, even] = self.mark_bind.as_ref().unwrap();
                            if spread > 0 {
                                quad(&mut e, &[&a.squares[0]], clear, &self.marks[0], &[odd]);
                                quad(&mut e, &[&a.squares[1]], clear, &self.marks[1], &[even]);
                                quad(&mut e, &[&a.squares[0]], clear, &self.marks[2], &[odd]);
                            }
                            quad(&mut e, &[&a.busy], clear, &self.marks[3], &[even]);
                            if boxes > 0 {
                                pass(&mut e, &[&a.busy], wgpu::LoadOp::Load, |p| {
                                    p.set_pipeline(&self.marks[4]);
                                    p.set_bind_group(0, even, &[]);
                                    p.draw(0..6, 0..boxes);
                                });
                            }
                        } else {
                            pass(&mut e, &[&a.busy], clear, |_| {});
                        }
                        base.iter().zip(now).for_each(|(from, to)| copy(&mut e, from, to));
                        for (r, kept) in runs.of(all, end) {
                            match kept {
                                Kept::Under => flat(&mut e, &now[..2], wgpu::LoadOp::Load, &self.film, r),
                                Kept::Layer(i) => flat(&mut e, &[&a.layers[i][0], &a.layers[i][1]], clear, &self.film, r),
                                Kept::Not => {}
                            }
                        }
                        copy(&mut e, &c.paint, &a.under[0]);
                        copy(&mut e, &c.light, &a.under[1]);
                        look(&mut e, Step::Keep);
                    } else {
                        quad(&mut e, &now, clear, &self.again, &[field, self.again_bind.as_ref().unwrap()]);
                        look(&mut e, Step::Solids);
                    }
                    for (r, kept) in runs.of(all, end) {
                        match kept {
                            Kept::Not => flat(&mut e, &now[..2], wgpu::LoadOp::Load, &self.film, r),
                            Kept::Under if k == 0 || !solids => {}
                            Kept::Under => flat(&mut e, &now[..2], wgpu::LoadOp::Load, &self.patch, r),
                            Kept::Layer(i) => {
                                quad(&mut e, &now[..2], wgpu::LoadOp::Load, &self.marks[5], &[&self.layer_binds[i]]);
                                if solids {
                                    flat(&mut e, &now[..2], wgpu::LoadOp::Load, &self.patch, r);
                                }
                            }
                        }
                    }
                }
                _ => {
                    quad(&mut e, &now, clear, &self.field, &[field]);
                    look(&mut e, Step::Solids);
                    flat(&mut e, &now[..2], wgpu::LoadOp::Load, &self.film, all..end);
                }
            }
            look(&mut e, Step::Flats);
            pass(&mut e, &[&c.sum[0], &c.sum[1]], if k == 0 { clear } else { wgpu::LoadOp::Load }, |p| {
                p.set_pipeline(&self.bend);
                p.set_blend_constant(wgpu::Color { r: part, g: part, b: part, a: part });
                p.set_bind_group(0, &c.bend, &[]);
                p.draw(0..3, 0..1);
            });
            look(&mut e, Step::Sum);
            self.queue.submit([e.finish()]);
        }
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
        self.clock.iter().for_each(|c| c.look(&mut e, Step::Finish));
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
                v4(world.sun.light, f32::from(world.finish.size.is_some())),
                ground.map_or([0.0; 4], |g| v4(g.color, g.rough)),
                [ground.map_or(0.0, |g| g.y), if world.backdrop() { -1.0 } else { f32::from(ground.is_some()) }, stage.size, FILL],
                v4(g.min, g.cell),
                v4(stage.bounds.center(), g.n as f32),
                [world.finish.bare.map_or(0.0, |v| v + 1.0), 0.0, 0.0, 0.0],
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

fn canvas(device: &wgpu::Device, w: u32, h: u32, format: wgpu::TextureFormat) -> wgpu::TextureView {
    use wgpu::TextureUsages as U;
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("canvas"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC | U::COPY_DST,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn copy(e: &mut wgpu::CommandEncoder, from: &wgpu::TextureView, to: &wgpu::TextureView) {
    e.copy_texture_to_texture(from.texture().as_image_copy(), to.texture().as_image_copy(), from.texture().size());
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
