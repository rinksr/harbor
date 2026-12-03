use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const CONFIG: &str = "harbor.toml";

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
    let end = head.len();
    let start = head.rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).map(|i| i + 1).unwrap_or(0);
    if start >= end {
        return None;
    }
    head[start..end].replace(',', "").parse().ok()
}

fn seconds_of(line: &str) -> Option<u64> {
    let t = line.find('T')?;
    let rest = &line[t + 1..];
    let b = rest.as_bytes();
    if b.len() < 8 {
        return None;
    }
    let h: u64 = rest[0..2].parse().ok()?;
    let m: u64 = rest[3..5].parse().ok()?;
    let s: u64 = rest[6..8].parse().ok()?;
    Some(h * 3600 + m * 60 + s)
}

fn day_of(line: &str) -> Option<u64> {
    let t = line.find('T')?;
    let date = &line[..t];
    let mut it = date.rsplit('-');
    let d: u64 = it.next()?.parse().ok()?;
    let mo: u64 = it.next()?.parse().ok()?;
    let y: u64 = it.next()?.parse().ok()?;
    Some(y * 372 + mo * 31 + d)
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
    crashes: usize,
    started: Option<u64>,
    ended: Option<u64>,
    last_line: String,
}

fn parse_log(path: &Path) -> Option<Report> {
    let raw = fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let mut r = Report {
        name: path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
        ..Default::default()
    };
    let mut last_abs = 0u64;
    let mut first_abs: Option<u64> = None;

    for line in text.lines() {
        let line = strip_ansi(line);
        let abs = match (day_of(&line), seconds_of(&line)) {
            (Some(d), Some(s)) => d * 86400 + s,
            _ => 0,
        };
        if abs > 0 {
            if first_abs.is_none() {
                first_abs = Some(abs);
            }
            last_abs = abs;
        }
        let t = match first_abs {
            Some(f) if abs > 0 => abs - f,
            _ => last_abs.saturating_sub(first_abs.unwrap_or(0)),
        };

        if line.contains(" fps,") && line.contains("ms/frame") {
            let fps = num_before(&line, " fps,");
            let ms = num_before(&line, " ms/frame");
            if let (Some(fps), Some(ms)) = (fps, ms) {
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
        if line.contains("BacktraceBreakpad") || line.contains("minidump") {
            r.crashes += 1;
        }
        if !line.trim().is_empty() {
            r.last_line = line.clone();
        }
    }
    r.started = first_abs;
    r.ended = if last_abs > 0 { Some(last_abs - first_abs.unwrap_or(last_abs)) } else { None };
    Some(r)
}

fn pct(v: &mut Vec<f64>, p: f64) -> f64 {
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
        let path = PathBuf::from(a);
        let r = match parse_log(&path) {
            Some(r) => r,
            None => {
                eprintln!("{}: unreadable", a);
                continue;
            }
        };
        println!("\n=== {} ===", r.name);
        let dur = r.ended.unwrap_or(0);
        println!(
            "duree {} min, {} echantillons de fps",
            dur / 60,
            r.samples.len()
        );
        if !r.samples.is_empty() {
            let sum: f64 = r.samples.iter().map(|s| s.fps).sum();
            let avg = sum / r.samples.len() as f64;
            let mut fps: Vec<f64> = r.samples.iter().map(|s| s.fps).collect();
            let p1 = pct(&mut fps, 0.01);
            let p50 = pct(&mut fps.clone(), 0.5);
            let mut ms: Vec<f64> = r.samples.iter().map(|s| s.ms).collect();
            let ms95 = pct(&mut ms, 0.95);
            let drmax = r.samples.iter().map(|s| s.draws).fold(0.0, f64::max);
            println!(
                "fps moyen {:.1}, median {:.1}, pire {:.1} | frame p95 {:.1} ms",
                avg, p50, p1, ms95
            );
            println!("draws/frame max {:.0}", drmax);

            let mut buckets: Vec<f64> = Vec::new();
            let mut counts: Vec<usize> = Vec::new();
            for s in &r.samples {
                let b = (s.t / 600) as usize;
                while buckets.len() <= b {
                    buckets.push(0.0);
                    counts.push(0);
                }
                buckets[b] += s.fps;
                counts[b] += 1;
            }
            print!("par tranche de 10 min :");
            for (i, (s, c)) in buckets.iter().zip(counts.iter()).enumerate() {
                if *c > 0 {
                    print!(" {}={:.1}", i * 10, s / *c as f64);
                }
            }
            println!(" fps");
        }
        if !r.trims.is_empty() {
            let mut t = r.trims.clone();
            let tmin = *t.iter().fold(&f64::MAX, |a, b| if b < a { b } else { a });
            let tmed = pct(&mut t, 0.5);
            let mut d = r.trim_ms.clone();
            let dmed = pct(&mut d, 0.5);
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
            "textures re-uploadées {} | draws jetés (pipeline) {:.0} | indirect {:.0} | methodes absentes {} | erreurs {} | crash {}",
            r.reuploads, r.dropped_pipeline, r.dropped_indirect, r.unimplemented, r.errors, r.crashes
        );
        println!("derniere ligne : {}", r.last_line.chars().take(150).collect::<String>());
    }
}

fn ps(script: &str) -> String {
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => String::new(),
    }
}

fn mib(kb: f64) -> f64 {
    kb / 1024.0
}

