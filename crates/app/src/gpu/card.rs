//! The graphics card without a window: frames go in as moments and come out as bytes.

use super::clock::{Clock, STEPS};
use super::{Gpu, limits, texture};
use eframe::wgpu;
use lepka_core::film::Moment;
use lepka_core::render::Stage;
use lepka_core::tr;
use lepka_core::world::Camera;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub struct Card {
    device: wgpu::Device,
    gpu: Gpu,
    pub name: String,
    /// False for a program that only pretends to be a card.
    pub real: bool,
    target: Option<wgpu::Texture>,
    /// Frames on their way back, the oldest first.
    coming: VecDeque<(wgpu::Buffer, wgpu::SubmissionIndex, (u32, u32))>,
    free: Vec<wgpu::Buffer>,
    /// How long we stood waiting for the card.
    pub waited: Duration,
}

/// This many frames may be on their way at once: the card never waits for us.
const AHEAD: usize = 3;

impl Card {
    pub fn open() -> Result<Card, String> {
        let find = |backends| {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
            // a laptop has two cards: the strong one, please
            let ask = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() };
            pollster::block_on(instance.request_adapter(&ask)).ok()
        };
        let real = |a: &wgpu::Adapter| a.get_info().device_type != wgpu::DeviceType::Cpu;
        let adapter = find(wgpu::Backends::VULKAN | wgpu::Backends::METAL)
            .filter(real)
            .or_else(|| find(wgpu::Backends::all()))
            .ok_or_else(|| tr!("видеокарта не нашлась", "no graphics card was found"))?;
        let required_limits = limits(&adapter)?;
        let info = adapter.get_info();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_limits, required_features: adapter.features() & Clock::NEEDS, ..Default::default() }))
                .map_err(|e| e.to_string())?;
        Ok(Card {
            gpu: Gpu::new(&device, &queue),
            device,
            name: format!("{} ({:?})", info.name, info.backend),
            real: info.device_type != wgpu::DeviceType::Cpu,
            target: None,
            coming: VecDeque::new(),
            free: Vec::new(),
            waited: Duration::ZERO,
        })
    }

    /// Start drawing a frame. Gives back the oldest one when enough are on their way.
    pub fn draw(&mut self, moments: &[(Stage, Camera)], (w, h): (u32, u32), rays: u32, seed: u32) -> Option<Vec<[u8; 3]>> {
        let list: Vec<Moment> = moments.iter().map(|(stage, cam)| Moment { stage, cam: *cam }).collect();
        self.gpu.moments(&list, (w, h), rays, false);
        if self.target.as_ref().is_none_or(|t| (t.width(), t.height()) != (w, h)) {
            self.target = Some(texture(&self.device, w, h));
        }
        let target = self.target.as_ref().unwrap();
        let row = (w * 4).next_multiple_of(256);
        let size = (row * h) as u64;
        let b = match self.free.iter().position(|b| b.size() == size) {
            Some(i) => self.free.swap_remove(i),
            None => self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("out"),
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        };
        let (stage, cam) = &moments[0];
        let at = self.gpu.develop(stage, cam, seed, target, |e| {
            e.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &b, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } },
                target.size(),
            )
        });
        b.map_async(wgpu::MapMode::Read, .., |_| {});
        self.coming.push_back((b, at, (w, h)));
        if self.coming.len() > AHEAD { self.take() } else { None }
    }

    /// Draw a frame with the card's clock on and wait for it. Nothing when it has no clock.
    pub fn timed(&mut self, moments: &[(Stage, Camera)], size: (u32, u32), rays: u32) -> Option<[f64; STEPS.len()]> {
        while self.take().is_some() {}
        self.gpu.clock = Clock::new(&self.device, &self.gpu.queue);
        self.draw(moments, size, rays, 1);
        while self.take().is_some() {}
        let c = self.gpu.clock.take()?;
        Some(c.read(&self.device, &self.gpu.queue))
    }

    /// The oldest frame still on its way.
    pub fn take(&mut self) -> Option<Vec<[u8; 3]>> {
        let (b, at, (w, h)) = self.coming.pop_front()?;
        let start = Instant::now();
        let _ = self.device.poll(wgpu::PollType::Wait { submission_index: Some(at), timeout: None });
        self.waited += start.elapsed();
        let row = (w * 4).next_multiple_of(256) as usize;
        let out = {
            let data = b.get_mapped_range(..).ok()?;
            let mut out = Vec::with_capacity((w * h) as usize);
            for r in data.chunks_exact(row) {
                out.extend(r[..w as usize * 4].as_chunks::<4>().0.iter().map(|c| [c[0], c[1], c[2]]));
            }
            out
        };
        b.unmap();
        self.free.push(b);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lepka_core::Scene;
    use lepka_core::film::frame;
    use lepka_core::render::Picture;
    use lepka_core::shelf::Image;
    use std::collections::HashMap;

    /// The card and the core draw the same frame, dot by dot.
    fn same(name: &str, src: &str, times: &[f64], (w, h): (u32, u32), allow: f32) {
        let Ok(mut card) = Card::open() else {
            eprintln!("no graphics card and no software one: skipped");
            return;
        };
        eprintln!("{name} on {}", card.name);
        let scene = Scene::parse(src).unwrap();
        // a picture with a soft round edge and two colours
        let rgba: Vec<u8> = (0..64 * 64)
            .flat_map(|i| {
                let (x, y) = (i as f32 % 64.0 - 31.5, (i / 64) as f32 - 31.5);
                let a = ((30.0 - x.hypot(y)) * 40.0).clamp(0.0, 255.0) as u8;
                if x * y > 0.0 { [230, 40, 60, a] } else { [250, 240, 200, a] }
            })
            .collect();
        scene.shelf.put("round.png", Image::new(64, 64, &rgba));
        let other = |f: &dyn Fn(usize, usize) -> [u8; 4]| (0..50 * 40).flat_map(|i| f(i % 50, i / 50)).collect::<Vec<u8>>();
        scene.shelf.put("stripes.png", Image::new(50, 40, &other(&|x, _| if x / 5 % 2 == 0 { [40, 190, 90, 255] } else { [20, 30, 120, 255] })));
        scene.shelf.put("spots.png", Image::new(50, 40, &other(&|x, y| if (x / 6 + y / 6) % 2 == 0 { [250, 180, 30, 255] } else { [190, 60, 10, 255] })));
        let worlds: Vec<_> = times.iter().map(|t| scene.at(*t, &HashMap::new()).unwrap()).collect();
        let cam = worlds[0].camera.unwrap();
        let stages: Vec<(Stage, Camera)> = Stage::moments(worlds, 32, true).into_iter().map(|s| (s, cam)).collect();
        let moments: Vec<Moment> = stages.iter().map(|(stage, cam)| Moment { stage, cam: *cam }).collect();
        let ours = frame(&moments, w, h, 1, 1);
        let theirs = card.draw(&stages, (w, h), 1, 1).or_else(|| card.take()).unwrap();
        let far = |a: &[u8; 3], b: &[u8; 3]| (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap();
        let off = ours.rgb.iter().zip(&theirs).filter(|(a, b)| far(a, b) > 6).count();
        if let Ok(dir) = std::env::var("LEPKA_KEEP") {
            std::fs::write(format!("{dir}/{name}-core.png"), ours.png()).unwrap();
            let p = Picture { rgb: theirs, ..ours.clone() };
            std::fs::write(format!("{dir}/{name}-card.png"), p.png()).unwrap();
        }
        // edges fall a dot to the side now and then
        let share = off as f32 / ours.rgb.len() as f32;
        assert!(share < allow, "{name}: {:.2}% of the dots differ", share * 100.0);
    }

    #[test]
    fn card_matches_core() {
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
            ball(0.5) at (0.4, 1.2, 1.6) color mat(#cfe8ff, rough=0.06, clear=0.9)
            egg(0.3, 0.5, 0.2) at (-1.2, 1, 1.8) color #f84 clear 0.6 rough 0.1
        ";
        same("shapes", every_shape, &[0.0], (320, 200), 0.012);
    }

    /// Flat things, and what is done to the whole picture.
    #[test]
    fn card_matches_core_flat() {
        let src = "
            screen(320, 240)
            sky(#203050, #102030)
            shake((3, -2), 1.02, 0.6)
            shock((160, 120, 0), 70, 14, 6)
            ripple((250, 60, 0), 34, 1, 0.3)
            picture(\"round.png\") at (60, 180, 0) shadow [6, -8, 5, 0.6]
            picture(\"round.png\", 97) at (150, 170, 0) turn (0, 30, 20) shine (0.4, 0.08, 0.9)
            picture(\"round.png\", 29) at (230, 190, 40) opacity 0.7 bright 1.2
            picture(\"round.png\", 70) at (280, 60, 0) turn (0, 0, 30) blur 4 shadow [4, -4, 3, 0.5]
            steam(120, 150, 0.63, 5) at (60, 90, 0) opacity 0.9
            card(60, 30) round 8 at (60, 60, 0) color #3c8 shadow [4, -6, 6, 0.5] turn (0, 0, 12)
            ball(24) at (150, 70, 20) color #e84
            ball(26) at (75, 165, 40) color mat(#ffc040, rough=0.08, clear=0.7)
            box(40, 40, 12) round 4 at (165, 85, 60) turn (15, 20, 5) color mat(#ffffff, rough=0.05, clear=0.95)
            puff(40, 3) at (165, 60, 25) color #dde opacity 0.8
            steam(80, 120, 0.37, 2) at (250, 110, 0) color #fff opacity 0.9
            light(50) at (60, 60, 0) color #fc6 opacity 0.6
            pool(38, 0.45, \"round.png\", 1) at (110, 60, 5) turn (0, 0, 25)
            pool(26, 0.7) at (255, 180, 5) color #c33
            pool(18, -1, \"round.png\") at (30, 30, 5)
            spark(30) at (290, 210, 0) color #ff8 glow 1
            hoop(60, 5) at (160, 120, 0) color #48f glow 0.6
        ";
        same("flat", src, &[0.0], (320, 240), 0.01);
    }

    /// Without anything clear in the scene turned things are drawn by their own corners.
    #[test]
    fn card_matches_core_turned() {
        let src = "
            screen(240, 200)
            sky(#203050, #102030)
            picture(\"round.png\", 97) at (60, 130, 0) turn (0, 30, 40) shadow [6, -8, 5, 0.6]
            picture(\"stripes.png\", 70) at (180, 60, 0) turn (0, 0, 62) blur 4 shadow [4, -4, 3, 0.5]
            card(150, 9) at (120, 100, 0) turn (0, 0, 35) color #fc6 opacity 0.5
            card(60, 60) at (190, 150, 0) color #3c8 blur 14
            card(50, 26) round 12 at (60, 40, 0) turn (0, 0, -20) color #e6f blur 7
            card(70, 30) round 14 at (120, 170, 0) turn (0, 0, 8) color #fff blur 1.5
            pool(30, 0.3, \"spots.png\", 2) at (120, 60, 5) turn (0, 0, 25) { picture(\"round.png\", 14) at (12, 8, 0) shadow [2, -2, 2, 0.6] }
            ball(14) at (30, 100, 20) color #e84
        ";
        same("turned", src, &[0.0], (240, 200), 0.01);
    }

    /// Several moments in one frame.
    #[test]
    fn card_matches_core_moving() {
        let src = "
            screen(320, 200)
            length(1)
            sky(#456, #234)
            light(60) at (160, 100, 0) color #fa5 glow 0.4
            picture(\"round.png\") at (60 + 900 * t, 100, 0) turn (0, 0, 2000 * t)
            clay(6) { ball(20) at (200, 60 + 700 * t, 10) color #3cf ball(14) at (226, 60 + 500 * t, 10) color #fc3 }
            box(30, 30, 30) at (110, 150, 30) turn (20, 30, 1200 * t) color #c4a
        ";
        same("moving", src, &[0.0, 0.005, 0.01, 0.015], (320, 200), 0.03);
        // what stays lies in layers between what moves; metal and clear things among it
        let src = "
            screen(320, 200)
            length(1)
            sky(#6a1020, #200408)
            light(120) at (160, 100, 0) color #fa5
            card(400, 30) at (160, 40 + 400 * t, 0) color #48c
            picture(\"round.png\", 150) at (90, 100, 0)
            steam(200, 200, 0.3, 2) at (120, 90, 0) opacity 0.8
            picture(\"round.png\", 120) at (240, 110, 0) opacity 0.8
            card(20, 260) at (160, 100, 0) turn (0, 0, 900 * t) color #fd3 opacity 0.6
            ball(26) at (250, 60, 30) color mat(#ffc23a, rough=0.2, metal=1)
            ball(30) at (70 + 300 * t, 150, 40) color mat(#cfe8ff, rough=0.06, clear=0.9)
            box(30, 30, 30) at (160, 160, 20) turn (20, 30, 900 * t) color mat(#ccd, rough=0.3, metal=1)
        ";
        same("layers", src, &[0.0, 0.005, 0.01, 0.015], (320, 200), 0.03);
        // pictures that turn up between the moments of a frame, as those of a folder do
        let src = "
            screen(320, 200)
            length(1)
            sky(#456, #234)
            picture(\"round.png\", 90) at (60 + 500 * t, 60, 0)
            if t > 0.004 { picture(\"stripes.png\", 80) at (160 + 500 * t, 60, 0) }
            if t > 0.008 { picture(\"spots.png\", 80) at (240, 60 + 500 * t, 0) steam(120, 120, 0.4) at (60, 140, 0) }
            pool(30, 0.4 + t, \"spots.png\") at (230, 140, 0)
        ";
        same("arriving", src, &[0.0, 0.005, 0.01, 0.015], (320, 200), 0.03);
    }
}
