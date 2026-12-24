//! `deflickerfy web`: the tool as a page in the browser.  The page and the work are both on this computer; nobody else can reach it.
use crate::{
    args::Web, beside, clean_seen, command::quoted, default_output, find_ffmpeg, probe, times, Codec, Light, Options, Video, Writer,
};
use std::{
    collections::HashMap,
    fs::{self, File},
    hash::{BuildHasher, RandomState},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Sender},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

const PORT: u16 = 4680;
const FOLDER: &str = "deflickerfy-web-";
/// widest picture for each half of the comparison, and for the one shown during the work
const HALF: usize = 960;
const LIVE: usize = 640;

const PAGE: &[u8] = include_bytes!("../web/index.html");
const STYLE: &[u8] = include_bytes!("../web/app.css");
const SCRIPT: &[u8] = include_bytes!("../web/app.js");
const MARK: &[u8] = include_bytes!("../web/mark.svg");

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum State {
    #[default]
    Idle,
    Waiting,
    Working,
    Done,
    Failed,
}

struct Item {
    name: String,
    file: PathBuf,
    /// for everything made from this video
    folder: PathBuf,
    bytes: u64,
    video: Video,
    state: State,
    options: Options,
    done: usize,
    total: Option<usize>,
    changed: usize,
    began: Option<Instant>,
    seconds: f64,
    problem: String,
    /// counts the runs, so that the page never shows the picture of an older one
    run: usize,
    result: Option<PathBuf>,
    both: Option<PathBuf>,
    live: Arc<Vec<u8>>,
    stop: Arc<AtomicBool>,
}

struct Shared {
    items: Mutex<HashMap<String, Item>>,
    jobs: Mutex<Sender<String>>,
    folder: PathBuf,
    ffmpeg: PathBuf,
    port: u16,
}

