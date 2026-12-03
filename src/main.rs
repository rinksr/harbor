use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const CONFIG: &str = "harbor.toml";
const MIB: f64 = 1048576.0;

// ---------------------------------------------------------------------------
// Machine memory, straight from the kernel: no dependency, no PowerShell in a
// loop. MEMORYSTATUSEX, kernel32, is stable since Windows 2000.
// ---------------------------------------------------------------------------

#[repr(C)]
struct MemoryStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
}

struct Machine {
    total_mib: f64,
    free_mib: f64,
    commit_limit_mib: f64,
    commit_free_mib: f64,
}

fn machine() -> Machine {
    let mut m = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) };
    if ok == 0 {
        return Machine { total_mib: 0.0, free_mib: 0.0, commit_limit_mib: 0.0, commit_free_mib: 0.0 };
    }
    Machine {
        total_mib: m.total_phys as f64 / MIB,
        free_mib: m.avail_phys as f64 / MIB,
        commit_limit_mib: m.total_page_file as f64 / MIB,
        commit_free_mib: m.avail_page_file as f64 / MIB,
    }
}

// ---------------------------------------------------------------------------
// Config: a flat TOML of our own keys, parsed by hand so the build stays
// dependency free.
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Config {
    game_dir: String,
    engine: String,
    res: String,
    dlss: String,
    frame_gen: String,
    fps_cap: String,
    water_light: bool,
    reflection_fallback: bool,
    leave_out: bool,
    gpu_resident: bool,
    preload_jobs: u32,
    min_free_mb: u32,
    extra: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            game_dir: String::from("C:\\Jeux\\GTA VI\\GTA6.Xbox.v1.0.2.1-CYBERLEEK"),
            engine: String::from("auto"),
            res: String::from("1440"),
            dlss: String::from("quality"),
            frame_gen: String::from("off"),
            fps_cap: String::from("30"),
            water_light: false,
            reflection_fallback: true,
            leave_out: true,
            gpu_resident: false,
            preload_jobs: 4,
            min_free_mb: 3072,
            extra: BTreeMap::new(),
        }
    }
}

impl Config {
    fn render(&self) -> String {
        let mut s = String::new();
        s.push_str("# harbor.toml - ce que harbor play et harbor preload posent\n");
        s.push_str("# Les cles inconnues de ce fichier sont posees telles quelles dans\n");
        s.push_str("# l'environnement du moteur, par exemple: VICTORY_TEXSPK_PASS_MS = \"8\"\n\n");
        s.push_str(&format!("game_dir = \"{}\"\n", self.game_dir.replace('\\', "\\\\")));
        s.push_str("# auto: darner.exe puis victory.exe, cherche dans game_dir\n");
        s.push_str(&format!("engine = \"{}\"\n", self.engine));
        s.push_str(&format!("res = \"{}\"\n", self.res));
        s.push_str(&format!("dlss = \"{}\"\n", self.dlss));
        s.push_str(&format!("frame_gen = \"{}\"\n", self.frame_gen));
        s.push_str(&format!("fps_cap = \"{}\"\n", self.fps_cap));
        s.push_str(&format!("water_light = {}\n", self.water_light));
        s.push_str(&format!("reflection_fallback = {}\n", self.reflection_fallback));
        s.push_str(&format!("leave_out = {}\n", self.leave_out));
        s.push_str(&format!("gpu_resident = {}\n", self.gpu_resident));
        s.push_str(&format!("preload_jobs = {}\n", self.preload_jobs));
        s.push_str("# le garde memoire: sous cette RAM libre, le prechargement s'arrete\n");
        s.push_str(&format!("min_free_mb = {}\n", self.min_free_mb));
        for (k, v) in &self.extra {
            s.push_str(&format!("{} = \"{}\"\n", k, v));
        }
        s
    }

