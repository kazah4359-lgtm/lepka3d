//! How long the card works on each part of a frame, by its own clock. Only `bench`
//! asks for it.

use eframe::wgpu;
use std::cell::RefCell;

/// What the card has just finished when it looks at its clock.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    /// The gap before a moment: the card waits or takes in what changed.
    Wait,
    Solids,
    /// What all moments of a frame share: solids and flat things that stay.
    Keep,
    Flats,
    Sum,
    /// Halo, grain and the copy for the way back.
    Finish,
}

pub const STEPS: [Step; 6] = [Step::Wait, Step::Solids, Step::Keep, Step::Flats, Step::Sum, Step::Finish];

const MOST: u32 = 512;

pub struct Clock {
    set: wgpu::QuerySet,
    here: wgpu::Buffer,
    out: wgpu::Buffer,
    looks: RefCell<Vec<Step>>,
    tick: f64,
}

impl Clock {
    pub const NEEDS: wgpu::Features = wgpu::Features::TIMESTAMP_QUERY.union(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Clock> {
        if !device.features().contains(Self::NEEDS) {
            return None;
        }
        let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some("clock"), size: MOST as u64 * 8, usage, mapped_at_creation: false });
        Some(Clock {
            set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("clock"), ty: wgpu::QueryType::Timestamp, count: MOST }),
            here: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            out: buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            looks: RefCell::default(),
            tick: queue.get_timestamp_period() as f64 * 1e-9,
        })
    }

    pub fn look(&self, e: &mut wgpu::CommandEncoder, done: Step) {
        let mut l = self.looks.borrow_mut();
        if (l.len() as u32) < MOST {
            e.write_timestamp(&self.set, l.len() as u32);
            l.push(done);
        }
    }

    /// Seconds for each step of the frame drawn last. Waits for the card.
    pub fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> [f64; STEPS.len()] {
        let looks = std::mem::take(&mut *self.looks.borrow_mut());
        let n = looks.len() as u32;
        let mut e = device.create_command_encoder(&Default::default());
        e.resolve_query_set(&self.set, 0..n, &self.here, 0);
        e.copy_buffer_to_buffer(&self.here, 0, &self.out, 0, n as u64 * 8);
        queue.submit([e.finish()]);
        self.out.map_async(wgpu::MapMode::Read, .., |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let mut sum = [0.0; STEPS.len()];
        if let Ok(data) = self.out.get_mapped_range(..) {
            let t: Vec<u64> = data.chunks_exact(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
            for i in 1..looks.len() {
                let k = STEPS.iter().position(|s| *s == looks[i]).unwrap();
                sum[k] += t[i].saturating_sub(t[i - 1]) as f64 * self.tick;
            }
        }
        self.out.unmap();
        sum
    }
}