impl Shared {
    fn items(&self) -> MutexGuard<'_, HashMap<String, Item>> {
        self.items.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// a name that nobody can guess; the hasher's keys come from the system's source of chance
fn secret() -> String {
    (0..2).map(|i| format!("{:016x}", RandomState::new().hash_one((i, std::process::id(), Instant::now())))).collect()
}

pub fn serve(inputs: &[PathBuf], w: &Web, ffmpeg: Option<&Path>) -> Result<(), String> {
    let ffmpeg = find_ffmpeg(ffmpeg)?;
    let listen = |p| TcpListener::bind((Ipv4Addr::LOCALHOST, p));
    let door = match w.port {
        Some(p) => listen(p).map_err(|e| format!("port {p} cannot be used ({e})"))?,
        None => listen(PORT).or_else(|_| listen(0)).map_err(|e| format!("no port could be opened ({e})"))?,
    };
    let port = door.local_addr().map_err(|e| e.to_string())?.port();
    sweep(port);
    let folder = std::env::temp_dir().join(format!("{FOLDER}{port}-{}", secret()));
    let mut make = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(&folder).map_err(|e| format!("{} could not be made ({e})", folder.display()))?;

    let (jobs, todo) = channel::<String>();
    let all = Arc::new(Shared { items: Default::default(), jobs: Mutex::new(jobs), folder: folder.clone(), ffmpeg, port });
    let mut ids = vec![];
    for i in inputs {
        let name = i.file_name().unwrap_or(i.as_os_str()).to_string_lossy().into_owned();
        match add(&all, secret(), name, i.clone()) {
            Ok(id) => ids.push(id),
            Err(e) => {
                let _ = fs::remove_dir_all(&folder);
                return Err(e);
            }
        }
    }
    let a = all.clone();
    ctrlc::set_handler(move || {
        a.items().values().for_each(|i| i.stop.store(true, Ordering::Relaxed));
        let _ = fs::remove_dir_all(&a.folder);
        println!();
        std::process::exit(0);
    })
    .map_err(|e| format!("Ctrl-C cannot be listened for ({e})"))?;
    // one video at a time: they would only fight over the graphics chip
    let a = all.clone();
    std::thread::spawn(move || todo.iter().for_each(|id| work(&a, &id)));

    let address = format!("http://localhost:{port}/");
    println!("Deflickerfy is at {address}\nOnly this computer can reach it. Press Ctrl-C to stop.");
    let full = if ids.is_empty() { address } else { format!("{address}#{}", ids.join(",")) };
    if !ids.is_empty() && w.quiet {
        println!("With your videos: {full}");
    }
    if !w.quiet {
        open(&full);
    }
    for c in door.incoming().flatten() {
        let a = all.clone();
        std::thread::spawn(move || {
            let _ = answer(&a, c);
        });
    }
    Ok(())
}

/// Throws away what earlier runs left behind when they were killed: folders whose port nobody answers at.
fn sweep(mine: u16) {
    for e in fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(port) = name.strip_prefix(FOLDER).and_then(|n| n.split('-').next()?.parse::<u16>().ok()) else { continue };
        let there = || TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_millis(300)).is_ok();
        if port == mine || !there() {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

fn open(url: &str) {
    let (program, first): (_, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else {
        ("xdg-open", &[])
    };
    let _ = Command::new(program).args(first).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn add(all: &Shared, id: String, name: String, file: PathBuf) -> Result<String, String> {
    let video = probe(&all.ffmpeg, &file).map_err(|e| if file.is_file() { format!("no video could be read from {name}") } else { e })?;
    let folder = all.folder.join(&id);
    fs::create_dir_all(&folder).map_err(|e| format!("{} could not be made ({e})", folder.display()))?;
    let item = Item {
        bytes: fs::metadata(&file).map_or(0, |m| m.len()),
        name,
        file,
        folder,
        video,
        state: State::Idle,
        options: Options::default(),
        done: 0,
        total: None,
        changed: 0,
        began: None,
        seconds: 0.,
        problem: String::new(),
        run: 0,
        result: None,
        both: None,
        live: Default::default(),
        stop: Default::default(),
    };
    all.items().insert(id.clone(), item);
    Ok(id)
}

/// a size that fits in `most` pixels across, both sides even
fn fit(w: usize, h: usize, most: usize) -> (usize, usize) {
    let s = (most as f64 / w.max(h) as f64).min(1.);
    let even = |v: usize| (((v as f64 * s) / 2.).round() as usize * 2).max(2);
    (even(w), even(h))
}

/// width and height, then the frame before, then after; three bytes a pixel
fn picture(was: &[u8], is: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (sw, sh) = fit(w, h, LIVE);
    let mut o = Vec::with_capacity(4 + 6 * sw * sh);
    o.extend((sw as u16).to_le_bytes());
    o.extend((sh as u16).to_le_bytes());
    for f in [was, is] {
        for y in 0..sh {
            let row = y * h / sh * w;
            for x in 0..sw {
                let i = 3 * (row + x * w / sw);
                o.extend_from_slice(&f[i..i + 3]);
            }
        }
    }
    o
}

/// what happens to one video on the list, from start to end
fn work(all: &Shared, id: &str) {
    let (file, folder, name, video, mut o, stop) = {
        let mut items = all.items();
        let Some(i) = items.get_mut(id).filter(|i| i.state == State::Waiting) else { return };
        i.state = State::Working;
        i.began = Some(Instant::now());
        (i.file.clone(), i.folder.clone(), i.name.clone(), i.video.clone(), i.options.clone(), i.stop.clone())
    };
    let name = default_output(Path::new(&name), o.codec);
    let ending = name.extension().unwrap_or_default().to_string_lossy().into_owned();
    let (result, both) = (folder.join(format!("result.{ending}")), folder.join("both.mp4"));
    o.output = Some(result.clone());
    o.overwrite = true;
    o.ffmpeg = Some(all.ffmpeg.clone());

    // next to the result, a copy with both pictures in it that every browser can play: they can never run apart
    let look = Options { compare: true, codec: Codec::H264, quality: Some(18), ..o.clone() };
    let (hw, hh) = fit(video.w, video.h, HALF);
    let mut second = Writer::new(&all.ffmpeg, &file, &both, &video, &look, Some((2 * hw, hh))).ok();
    let mut last = None::<Instant>;
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        clean_seen(&file, &o, |s| {
            if second.as_mut().is_some_and(|w| !w.write(&beside(s.was, s.is, video.w, false))) {
                second = None;
            }
            let show = last.is_none_or(|t| t.elapsed().as_millis() >= 120).then(|| picture(s.was, s.is, video.w, video.h));
            if let Some(i) = all.items().get_mut(id) {
                (i.done, i.total) = (s.done, s.total);
                if let Some(p) = show {
                    i.live = Arc::new(p);
                    last = Some(Instant::now());
                }
            }
            !stop.load(Ordering::Relaxed)
        })
    }))
    .unwrap_or_else(|_| Err("the graphics chip gave up on this video".into()));
    let both = second.and_then(|w| w.finish().ok()).map(|_| both);

    let mut items = all.items();
    let Some(i) = items.get_mut(id) else {
        drop(items);
        let _ = fs::remove_dir_all(folder); // taken off the list meanwhile
        return;
    };
    i.seconds = i.began.map_or(0., |b| b.elapsed().as_secs_f64());
    match done {
        Ok(d) => {
            (i.state, i.done, i.total, i.changed) = (State::Done, d.frames, Some(d.frames), d.changed);
            (i.result, i.both) = (Some(result), both);
        }
        Err(_) if stop.load(Ordering::Relaxed) => i.state = State::Idle,
        Err(e) => (i.state, i.problem) = (State::Failed, e),
    }
}

fn describe(id: &str, i: &Item) -> String {
    let n = |v: Option<f64>| v.map_or("null".into(), |v| format!("{v:.3}"));
    let state = match i.state {
        State::Idle => "idle",
        State::Waiting => "waiting",
        State::Working => "working",
        State::Done => "done",
        State::Failed => "failed",
    };
    let v = &i.video;
    let seconds = if i.state == State::Working { i.began.map_or(0., |b| b.elapsed().as_secs_f64()) } else { i.seconds };
    format!(
        "{{\"id\":{},\"name\":{},\"bytes\":{},\"width\":{},\"height\":{},\"shape\":{:.5},\"fps\":{:.3},\"seconds\":{},\"hdr\":{},\"sound\":{},\"state\":\"{state}\",\"run\":{},\"done\":{},\"total\":{},\"changed\":{},\"took\":{seconds:.2},\"problem\":{},\"start\":{:.3},\"duration\":{},\"only\":[{}],\"saved\":{},\"size\":{},\"both\":{},\"live\":{},\"stopping\":{}}}",
        quoted(id),
        quoted(&i.name),
        i.bytes,
        v.w,
        v.h,
        (v.w as u64 * v.pixel.0) as f64 / (v.h as u64 * v.pixel.1) as f64,
        v.fps(),
        n(v.seconds),
        v.light != Light::Standard,
        v.sound.is_some(),
        i.run,
        i.done,
        i.total.map_or("null".into(), |t| t.to_string()),
        i.changed,
        quoted(&i.problem),
        i.options.start,
        n(i.options.duration),
        i.options.only.iter().map(|&(a, b)| format!("[{a:.3},{}]", n(b.is_finite().then_some(b)))).collect::<Vec<_>>().join(","),
        quoted(&saved_name(i)),
        i.result.as_ref().and_then(|p| fs::metadata(p).ok()).map_or(0, |m| m.len()),
        i.both.is_some(),
        !i.live.is_empty(),
        i.state == State::Working && i.stop.load(Ordering::Relaxed),
    )
}

fn saved_name(i: &Item) -> String {
    let name = default_output(Path::new(&i.name), i.options.codec).to_string_lossy().into_owned();
    if i.options.duration.is_some() {
        name.replace("-deflickered.", "-deflickered-part.")
    } else {
        name
    }
}

// ---------- talking to the browser ----------

struct Ask {
    method: String,
    path: String,
    query: HashMap<String, String>,
    heads: HashMap<String, String>,
}

fn plain(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (vec![], 0);
    while i < b.len() {
        let hex =
            (b[i] == b'%').then(|| b.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok())).flatten();
        o.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&o).into_owned()
}