fn cmd_doctor(game: Option<&str>) {
    println!("\n=== harbor doctor ===");
    let mem = ps(
        "$o=Get-CimInstance Win32_OperatingSystem; \
         $c=Get-CimInstance Win32_ComputerSystem; \
         $p=Get-CimInstance Win32_PageFileUsage; \
         '{0} {1} {2} {3} {4}' -f ($c.TotalPhysicalMemory/1KB),($o.FreePhysicalMemory), \
         ($o.TotalVirtualMemorySize),($o.FreeVirtualMemory),($p.AllocatedBaseSize)",
    );
    let v: Vec<f64> = mem
        .split_whitespace()
        .filter_map(|x| x.parse::<f64>().ok())
        .collect();
    if v.len() >= 5 {
        let total = mib(v[0]);
        let free = mib(v[1]);
        let commit_limit = mib(v[2]);
        let commit_free = mib(v[3]);
        let page = v[4];
        println!(
            "RAM {} Go, libre {:.0} Mo | commit limite {:.0} Go, libre {:.0} Go",
            (total / 1024.0).round(),
            free,
            commit_limit / 1024.0,
            commit_free / 1024.0
        );
        println!("fichier d'echange alloue {:.0} Go", page / 1024.0);
        if total < 20000.0 {
            println!("! 16 Go : le jeu a tenu 20,6 Go au dernier run, tu pagineras. 32 Go = la vraie correction.");
        }
        if page < 20480.0 && total < 25000.0 {
            println!("! page file sous 24 Go : passe-le a 24 Go mini (systeme, sur le SSD).");
        }
    }
    let gpu = ps("(Get-CimInstance Win32_VideoController | Select-Object -First 1).Name");
    if !gpu.is_empty() {
        println!("carte : {}", gpu);
    }
    if let Some(g) = game {
        let dir = PathBuf::from(g);
        let exe = dir.join("game_scarlett_master.exe");
        println!(
            "dossier de jeu : {}",
            if exe.exists() { "trouve (game_scarlett_master.exe)" } else { "game_scarlett_master.exe ABSENT" }
        );
        for f in ["darner.exe", "victory.exe", "nvngx_dlss.dll", "nvngx_dlssg.dll", "amd_fidelityfx_upscaler_xbox.dll", "D3D12/D3D12Core.dll"] {
            let p = dir.join(f);
            println!("  {:<42} {}", f, if p.exists() { "present" } else { "absent" });
        }
        let drive = dir.to_string_lossy().chars().take(2).collect::<String>();
        let disk = ps(&format!(
            "(Get-PSDrive -Name '{}').Free/1MB",
            drive.trim_end_matches(':')
        ));
        if let Ok(mo) = disk.parse::<f64>() {
            println!("disque {} libre {:.0} Go (page file inclus)", drive, mo / 1024.0);
        }
    } else {
        println!("(donne le dossier du jeu pour verifier les fichiers : harbor doctor \"C:\\Jeux\\GTA VI\\...\")");
    }
}

fn cmd_config() {
    if Path::new(CONFIG).exists() {
        println!("{} :", CONFIG);
        if let Ok(t) = fs::read_to_string(CONFIG) {
            print!("{}", t);
        }
    } else {
        let d = "# harbor.toml - ecrit par harbor config\n\
                 game_dir = \"C:\\\\Jeux\\\\GTA VI\\\\GTA6.Xbox.v1.0.2.1-CYBERLEEK\"\n\
                 engine = \"darner.exe\"\n\
                 resolution = 1440\n\
                 preset = \"low\"\n\
                 upscaler = \"dlss-quality\"\n\
                 frame_gen = \"off\"\n\
                 ray_tracing = false\n\
                 commit_floor_mb = 6144\n\
                 preload_jobs = 4\n";
        if fs::write(CONFIG, d).is_ok() {
            println!("{} cree (relance la commande pour l'afficher)", CONFIG);
        }
    }
}

fn env_for_frame_gen(v: &str) -> (&'static str, &'static str) {
    match v {
        "on" => ("VICTORY_FRAMEGEN", "1"),
        _ => ("VICTORY_FRAMEGEN", "0"),
    }
}

fn cmd_play(game: &str) {
    let mut engine = "darner.exe".to_string();
    let dir = PathBuf::from(game);
    if !dir.join(&engine).exists() && dir.join("victory.exe").exists() {
        engine = "victory.exe".to_string();
    }
    let exe = dir.join(&engine);
    if !exe.exists() {
        eprintln!("{} introuvable dans {}", engine, game);
        return;
    }
    let fg = if env::var("HARBOR_FG").ok().as_deref() == Some("on") { "on" } else { "off" };
    let (k, v) = env_for_frame_gen(fg);
    println!("lancement de {} (frame generation : {})", engine, fg);
    let st = Command::new(&exe)
        .current_dir(&dir)
        .env(k, v)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    match st {
        Ok(s) => println!("{} sorti avec {}", engine, s.code().unwrap_or(-1)),
        Err(e) => eprintln!("echec : {}", e),
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("doctor") => cmd_doctor(args.get(1).map(|s| s.as_str())),
        Some("stats") => cmd_stats(&args[1..]),
        Some("config") => cmd_config(),
        Some("play") => match args.get(1) {
            Some(g) => cmd_play(g),
            None => eprintln!("usage: harbor play <dossier du jeu>"),
        },
        _ => println!(
            "harbor - launcher pour la couche de compatibilite Xbox Series\n\n\
              usage:\n  \
              harbor doctor [dossier du jeu]   etat de la machine et du dossier\n  \
              harbor stats <log...>            ce que disent les logs (fps, memoire)\n  \
              harbor config                    ecrit ou affiche harbor.toml\n  \
              harbor play <dossier du jeu>     lance le moteur\n"
        ),
    }
}
