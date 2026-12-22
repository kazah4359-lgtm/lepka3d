//! `lepka bench`: how fast this computer makes clips, measured on a real one.

use crate::gpu::card::Card;
use crate::gpu::clock::STEPS;
use crate::movie::{Plan, RAYS, by_card, by_processor, ffmpeg, ready_all};
use crate::{Done, Opened, Opts};
use lepka_core::{Scene, tr};
use std::io::Write;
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
    let mut kept = Vec::new();
    let spent = by_card(&p, &mut card, 0..frames, |_, rgb| {
        n += 1;
        if kept.len() < 50 {
            kept.push(rgb);
        }
        Ok(())
    })?;
    let a_frame = t.elapsed().as_secs_f64() / n as f64;
    line(&card.name.clone(), a_frame);

    // where that time goes
    let ms = |s: f64| s * 1000.0;
    let share = |s: f64| ms(s / n as f64);
    println!(
        "{}",
        tr!(
            "Из {:.1} мс на кадр: ждали процессор {:.1}, передавали видеокарте {:.1}, ждали видеокарту {:.1}.",
            "Of the {:.1} ms a frame: waiting for the processor {:.1}, handing over to the card {:.1}, waiting for the card {:.1}.",
            ms(a_frame), share(spent.unready), share(spent.handing), share(spent.drawing)
        )
    );
    let t = Instant::now();
    let group = p.frames.min(8);
    let parts = (p.frames / group).min(4);
    for k in 0..parts {
        let from = k * p.frames / parts;
        ready_all(&p, from..from + group);
    }
    println!("{}", tr!("Подготовка кадра процессором, по {} сразу: {:.1} мс", "The processor prepares a frame, {} at once, in {:.1} ms", group, ms(t.elapsed().as_secs_f64() / (group * parts) as f64)));
    let looks = if card.real { 25.min(p.frames) } else { PROBES.min(p.frames) };
    let mut steps = [0.0; STEPS.len()];
    let mut moments = 0;
    for k in 0..looks {
        let i = k * p.frames / looks;
        let r = ready_all(&p, i..i + 1).remove(0)?;
        moments += r.len();
        let Some(s) = card.timed(&r, p.size, RAYS) else { break };
        steps.iter_mut().zip(s).for_each(|(a, b)| *a += ms(b) / looks as f64);
    }
    if steps.iter().sum::<f64>() > 0.0 {
        println!(
            "{}",
            tr!(
                "По часам видеокарты {:.1} мс, моментов в кадре {:.1}: простой {:.1}, глина {:.1}, общее для всех моментов {:.1}, плоское {:.1}, сложение {:.1}, ореол и выдача {:.1}.",
                "By the card's clock {:.1} ms, {:.1} moments a frame: idle {:.1}, clay {:.1}, shared by all moments {:.1}, flat things {:.1}, adding up {:.1}, halo and way out {:.1}.",
                steps.iter().sum::<f64>(), moments as f64 / looks as f64, steps[0], steps[1], steps[2], steps[3], steps[4], steps[5]
            )
        );
    }
    let to = std::env::temp_dir().join(format!("lepka-bench-{}.mp4", std::process::id()));
    if let Ok(mut c) = ffmpeg(&to, p.size, p.fps, false) {
        let t = Instant::now();
        let mut pipe = c.stdin.take().unwrap();
        for f in &kept {
            let _ = pipe.write_all(f.as_flattened());
        }
        drop(pipe);
        let _ = c.wait();
        println!("{}", tr!("Запись видео, идёт одновременно: {:.1} мс на кадр", "Writing the video, at the same time: {:.1} ms a frame", ms(t.elapsed().as_secs_f64() / kept.len() as f64)));
        let _ = std::fs::remove_file(&to);
    }
    if !card.real {
        println!("{}", tr!("Это не видеокарта, а программа вместо неё: такой замер ничего не говорит о картах.", "This is a program in place of a graphics card: the number says nothing about real ones."));
    } else if let Some(slow) = slow {
        println!("{}", tr!("Видеокарта быстрее в {:.0} раз.", "The graphics card is {:.0} times faster.", slow / a_frame));
        println!("{}", tr!("Секунда ролика готовится за {:.2} с.", "One second of the clip takes {:.2} s.", a_frame * p.fps));
    }
    Ok(())
}