fn hear(from: &mut impl BufRead) -> Option<Ask> {
    let mut from = from.take(32 << 10);
    let mut line = || {
        let mut s = String::new();
        from.read_line(&mut s).ok().filter(|_| s.ends_with('\n'))?;
        Some(s.trim_end().to_string())
    };
    let first = line()?;
    let mut w = first.split(' ');
    let (method, url) = (w.next()?.to_string(), w.next()?.to_string());
    let mut heads = HashMap::new();
    loop {
        let l = line()?;
        if l.is_empty() {
            break;
        }
        let (k, v) = l.split_once(':')?;
        heads.insert(k.to_ascii_lowercase(), v.trim().to_string());
    }
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let query = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (plain(k), plain(v))).collect();
    Some(Ask { method, path: path.to_string(), query, heads })
}

struct Reply {
    code: &'static str,
    kind: &'static str,
    more: String,
    body: Vec<u8>,
}

fn reply(code: &'static str, kind: &'static str, body: impl Into<Vec<u8>>) -> Reply {
    Reply { code, kind, more: String::new(), body: body.into() }
}
fn json(s: String) -> Reply {
    reply("200 OK", "application/json", s)
}
fn wrong(code: &'static str, why: &str) -> Reply {
    reply(code, "application/json", format!("{{\"problem\":{}}}", quoted(why)))
}