    fn load() -> Config {
        let mut c = Config::default();
        let raw = match fs::read_to_string(CONFIG) {
            Ok(r) => r,
            Err(_) => return c,
        };
        for line in raw.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (k, v) = match line.split_once('=') {
                Some(kv) => kv,
                None => continue,
            };
            let k = k.trim();
            let v = v.trim().trim_matches('"').to_string();
            match k {
                "game_dir" => c.game_dir = v,
                "engine" => c.engine = v,
                "res" => c.res = v,
                "dlss" => c.dlss = v,
                "frame_gen" => c.frame_gen = v,
                "fps_cap" => c.fps_cap = v,
                "water_light" => c.water_light = v == "true" || v == "1",
                "reflection_fallback" => c.reflection_fallback = v == "true" || v == "1",
                "leave_out" => c.leave_out = v == "true" || v == "1",
                "gpu_resident" => c.gpu_resident = v == "true" || v == "1",
                "preload_jobs" => c.preload_jobs = v.parse().unwrap_or(4),
                "min_free_mb" => c.min_free_mb = v.parse().unwrap_or(3072),
                _ => {
                    c.extra.insert(k.to_string(), v);
                }
            }
        }
        c
    }

    fn switches(&self) -> Vec<(String, String)> {
        let on = |b: bool| if b { "1".to_string() } else { "0".to_string() };
        let mut v = vec![
            ("VICTORY_MENU_RES".to_string(), self.res.clone()),
            ("VICTORY_MENU_S_RES".to_string(), self.res.clone()),
            ("VICTORY_MENU_DLSS".to_string(), self.dlss.clone()),
            ("VICTORY_MENU_FRAMEGEN".to_string(), on(self.frame_gen == "on")),
            ("VICTORY_MENU_FG_TYPE".to_string(), String::from("auto")),
            ("VICTORY_MENU_FPS".to_string(), self.fps_cap.clone()),
            ("VICTORY_WATER_LIGHT".to_string(), on(self.water_light)),
            ("VICTORY_AMBIENT_SPECULAR".to_string(), on(self.reflection_fallback)),
            ("VICTORY_LEAVE_OUT".to_string(), on(self.leave_out)),
            ("VICTORY_GPU_RESIDENT".to_string(), on(self.gpu_resident)),
            ("VICTORY_FULLSCREEN".to_string(), String::from("0")),
            ("VICTORY_FPS_LINE".to_string(), String::from("1")),
        ];
        for (k, val) in &self.extra {
            v.push((k.clone(), val.clone()));
        }
        v
    }
}

// ---------------------------------------------------------------------------
// Finding the engine and the game.
// ---------------------------------------------------------------------------

