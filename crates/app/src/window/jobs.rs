//! Things that take a while and run beside the window: our own command line
//! and Claude Code.

use lepka_core::tr;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};

pub struct Job {
    pub title: String,
    child: Child,
    lines: Receiver<String>,
}

impl Job {
    pub fn start(title: String, mut cmd: Command, wake: impl Fn() + Send + Clone + 'static) -> std::io::Result<Job> {
        let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let (send, lines) = channel();
        let streams: [Option<Box<dyn Read + Send>>; 2] = [
            child.stdout.take().map(|s| Box::new(s) as _),
            child.stderr.take().map(|s| Box::new(s) as _),
        ];
        for s in streams.into_iter().flatten() {
            let (send, wake) = (send.clone(), wake.clone());
            std::thread::spawn(move || {
                for l in BufReader::new(s).split(b'\n') {
                    let Ok(l) = l else { break };
                    // a progress line rewrites itself: keep what it says last
                    let l = String::from_utf8_lossy(&l).trim_end().rsplit('\r').next().unwrap_or("").to_string();
                    if send.send(l).is_err() {
                        break;
                    }
                    wake();
                }
                wake();
            });
        }
        Ok(Job { title, child, lines })
    }

    /// New lines of output, and whether the program has ended (and how).
    pub fn news(&mut self) -> (Vec<String>, Option<bool>) {
        let end = self.child.try_wait().ok().flatten().map(|s| s.success());
        if end.is_some() {
            // let the readers empty the pipes
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        (self.lines.try_iter().filter(|l| !l.is_empty()).collect(), end)
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop();
        let _ = self.child.wait();
    }
}

/// The conversation with Claude Code that belongs to this window.
pub struct Talk {
    id: String,
    begun: bool,
}

pub struct Ask<'a> {
    pub words: &'a str,
    pub scene: &'a Path,
    /// Name and line of the part that is selected.
    pub picked: Option<(String, usize)>,
    pub time: f64,
}

impl Talk {
    pub fn new() -> Talk {
        use std::hash::{BuildHasher, Hasher};
        // two random numbers from the standard library's own hash seeds
        let n = || std::collections::hash_map::RandomState::new().build_hasher().finish();
        let (a, b) = (n(), n());
        let id = format!(
            "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
            a >> 32,
            a >> 16 & 0xffff,
            a & 0xfff,
            0x8000 | (b >> 48 & 0x3fff),
            b & 0xffff_ffff_ffff
        );
        Talk { id, begun: false }
    }

    /// Ask Claude Code to change the scene. It may edit files next to the scene
    /// and run `lepka`, and nothing else without asking.
    pub fn ask(&mut self, a: &Ask, wake: impl Fn() + Send + Clone + 'static) -> Result<Job, String> {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or("lepka".into());
        let exe = if exe.contains(' ') { "lepka".to_string() } else { exe };
        let file = a.scene.file_name().unwrap_or_default().to_string_lossy();
        let mut prompt = format!(
            "You are changing the lepka3d scene `{file}` in the current folder. The person sees it live in a window: \
             every time you save the file, the picture changes.\n\
             The scene language: run `{exe} guide`. After a change run `{exe} look {file} -o .lepka/look.png`, read its remarks, \
             view the picture and fix what is wrong. Change only what is asked for and keep the rest of the file as it is. \
             Answer in the person's language, in one or two short plain sentences about what changed.\n\
             The window shows the moment {:.2} s.\n",
            a.time
        );
        if let Some((name, line)) = &a.picked {
            prompt += &format!("Selected in the window: `{name}`, line {line}. Words like \"this\" and \"it\" mean that part.\n");
        }
        prompt += &format!("\nThe person says: {}", a.words);
        let dir = folder(a.scene);
        let mut last = None;
        // npm installs the program on Windows as a .cmd
        for name in if cfg!(windows) { &["claude", "claude.cmd"][..] } else { &["claude"][..] } {
            let mut c = Command::new(name);
            c.current_dir(&dir).arg("-p").arg(&prompt);
            c.args(if self.begun { ["--resume", &self.id] } else { ["--session-id", &self.id] });
            c.args(["--permission-mode", "acceptEdits", "--allowedTools", &format!("Read Edit Write Bash({exe} *)")]);
            match Job::start("Claude".into(), c, wake.clone()) {
                Ok(j) => {
                    self.begun = true;
                    return Ok(j);
                }
                Err(e) => last = Some(e),
            }
        }
        Err(match last {
            Some(e) if e.kind() == std::io::ErrorKind::NotFound => tr!(
                "Не нашёл Claude Code на этом компьютере. Поставь его или открой claude в папке сцены отдельно: окно всё равно покажет правки сразу.",
                "Claude Code is not installed on this computer. Install it, or run claude in the scene's folder yourself: the window shows its changes anyway."
            ),
            Some(e) => e.to_string(),
            None => String::new(),
        })
    }
}

/// The folder a file is in, never an empty path.
pub fn folder(p: &Path) -> PathBuf {
    match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.into(),
        _ => PathBuf::from("."),
    }
}