fn head(code: &str, kind: &str, more: &str, length: u64) -> String {
    format!(
        "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\nContent-Security-Policy: default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n{more}\r\n"
    )
}

fn answer(all: &Shared, c: TcpStream) -> std::io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut to = c.try_clone()?;
    let mut from = BufReader::with_capacity(1 << 18, c);
    let Some(ask) = hear(&mut from) else { return Ok(()) };
    // other websites open in the same browser must not get in, not even under a name of theirs that leads to this computer
    let ours = ["localhost", "127.0.0.1"].map(|h| format!("{h}:{}", all.port));
    let host = ask.heads.get("host").is_some_and(|h| ours.contains(h));
    let origin = ask.heads.get("origin").is_none_or(|o| o.strip_prefix("http://").is_some_and(|o| ours.iter().any(|h| h == o)));
    let r = if !host || !origin || ask.method != "GET" && !ask.heads.contains_key("x-deflickerfy") {
        wrong("403 Forbidden", "this page is only for this computer")
    } else {
        match (ask.method.as_str(), ask.path.as_str()) {
            ("GET", "/") => reply("200 OK", "text/html; charset=utf-8", PAGE),
            ("GET", "/app.css") => reply("200 OK", "text/css; charset=utf-8", STYLE),
            ("GET", "/app.js") => reply("200 OK", "text/javascript; charset=utf-8", SCRIPT),
            ("GET", "/mark.svg") => reply("200 OK", "image/svg+xml", MARK),
            ("POST", "/api/videos") => take(all, &ask, &mut from),
            (_, p) => match p.strip_prefix("/api/videos/") {
                Some(rest) => {
                    let (id, what) = rest.split_once('/').unwrap_or((rest, ""));
                    match one(all, &ask, id, what) {
                        Out::Say(r) => r,
                        Out::File(path, kind, name) => return send(&mut to, &ask, &path, kind, name),
                    }
                }
                None => wrong("404 Not Found", "there is nothing here"),
            },
        }
    };
    to.write_all(head(r.code, r.kind, &r.more, r.body.len() as u64).as_bytes())?;
    to.write_all(&r.body)
}