fn engine_in(dir: &Path, wanted: &str) -> Option<PathBuf> {
    let names: Vec<&str> = match wanted {
        "auto" => vec!["darner.exe", "victory.exe"],
        other => vec![other],
    };
    for n in names {
        let p = dir.join(n);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn game_dir(cfg: &Config, arg: Option<&str>) -> Option<PathBuf> {
    let d = PathBuf::from(arg.unwrap_or(&cfg.game_dir));
    if d.join("game_scarlett_master.exe").exists() {
        Some(d)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// harbor play
// ---------------------------------------------------------------------------

fn cmd_play(args: &[String]) {
    let cfg = Config::load();
    let dir = match game_dir(&cfg, args.first().map(|s| s.as_str())) {
        Some(d) => d,
        None => {
            eprintln!(
                "game_scarlett_master.exe introuvable dans {}. Corrige game_dir dans {}.",
                args.first().cloned().unwrap_or(cfg.game_dir.clone()),
                CONFIG
            );
            return;
        }
    };
    let exe = match engine_in(&dir, &cfg.engine) {
        Some(e) => e,
        None => {
            eprintln!("aucun moteur dans {} (cherche {})", dir.display(), cfg.engine);
            return;
        }
    };
    let switches = cfg.switches();
    println!("moteur : {}", exe.display());
    for (k, v) in &switches {
        println!("  {}={}", k, v);
    }
    let mut command = Command::new(&exe);
    command.current_dir(&dir);
    for (k, v) in &switches {
        command.env(k, v);
    }
    match command.status() {
        Ok(s) => println!("{} sorti avec {}", exe.file_name().unwrap_or_default().to_string_lossy(), s.code().unwrap_or(-1)),
        Err(e) => eprintln!("lancement impossible : {}", e),
    }
}

// ---------------------------------------------------------------------------
// harbor preload, with the memory guard.
// ---------------------------------------------------------------------------

fn cmd_preload(args: &[String]) {
    let cfg = Config::load();
    let dir = match game_dir(&cfg, args.first().map(|s| s.as_str())) {
        Some(d) => d,
        None => {
            eprintln!("dossier de jeu introuvable; corrige game_dir dans {}", CONFIG);
            return;
        }
    };
    let exe = match engine_in(&dir, &cfg.engine) {
        Some(e) => e,
        None => {
            eprintln!("aucun moteur dans {}", dir.display());
            return;
        }
    };
    let mut command = Command::new(&exe);
    command
        .current_dir(&dir)
        .arg("preload")
        .arg(".")
        .arg("--jobs")
        .arg(cfg.preload_jobs.to_string())
        .env("VICTORY_PRELOAD_JOBS", cfg.preload_jobs.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    println!(
        "prechargement sur {} threads, garde memoire a {} Mo libres\n",
        cfg.preload_jobs, cfg.min_free_mb
    );

    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("lancement impossible : {}", e);
            return;
        }
    };

    let (tx, rx) = mpsc::channel::<String>();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
    }
    drop(tx);

    let started = Instant::now();
    let mut last_check = Instant::now();
    let mut warned = false;
    let mut tail: Vec<String> = Vec::new();

    loop {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(line) => {
                let clean = strip_ansi(&line);
                if clean.trim().is_empty() {
                    continue;
                }
                tail.push(clean.clone());
                if tail.len() > 6 {
                    tail.remove(0);
                }
                println!("{}", clean);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        if last_check.elapsed() >= Duration::from_secs(5) {
            last_check = Instant::now();
            let m = machine();
            if m.free_mib < cfg.min_free_mb as f64 {
                eprintln!(
                    "\n! garde memoire : {:.0} Mo libres, sous le plancher de {} Mo. Arret du prechargement.",
                    m.free_mib, cfg.min_free_mb
                );
                warned = true;
                let _ = child.kill();
                break;
            }
        }

        if let Ok(Some(status)) = child.try_wait() {
            println!("\nprechargement termine : {}", status);
            break;
        }
    }

    let _ = child.wait();
    println!(
        "duree {} min{}",
        started.elapsed().as_secs() / 60,
        if warned { " - arrete par le garde memoire, relance-le : il reprend ou il s'est arrete" } else { "" }
    );
}

// ---------------------------------------------------------------------------
// harbor doctor
// ---------------------------------------------------------------------------

fn cmd_doctor(args: &[String]) {
    let cfg = Config::load();
    let m = machine();
    println!("\n=== harbor doctor ===");
    println!(
        "RAM {:.0} Go, libre {:.0} Mo | commit limite {:.0} Go, libre {:.0} Go",
        (m.total_mib / 1024.0).round(),
        m.free_mib,
        m.commit_limit_mib / 1024.0,
        m.commit_free_mib / 1024.0
    );
    if m.total_mib < 20000.0 {
        println!("! 16 Go : nos logs ont tenu 20,6 Go au dernier run, tu pagineras. 32 Go = la vraie correction.");
    }
    if m.commit_limit_mib - m.total_mib < 20480.0 && m.total_mib < 25000.0 {
        println!("! fichier d'echange sous 24 Go : monte-le a 24 Go mini sur le SSD.");
    }
    let dir = game_dir(&cfg, args.first().map(|s| s.as_str()));
    match &dir {
        Some(d) => {
            println!("dossier de jeu : {} (game_scarlett_master.exe trouve)", d.display());
            for f in [
                "darner.exe",
                "victory.exe",
                "nvngx_dlss.dll",
                "nvngx_dlssg.dll",
                "amd_fidelityfx_upscaler_xbox.dll",
                "D3D12\\D3D12Core.dll",
            ] {
                let p = d.join(f);
                println!("  {:<40} {}", f, if p.exists() { "present" } else { "absent" });
            }
            println!(
                "  moteur que {}play{} prendra : {}",
                "\"",
                "\"",
                engine_in(d, &cfg.engine)
                    .map(|p| p.file_name().unwrap_or_default().to_string_lossy().to_string())
                    .unwrap_or_else(|| String::from("aucun"))
            );
        }
        None => println!(
            "dossier de jeu introuvable ({}) : passe-le en argument ou corrige game_dir",
            cfg.game_dir
        ),
    }
    let gpu = Command::new("powershell")
        .args(["-NoProfile", "-Command", "(Get-CimInstance Win32_VideoController | Select-Object -First 1).Name"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    if !gpu.is_empty() {
        println!("carte : {}", gpu);
    }
}

// ---------------------------------------------------------------------------
// harbor stats: what the engine's logs say.
// ---------------------------------------------------------------------------

fn strip_ansi(s: &str) -> String {
    let b: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == '\u{1b}' && i + 1 < b.len() && b[i + 1] == '[' {
            i += 2;
            while i < b.len() && !b[i].is_ascii_alphabetic() {
                i += 1;
            }
            i += 1;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn num_after(line: &str, key: &str) -> Option<f64> {
    let p = line.find(key)?;
    let tail = &line[p + key.len()..];
    let start = tail.find(|c: char| c.is_ascii_digit() || c == '-')?;
    let tail = &tail[start..];
    let end = tail
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(tail.len());
    tail[..end].parse().ok()
}

fn num_before(line: &str, key: &str) -> Option<f64> {
    let p = line.rfind(key)?;
    let head = &line[..p];
    let start = head
        .rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .map(|i| i + 1)
        .unwrap_or(0);
    if start >= head.len() {
        return None;
    }
    head[start..].replace(',', "").parse().ok()
}

fn stamp(line: &str) -> Option<(u64, u64)> {
    let t = line.find('T')?;
    let rest = &line[t + 1..];
    let b = rest.as_bytes();
    if b.len() < 8 {
        return None;
    }
    let h: u64 = rest[0..2].parse().ok()?;
    let m: u64 = rest[3..5].parse().ok()?;
    let s: u64 = rest[6..8].parse().ok()?;
    let date = &line[..t];
    let mut it = date.rsplit('-');
    let d: u64 = it.next()?.parse().ok()?;
    let mo: u64 = it.next()?.parse().ok()?;
    let y: u64 = it.next()?.parse().ok()?;
    Some((y * 372 + mo * 31 + d, h * 3600 + m * 60 + s))
}

#[derive(Default)]
struct Sample {
    t: u64,
    fps: f64,
    ms: f64,
    draws: f64,
}

#[derive(Default)]
struct Report {
    name: String,
    samples: Vec<Sample>,
    trims: Vec<f64>,
    trim_ms: Vec<f64>,
    reuploads: usize,
    dropped_pipeline: f64,
    dropped_indirect: f64,
    unimplemented: usize,
    errors: usize,
    last_line: String,
}

fn parse_log(path: &Path) -> Option<Report> {
    let raw = fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let mut r = Report {
        name: path.file_name()?.to_string_lossy().to_string(),
        ..Default::default()
    };
    let mut first: Option<(u64, u64)> = None;
    let mut last = 0u64;

    for line in text.lines() {
        let line = strip_ansi(line);
        let now = stamp(&line);
        let t = match (first, now) {
            (None, Some((d, s))) => {
                first = Some((d, s));
                0
            }
            (Some((d0, s0)), Some((d, s))) => {
                let a = (d as i64 - d0 as i64) * 86400 + s as i64 - s0 as i64;
                last = a.max(0) as u64;
                last
            }
            _ => last,
        };
        if line.contains(" fps,") && line.contains("ms/frame") {
            if let (Some(fps), Some(ms)) = (num_before(&line, " fps,"), num_before(&line, " ms/frame")) {
                let draws = num_before(&line, " draws/frame").unwrap_or(0.0);
                r.samples.push(Sample { t, fps, ms, draws });
            }
            if let Some(d) = num_after(&line, "dropped ") {
                r.dropped_pipeline = d;
            }
            if let Some(n) = num_before(&line, " indirect (") {
                r.dropped_indirect = n;
            }
        }
        if line.contains("working set emptied") {
            if let Some(mb) = num_after(&line, "available_before_mib=") {
                r.trims.push(mb);
            }
            if let Some(ms) = num_after(&line, "ms=") {
                r.trim_ms.push(ms);
            }
        }
        if line.contains("texture picked by index changed") {
            r.reuploads += 1;
        }
        if line.contains("pipeline creation method that is not implemented") {
            r.unimplemented += 1;
        }
        if line.contains(" ERROR ") {
            r.errors += 1;
        }
        if !line.trim().is_empty() {
            r.last_line = line.clone();
        }
    }
    Some(r)
}

fn quantile(v: &mut Vec<f64>, p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let i = ((v.len() as f64 - 1.0) * p).round() as usize;
    v[i]
}

fn cmd_stats(args: &[String]) {
    if args.is_empty() {
        eprintln!("usage: harbor stats <log> [log...]");
        return;
    }
    for a in args {
        let r = match parse_log(Path::new(a)) {
            Some(r) => r,
            None => {
                eprintln!("{}: illisible", a);
                continue;
            }
        };
        println!("\n=== {} ===", r.name);
        println!("duree {} min, {} echantillons de fps", last_minutes(&r), r.samples.len());
        if !r.samples.is_empty() {
            let sum: f64 = r.samples.iter().map(|s| s.fps).sum();
            let avg = sum / r.samples.len() as f64;
            let mut fps: Vec<f64> = r.samples.iter().map(|s| s.fps).collect();
            let p1 = quantile(&mut fps, 0.01);
            let p50 = quantile(&mut fps.clone(), 0.5);
            let mut ms: Vec<f64> = r.samples.iter().map(|s| s.ms).collect();
            let ms95 = quantile(&mut ms, 0.95);
            let drmax = r.samples.iter().map(|s| s.draws).fold(0.0, f64::max);
            println!(
                "fps moyen {:.1}, median {:.1}, pire {:.1} | frame p95 {:.1} ms | draws/frame max {:.0}",
                avg, p50, p1, ms95, drmax
            );
            let mut blocks: BTreeMap<u64, (f64, usize)> = BTreeMap::new();
            for s in &r.samples {
                let e = blocks.entry(s.t / 600).or_insert((0.0, 0));
                e.0 += s.fps;
                e.1 += 1;
            }
            print!("par tranche de 10 min :");
            for (b, (sum, n)) in &blocks {
                print!(" {}={:.1}", b * 10, sum / *n as f64);
            }
            println!(" fps");
        }
        if !r.trims.is_empty() {
            let mut t = r.trims.clone();
            let tmin = t.iter().cloned().fold(f64::MAX, f64::min);
            let tmed = quantile(&mut t, 0.5);
            let mut d = r.trim_ms.clone();
            let dmed = quantile(&mut d, 0.5);
            let dmax = d.last().cloned().unwrap_or(0.0);
            println!(
                "collines memoire : {} vidages, RAM libre avant min {:.0} Mo / median {:.0} Mo",
                r.trims.len(),
                tmin,
                tmed
            );
            println!("cout d'un vidage : median {:.0} ms, max {:.0} ms", dmed, dmax);
        }
        println!(
            "textures re-uploadées {} | draws jetes (pipeline) {:.0} | indirect {:.0} | methodes absentes {} | erreurs {}",
            r.reuploads, r.dropped_pipeline, r.dropped_indirect, r.unimplemented, r.errors
        );
    }
}

fn last_minutes(r: &Report) -> u64 {
    r.samples.last().map(|s| s.t / 60).unwrap_or(0)
}

// ---------------------------------------------------------------------------

fn cmd_config(args: &[String]) {
    if args.first().map(|s| s.as_str()) == Some("write") || !Path::new(CONFIG).exists() {
        let d = Config::default();
        match fs::write(CONFIG, d.render()) {
            Ok(_) => println!("{} ecrit", CONFIG),
            Err(e) => eprintln!("ecriture impossible : {}", e),
        }
        return;
    }
    match fs::read_to_string(CONFIG) {
        Ok(t) => print!("{}", t),
        Err(e) => eprintln!("lecture impossible : {}", e),
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("doctor") => cmd_doctor(&args[1..]),
        Some("stats") => cmd_stats(&args[1..]),
        Some("config") => cmd_config(&args[1..]),
        Some("play") => cmd_play(&args[1..]),
        Some("preload") => cmd_preload(&args[1..]),
        _ => println!(
            "harbor - launcher pour la couche de compatibilite Xbox Series\n\n\
             usage:\n  \
             harbor doctor [dossier du jeu]   etat de la machine et du dossier\n  \
             harbor preload [dossier]         precharge les shaders, avec garde memoire\n  \
             harbor play [dossier]            lance le moteur avec les switches de harbor.toml\n  \
             harbor stats <log...>            ce que disent les logs\n  \
             harbor config [write]            ecrit ou affiche harbor.toml\n"
        ),
    }
}
