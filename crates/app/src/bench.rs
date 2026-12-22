//! `lepka bench`: how fast this computer makes clips, measured on a real one.

use crate::gpu::card::Card;
use crate::movie::{Plan, by_card, by_processor, ready};
use crate::{Done, Opened, Opts};
use lepka_core::{Scene, tr};
use rayon::prelude::*;
use std::time::Instant;

const SAMPLE: &str = include_str!("../../../examples/pelmen.lepka");

/// The processor is slow: a few frames spread over the clip tell enough.
const PROBES: u32 = 6;

pub fn bench(o: &Opts) -> Done {
    let s = match &o.files[..] {
        [] => Opened { path: "pelmen.lepka".into(), scene: Scene::parse(SAMPLE).map_err(|d| d.msg.clone())? },
        _ => crate::open(o)?,
    };
    let world = s.at(0.0, &o.knobs)?;
    let mut own = o.clone();
    own.size = Some(o.size.or(world.finish.size).unwrap_or((1920, 1080)));
    let p = Plan::new(&s, &own, true)?;
    let clip = p.frames as f64 / p.fps;
    println!(
        "{}",
        tr!(
            "Замер: {}, {}x{}, {} кадров, {:.0} с. Ничего никуда не отправляется.",
            "Measuring: {}, {}x{}, {} frames, {:.0} s. Nothing is sent anywhere.",
            s.path.display(), p.size.0, p.size.1, p.frames, clip
        )
    );
    let line = |who: &str, a_frame: f64| {
        let all = a_frame * p.frames as f64;
        println!(
            "{}",
            tr!("{}: {:.4} с на кадр, весь ролик {:.1} с", "{}: {:.4} s a frame, the whole clip {:.1} s", who, a_frame, all)
        );
    };
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut slow = None;
    if o.card != Some(true) {
        let t = Instant::now();
        let probes = PROBES.min(p.frames);
        for k in 0..probes {
            by_processor(&p, k * p.frames / probes)?;
        }
        let a_frame = t.elapsed().as_secs_f64() / probes as f64;
        line(&tr!("Процессор, потоков: {}", "Processor, threads: {}", cores), a_frame);
        slow = Some(a_frame);
    }
    if o.card == Some(false) {
        return Ok(());
    }
    let mut card = match Card::open() {
        Ok(c) => c,
        Err(e) => {
            println!("{}", tr!("Видеокарта: {}", "Graphics card: {}", e));
            return Ok(());
        }
    };
    // the first frame also prepares the card's programs
    by_card(&p, &mut card, 0..1, |_, _| Ok(()))?;
    let t = Instant::now();
    let mut n = 0;
    let frames = if card.real { p.frames } else { PROBES.min(p.frames) };
    by_card(&p, &mut card, 0..frames, |_, _| {
        n += 1;
        Ok(())
    })?;
    let a_frame = t.elapsed().as_secs_f64() / n as f64;
    line(&card.name.clone(), a_frame);
    // which of the two has to wait for the other
    let t = Instant::now();
    let group = p.frames.min(8);
    (0..group).into_par_iter().try_for_each(|k| ready(&p, k * p.frames / group, true).map(|_| ()))?;
    println!("{}", tr!("Из них подготовка кадра процессором: {:.4} с", "Of that, the processor prepares a frame in {:.4} s", t.elapsed().as_secs_f64() / group as f64));
    if !card.real {
        println!("{}", tr!("Это не видеокарта, а программа вместо неё: такой замер ничего не говорит о картах.", "This is a program in place of a graphics card: the number says nothing about real ones."));
    } else if let Some(slow) = slow {
        println!("{}", tr!("Видеокарта быстрее в {:.0} раз.", "The graphics card is {:.0} times faster.", slow / a_frame));
        println!("{}", tr!("Секунда ролика готовится за {:.2} с.", "One second of the clip takes {:.2} s.", a_frame * p.fps));
    }
    Ok(())
}