/// a new video comes in
fn take(all: &Shared, ask: &Ask, from: &mut impl Read) -> Reply {
    let Some(length) = ask.heads.get("content-length").and_then(|l| l.parse::<u64>().ok()).filter(|&l| l > 0) else {
        return wrong("400 Bad Request", "this file is empty");
    };
    let name = ask.query.get("name").map_or("video", |n| n.rsplit(['/', '\\']).next().unwrap_or(n)).to_string();
    let id = secret();
    let folder = all.folder.join(&id);
    let mut store = || -> std::io::Result<PathBuf> {
        fs::create_dir_all(&folder)?;
        // the ending helps ffmpeg with a few formats; nothing else of the name is used
        let ending: String = Path::new(&name)
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(8)
            .collect();
        let file = folder.join(format!("original.{ending}"));
        let n = std::io::copy(&mut from.take(length), &mut File::create(&file)?)?;
        if n < length {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        Ok(file)
    };
    let r = match store() {
        Ok(f) => add(all, id, name, f),
        Err(e) => Err(format!("{name} could not be copied ({e})")),
    };
    match r {
        Ok(id) => json(describe(&id, &all.items()[&id])),
        Err(e) => {
            let _ = fs::remove_dir_all(&folder);
            wrong("400 Bad Request", &e)
        }
    }
}

enum Out {
    Say(Reply),
    File(PathBuf, &'static str, Option<String>),
}

fn one(all: &Shared, ask: &Ask, id: &str, what: &str) -> Out {
    use Out::*;
    let mut items = all.items();
    let Some(i) = items.get_mut(id) else { return Say(wrong("404 Not Found", "this video is no longer here")) };
    match (ask.method.as_str(), what) {
        ("GET", "") => Say(json(describe(id, i))),
        ("GET", "original") => File(i.file.clone(), kind(&i.file), None),
        ("GET", "live") => {
            let l = i.live.clone();
            drop(items);
            Say(reply("200 OK", "application/octet-stream", l.as_ref().clone()))
        }
        ("GET", "both") if i.both.is_some() => File(i.both.clone().unwrap(), "video/mp4", None),
        ("GET", "result") if i.result.is_some() => {
            let p = i.result.clone().unwrap();
            let k = kind(&p);
            File(p, k, Some(saved_name(i)))
        }
        ("GET", "poster") => {
            let (file, at) = (i.file.clone(), i.video.seconds.map_or(0., |s| (s / 10.).min(1.)));
            drop(items); // ffmpeg takes a moment
            let run = Command::new(&all.ffmpeg)
                .args(["-v", "error", "-nostdin", "-ss", &format!("{at:.3}"), "-i"])
                .arg(file)
                .args(["-map", "0:v:0", "-frames:v", "1", "-vf", "scale=960:960:force_original_aspect_ratio=decrease", "-f", "mjpeg", "-"])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output();
            Say(match run {
                Ok(o) if !o.stdout.is_empty() => reply("200 OK", "image/jpeg", o.stdout),
                _ => wrong("404 Not Found", "there is no picture"),
            })
        }
        ("POST", "clean") => {
            if matches!(i.state, State::Waiting | State::Working) {
                return Say(wrong("409 Conflict", "this video is being worked on already"));
            }
            let o = match wishes(&ask.query) {
                Ok(o) => o,
                Err(e) => return Say(wrong("400 Bad Request", &e)),
            };
            (i.options, i.state, i.done, i.total, i.changed, i.run) = (o, State::Waiting, 0, None, 0, i.run + 1);
            (i.result, i.both, i.live, i.stop) = (None, None, Default::default(), Default::default());
            i.problem.clear();
            let _ = all.jobs.lock().unwrap_or_else(|e| e.into_inner()).send(id.to_string());
            Say(json(describe(id, i)))
        }
        ("POST", "stop") => {
            i.stop.store(true, Ordering::Relaxed);
            if i.state == State::Waiting {
                i.state = State::Idle;
            }
            Say(json(describe(id, i)))
        }
        ("POST", "remove") => {
            i.stop.store(true, Ordering::Relaxed);
            let i = items.remove(id).unwrap();
            // while it is worked on, the worker throws the folder away when it has stopped
            if i.state != State::Working {
                let _ = fs::remove_dir_all(&i.folder);
            }
            Say(json("{}".into()))
        }
        _ => Say(wrong("404 Not Found", "there is nothing here")),
    }
}

fn wishes(q: &HashMap<String, String>) -> Result<Options, String> {
    let number = |k: &str| match q.get(k).filter(|v| !v.is_empty()) {
        Some(v) => v.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.).map(Some).ok_or(format!("{k} should be a number")),
        None => Ok(None),
    };
    Ok(Options {
        codec: q.get("codec").map_or(Ok(Codec::H264), |c| c.parse())?,
        quality: number("quality")?.map(|v| v as u32),
        start: number("start")?.unwrap_or(0.),
        duration: number("duration")?,
        only: q.get("only").filter(|v| !v.is_empty()).map_or(Ok(vec![]), |v| times(v))?,
        protect_motion: q.get("protect").is_some_and(|v| v == "1"),
        ..Default::default()
    })
}

fn kind(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        _ => "application/octet-stream",
    }
}

