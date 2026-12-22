//! Draws a `Stage` on the graphics card into a texture.

use bytemuck::{Pod, Zeroable};
use eframe::wgpu;
use glam::Vec3;
use lepka_core::render::{FILL, Lens, Stage};
use lepka_core::world::Camera;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    v: [[f32; 4]; 12],
    lamps: [[[f32; 4]; 2]; 8],
}

pub struct Gpu {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    view: wgpu::Buffer,
    /// prims, joins, posts, warps, mats, outline, cells, code
    data: Vec<wgpu::Buffer>,
    bind: Option<wgpu::BindGroup>,
}

pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// What the shader needs from a graphics card, or why it won't do.
pub fn limits(adapter: &wgpu::Adapter) -> Result<wgpu::Limits, String> {
    let l = adapter.limits();
    if l.max_storage_buffers_per_shader_stage < 8 {
        return Err(lepka_core::tr!(
            "видеокарта слишком старая для живого окна: {}. Команды look, shot и movie работают без неё",
            "this graphics card is too old for the live window: {}. The commands look, shot and movie work without one",
            adapter.get_info().name
        ));
    }
    Ok(l)
}

impl Gpu {
    pub fn new(device: &wgpu::Device) -> Gpu {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("field"),
            source: wgpu::ShaderSource::Wgsl(include_str!("field.wgsl").into()),
        });
        let entry = |i: u32| wgpu::BindGroupLayoutEntry {
            binding: i,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: if i == 0 { wgpu::BufferBindingType::Uniform } else { wgpu::BufferBindingType::Storage { read_only: true } },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let entries: Vec<_> = (0..9).map(entry).collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("field"), entries: &entries });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("field"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("field"),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("corner"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("dot_"),
                compilation_options: Default::default(),
                targets: &[Some(FORMAT.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let view = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("view"),
            size: size_of::<View>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let data = (0..8).map(|_| storage(device, 256)).collect();
        Gpu { pipeline, layout, view, data, bind: None }
    }

    /// Hand the scene over. Needed again only when something in it has changed.
    pub fn load(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, stage: &Stage, picked: &dyn Fn(u32) -> bool) {
        let f = &stage.body.field;
        let mut prims = f.prims.clone();
        for p in &mut prims {
            p.pad[0] = u32::from(picked(p.item));
        }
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
        for (b, d) in self.data.iter_mut().zip(parts) {
            if b.size() < d.len() as u64 {
                *b = storage(device, (d.len() as u64 * 3 / 2).next_multiple_of(256));
                self.bind = None;
            }
            if !d.is_empty() {
                queue.write_buffer(b, 0, d);
            }
        }
    }

    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, stage: &Stage, cam: &Camera, target: &wgpu::Texture) {
        let (w, h) = (target.width(), target.height());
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
                v4(world.sky_top, 0.0),
                v4(world.sky_bottom, 0.0),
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
        queue.write_buffer(&self.view, 0, bytemuck::bytes_of(&view));
        let bind = self.bind.get_or_insert_with(|| {
            let entries: Vec<_> = std::iter::once(&self.view)
                .chain(&self.data)
                .enumerate()
                .map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("field"), layout: &self.layout, entries: &entries })
        });
        let to = target.create_view(&Default::default());
        let mut e = device.create_command_encoder(&Default::default());
        {
            let mut pass = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("field"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &to,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &*bind, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([e.finish()]);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use lepka_core::Scene;
    use lepka_core::render::Picture;
    use std::collections::HashMap;

    fn card() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let required_limits = limits(&adapter).ok()?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_limits, ..Default::default() })).ok()
    }

    fn read(device: &wgpu::Device, queue: &wgpu::Queue, t: &wgpu::Texture) -> Vec<[u8; 3]> {
        let (w, h) = (t.width(), t.height());
        let row = (w * 4).next_multiple_of(256);
        let b = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut e = device.create_command_encoder(&Default::default());
        e.copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &b,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            t.size(),
        );
        queue.submit([e.finish()]);
        b.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = b.get_mapped_range(..).unwrap();
        (0..w * h)
            .map(|i| {
                let k = (i / w * row + i % w * 4) as usize;
                [data[k], data[k + 1], data[k + 2]]
            })
            .collect()
    }

    /// The shader and the core draw the same picture, dot by dot.
    #[test]
    fn shader_matches_core() {
        let Some((device, queue)) = card() else {
            eprintln!("no graphics card and no software one: skipped");
            return;
        };
        let every_shape = "
            camera((3, 4, 11), look=(0, 1.6, 0), lens=40)
            sun((3, 5, 4), #fff2d8, 2)
            lamp((-2, 3, 3), #66aaff, 6)
            group at (-3, 0.6, 0) { ball(0.6) color #d33 }
            egg(0.8, 0.3, 0.5) at (-1.5, 0.5, 0) color #3a3 rough 0.2
            box(0.9, 0.9, 0.9) round 0.1 at (0, 0.45, 0) turn (0, 30, 0) color #36c
            tube(0.4, 1) round 0.05 at (1.4, 0.5, 0)
            cone(0.5, 0.1, 1) round 0.04 at (2.6, 0.5, 0) color #cc3
            ring(0.4, 0.15) at (-3, 2, 0) turn (70, 0, 0) color mat(#d9a441, rough=0.25, metal=1)
            limb((-2, 1.6, 0), (-1.4, 2.6, 0.3), 0.3, 0.1) color #c6c
            slab(star(5, 0.6, 0.3), 0.3) round 0.05 at (-0.3, 2.2, 0) color #fa0
            lathe([(0, 0), (0.5, 0), (0.2, 0.5), (0.45, 1), (0, 1)]) at (1, 1.6, 0) color #aaf
            box(0.3, 1.4, 0.3) twist 80 at (2.2, 2.2, 0) color #6cc
            box(0.25, 1.4, 0.25) bend 40 at (3.2, 2.2, 0) color #c66
            ball(0.5) bump (0.06, 6) at (-3, 3.4, 0) color #885
            clay(0.3) at (-1, 3.6, 0) { ball(0.4) ball(0.35) at (0.6, 0.1, 0) color #f39 cut ball(0.2) at (0.2, 0.3, 0.3) soft 0.05 paint ball(0.2) at (0.7, 0.2, 0.3) color #fff }
            group at (1, 3.6, 0) { ball(0.5) keep box(0.8, 0.8, 0.8) }
            ball(0.3) at (2.4, 3.8, 0) glow 2 color #f84
        ";
        let scene = Scene::parse(every_shape).unwrap();
        let stage = Stage::new(scene.at(0.0, &HashMap::new()).unwrap(), 32);
        let cam = stage.world.camera.unwrap();
        let (w, h) = (320, 200);
        let t = texture(&device, w, h);
        let mut gpu = Gpu::new(&device);
        gpu.load(&device, &queue, &stage, &|_| false);
        gpu.draw(&device, &queue, &stage, &cam, &t);
        let ours = stage.draft(&cam, w, h, 1);
        let theirs = read(&device, &queue, &t);
        let far = |a: &[u8; 3], b: &[u8; 3]| (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap();
        let off = ours.rgb.iter().zip(&theirs).filter(|(a, b)| far(a, b) > 6).count();
        if let Ok(dir) = std::env::var("LEPKA_KEEP") {
            std::fs::write(format!("{dir}/core.png"), ours.png()).unwrap();
            let p = Picture { rgb: theirs, ..ours.clone() };
            std::fs::write(format!("{dir}/shader.png"), p.png()).unwrap();
        }
        // edges fall a dot to the side now and then
        assert!(off < ours.rgb.len() / 100, "{off} dots of {} differ", ours.rgb.len());
    }
}