/// "bytes=0-99", "bytes=100-" or "bytes=-100" of a file that long: first byte and one past the last
fn range(s: &str, length: u64) -> Option<(u64, u64)> {
    let (a, b) = s.strip_prefix("bytes=")?.split_once('-')?;
    let (from, to) = match (a.trim().parse::<u64>().ok(), b.trim().parse::<u64>().ok()) {
        (Some(a), b) => (a, b.map_or(length, |b| b.saturating_add(1).min(length))),
        (None, Some(n)) => (length.saturating_sub(n), length),
        _ => return None,
    };
    (from < to).then_some((from, to))
}

fn send(to: &mut TcpStream, ask: &Ask, path: &Path, kind: &str, name: Option<String>) -> std::io::Result<()> {
    let mut f = File::open(path)?;
    let length = f.metadata()?.len();
    let mut more = String::from("Accept-Ranges: bytes\r\n");
    if let Some(n) = name {
        let safe: String = n
            .bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect();
        more += &format!("Content-Disposition: attachment; filename*=UTF-8''{safe}\r\n");
    }
    let (code, from, end) = match ask.heads.get("range") {
        None => ("200 OK", 0, length),
        Some(r) => match range(r, length) {
            Some((a, b)) => {
                more += &format!("Content-Range: bytes {a}-{}/{length}\r\n", b - 1);
                ("206 Partial Content", a, b)
            }
            None => {
                more += &format!("Content-Range: bytes */{length}\r\n");
                return to.write_all(head("416 Range Not Satisfiable", kind, &more, 0).as_bytes());
            }
        },
    };
    f.seek(SeekFrom::Start(from))?;
    to.write_all(head(code, kind, &more, end - from).as_bytes())?;
    std::io::copy(&mut f.take(end - from), to).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_of_a_file() {
        assert_eq!(range("bytes=0-99", 1000), Some((0, 100)));
        assert_eq!(range("bytes=900-", 1000), Some((900, 1000)));
        assert_eq!(range("bytes=-10", 1000), Some((990, 1000)));
        assert_eq!(range("bytes=0-18446744073709551615", 1000), Some((0, 1000)));
        for s in ["bytes=1000-", "bytes=5-2", "bytes=-", "lines=1-2", ""] {
            assert_eq!(range(s, 1000), None, "{s:?}");
        }
    }

    #[test]
    fn names_in_addresses() {
        assert_eq!(plain("a%20b%C3%A9+%zz%2"), "a bé+%zz%2");
    }

    #[test]
    fn sizes() {
        assert_eq!((fit(1920, 1080, 960), fit(1080, 1920, 960), fit(320, 181, 960)), ((960, 540), (540, 960), (320, 182)));
    }

    #[test]
    fn asking() {
        let a = hear(&mut "GET /a?b=c%20d HTTP/1.1\r\nHost: x:1\r\n\r\n".as_bytes()).unwrap();
        assert_eq!((a.method.as_str(), a.path.as_str(), a.query["b"].as_str(), a.heads["host"].as_str()), ("GET", "/a", "c d", "x:1"));
        assert!(hear(&mut "GET / HTTP/1.1\r\nHost".as_bytes()).is_none());
    }
}
