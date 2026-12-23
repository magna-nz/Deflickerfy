//! Removes LED flicker and rolling bands from video files.  ffmpeg reads and writes the files, [`deflickerfy_engine`] does the work.
mod args;
pub mod command;
pub mod hdr;
mod probe;
mod web;
pub use probe::{clock, probe, Light, Video};

use deflickerfy_engine::{pack, unpack, Long, SIDES};
use std::{
    collections::VecDeque,
    ffi::OsString,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{sync_channel, Receiver},
    thread::JoinHandle,
};

/// How the result is stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Codec {
    #[default]
    H264,
    Hevc,
    ProRes,
}

impl std::str::FromStr for Codec {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "h264" => Ok(Self::H264),
            "hevc" => Ok(Self::Hevc),
            "prores" => Ok(Self::ProRes),
            _ => Err(format!("{s:?} is not a codec this tool writes (h264, hevc or prores)")),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// where the result goes; next to the input when left out
    pub output: Option<PathBuf>,
    /// put the original on the left and the result on the right
    pub compare: bool,
    /// begin this many seconds into the video
    pub start: f64,
    /// stop after this many seconds
    pub duration: Option<f64>,
    pub codec: Codec,
    /// lower is better and larger: 0 to 51
    pub quality: Option<u32>,
    /// correct things that move by themselves no more than still things around them
    pub protect_motion: bool,
    /// replace the output when it exists
    pub overwrite: bool,
    /// the ffmpeg program; looked for when left out
    pub ffmpeg: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub output: PathBuf,
    pub frames: usize,
    /// frames that were corrected
    pub changed: usize,
    /// first frame of every new scene
    pub cuts: Vec<usize>,
}

/// Which ffmpeg to use: the one asked for, the one named in DEFLICKERFY_FFMPEG, or the one on the PATH.
pub fn find_ffmpeg(asked: Option<&Path>) -> Result<PathBuf, String> {
    let named =
        asked.map(Path::to_path_buf).or_else(|| std::env::var_os("DEFLICKERFY_FFMPEG").filter(|v| !v.is_empty()).map(PathBuf::from));
    let path = named.clone().unwrap_or_else(|| "ffmpeg".into());
    match Command::new(&path).arg("-version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
        Ok(s) if s.success() => Ok(path),
        _ if named.is_some() => Err(format!("{} does not work as ffmpeg", path.display())),
        _ => Err("ffmpeg was not found. Install it (macOS: brew install ffmpeg, Windows: winget install ffmpeg, Linux: your package manager), or say where it is with --ffmpeg".into()),
    }
}

/// Where the result goes when nobody says: next to the input, with "-deflickered" added to its name.
pub fn default_output(input: &Path, codec: Codec) -> PathBuf {
    let mov = codec == Codec::ProRes || input.extension().is_some_and(|e| e.eq_ignore_ascii_case("mov"));
    let mut name = input.file_stem().map_or_else(|| OsString::from("video"), OsString::from);
    name.push(if mov { "-deflickered.mov" } else { "-deflickered.mp4" });
    input.with_file_name(name)
}

/// Frames from ffmpeg, read ahead on a thread of their own.
struct Reader {
    run: Child,
    frames: Receiver<Vec<u8>>,
    thread: Option<JoinHandle<()>>,
}

impl Reader {
    fn new(ffmpeg: &Path, input: &Path, v: &Video, o: &Options) -> Result<Self, String> {
        let wide = v.light != Light::Standard;
        let look = format!(
            "fps={}/{},scale=in_color_matrix={}:out_range=full:flags=bicubic+accurate_rnd+full_chroma_int",
            v.rate.0, v.rate.1, v.matrix
        );
        let mut c = Command::new(ffmpeg);
        c.args(["-v", "error", "-nostdin"]).args(part(o)).arg("-i").arg(input);
        c.args(["-map", "0:v:0", "-vf", &look, "-pix_fmt", if wide { "rgb48le" } else { "rgb24" }, "-f", "rawvideo", "-"]);
        let mut run = c
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("ffmpeg could not be started ({e})"))?;
        let mut from = run.stdout.take().unwrap();
        let (to, frames) = sync_channel(4);
        let (one, standard) = (v.w * v.h * if wide { 6 } else { 3 }, wide.then(|| hdr::ToStandard::new(v.light)));
        let thread = std::thread::spawn(move || {
            let mut b = vec![0; one];
            while from.read_exact(&mut b).is_ok() {
                let f = standard.as_ref().map_or_else(|| b.clone(), |s| s.frame(&b));
                if to.send(f).is_err() {
                    break;
                }
            }
        });
        Ok(Self { run, frames, thread: Some(thread) })
    }
    fn next(&mut self) -> Option<Vec<u8>> {
        self.frames.recv().ok()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.run.kill();
        let _ = self.run.wait();
        // the thread stops at the end of the pipe, or when nobody takes its frames any more
        while self.frames.recv().is_ok() {}
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// ffmpeg's words for the part of the video that is wanted
fn part(o: &Options) -> Vec<String> {
    let mut v = vec![];
    if o.start > 0. {
        v.extend(["-ss".to_string(), format!("{:.6}", o.start)]);
    }
    if let Some(d) = o.duration {
        v.extend(["-t".to_string(), format!("{d:.6}")]);
    }
    v
}

struct Writer {
    run: Child,
    words: Option<JoinHandle<String>>,
}

impl Writer {
    /// small: a size for the result, when it is only made to be looked at
    fn new(ffmpeg: &Path, input: &Path, to: &Path, v: &Video, o: &Options, small: Option<(usize, usize)>) -> Result<Self, String> {
        let matrix = if v.matrix == "bt601" { "bt601" } else { "bt709" };
        let tag = if matrix == "bt601" { "smpte170m" } else { "bt709" };
        let w = if o.compare { 2 * v.w } else { v.w };
        let ten = o.codec == Codec::ProRes;
        // most players want an even width and height
        let look = format!(
            "crop=trunc(iw/2)*2:trunc(ih/2)*2:0:0,scale={}out_color_matrix={matrix}:out_range=tv:flags=accurate_rnd+full_chroma_int,format={},setsar={}/{},setparams=range=tv:colorspace={tag}:color_primaries={tag}:color_trc={tag}",
            small.map_or(String::new(), |(w, h)| format!("{w}:{h}:")),
            if ten { "yuv422p10le" } else { "yuv420p" },
            v.pixel.0,
            v.pixel.1
        );
        let mut c = Command::new(ffmpeg);
        c.args(["-v", "error", "-nostdin", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{w}x{}", v.h)]);
        c.args(["-r", &format!("{}/{}", v.rate.0, v.rate.1), "-i", "-"]).args(part(o)).arg("-i").arg(input);
        c.args(["-map", "0:v:0", "-map", "1:a?", "-map_metadata", "1", "-vf", &look]);
        let quality = o.quality.unwrap_or(16).to_string();
        match o.codec {
            // many key frames, so that jumping about is quick
            Codec::H264 if small.is_some() => c.args(["-c:v", "libx264", "-preset", "veryfast", "-g", "15", "-crf", &quality]),
            Codec::H264 => c.args(["-c:v", "libx264", "-preset", "medium", "-crf", &quality]),
            Codec::Hevc => {
                c.args(["-c:v", "libx265", "-preset", "medium", "-x265-params", "log-level=error", "-tag:v", "hvc1", "-crf", &quality])
            }
            Codec::ProRes => c.args(["-c:v", "prores_ks", "-profile:v", "3", "-vendor", "apl0"]),
        };
        // sound is copied as it is whenever the file can hold it
        let keeps = matches!(v.sound.as_deref(), Some("aac" | "mp3" | "ac3" | "eac3" | "alac"));
        c.args(if keeps { ["-c:a", "copy"] } else { ["-c:a", "aac"] });
        if !keeps {
            c.args(["-b:a", "256k"]);
        }
        c.args(["-movflags", "+faststart"]).arg(to);
        let mut run = c
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg could not be started ({e})"))?;
        let mut err = run.stderr.take().unwrap();
        let words = std::thread::spawn(move || {
            let mut b = vec![];
            let _ = err.read_to_end(&mut b);
            String::from_utf8_lossy(&b).trim().to_string()
        });
        Ok(Self { run, words: Some(words) })
    }
    fn write(&mut self, frame: &[u8]) -> bool {
        self.run.stdin.as_mut().is_some_and(|i| i.write_all(frame).is_ok())
    }
    fn finish(mut self) -> Result<(), String> {
        drop(self.run.stdin.take());
        let ok = self.run.wait().is_ok_and(|s| s.success());
        let words = self.words.take().and_then(|w| w.join().ok()).unwrap_or_default();
        if ok {
            Ok(())
        } else {
            Err(format!("ffmpeg could not write the result: {words}"))
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Windows does not delete a file that ffmpeg still has open.  After `finish` this does nothing.
        let _ = self.run.kill();
        let _ = self.run.wait();
    }
}

/// original on the left, result on the right, a thin line between them if wanted
fn beside(a: &[u8], b: &[u8], w: usize, line: bool) -> Vec<u8> {
    let row = 3 * w;
    let line = if line { 6 } else { 0 };
    let mut o = Vec::with_capacity(a.len() * 2);
    for (a, b) in a.chunks_exact(row).zip(b.chunks_exact(row)) {
        o.extend_from_slice(&a[..row - line]);
        o.extend_from_slice(&[255; 6][..line]);
        o.extend_from_slice(b);
    }
    o
}

/// Deletes the unfinished result unless told that all went well.
struct Unfinished(Option<PathBuf>);
impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            // on Windows a virus scanner may hold the file for a moment
            for _ in 0..40 {
                if std::fs::remove_file(p).is_ok() || !p.exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

/// Corrects a video file.  `progress` hears how many frames are done and how many there are, as far as is known.
pub fn clean(input: &Path, o: &Options, mut progress: impl FnMut(usize, Option<usize>)) -> Result<Done, String> {
    clean_until(input, o, |n, total| {
        progress(n, total);
        true
    })
}

/// The same, but stops with an error as soon as `progress` says false.
pub fn clean_until(input: &Path, o: &Options, mut progress: impl FnMut(usize, Option<usize>) -> bool) -> Result<Done, String> {
    clean_seen(input, o, |s| progress(s.done, s.total))
}

/// One frame is finished: how many are, how many there will be, and the frame before and after, three bytes a pixel.
struct Step<'a> {
    done: usize,
    total: Option<usize>,
    was: &'a [u8],
    is: &'a [u8],
}

fn clean_seen(input: &Path, o: &Options, mut progress: impl FnMut(Step) -> bool) -> Result<Done, String> {
    if !(o.start >= 0. && o.start.is_finite()) || o.duration.is_some_and(|d| !(d > 0. && d.is_finite())) {
        return Err("the start must be 0 or later, and the duration more than 0".into());
    }
    if o.quality.is_some_and(|q| q > 51) {
        return Err("quality goes from 0 (best) to 51 (smallest file)".into());
    }
    let ffmpeg = find_ffmpeg(o.ffmpeg.as_deref())?;
    let v = probe(&ffmpeg, input)?;
    if !SIDES.contains(&v.w) || !SIDES.contains(&v.h) {
        return Err(format!("this video is {}x{}; each side must be {} to {} pixels", v.w, v.h, SIDES.start(), SIDES.end()));
    }
    let output = o.output.clone().unwrap_or_else(|| default_output(input, o.codec));
    let same = |a: &Path, b: &Path| matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b);
    if same(input, &output) {
        return Err("the result cannot replace the video it is made from; choose another name".into());
    }
    if output.exists() && !o.overwrite {
        return Err(format!("{} already exists; choose another name, or replace it with --overwrite", output.display()));
    }
    let ending = output.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    if !matches!(ending.as_str(), "mp4" | "mov" | "m4v" | "mkv") {
        return Err(format!("{} should end in .mp4, .mov, .m4v or .mkv", output.display()));
    }
    if o.codec == Codec::ProRes && !matches!(ending.as_str(), "mov" | "mkv") {
        return Err("ProRes video goes in a .mov file".into());
    }
    let partial = output.with_extension(format!("partial.{ending}"));
    let left = v.seconds.map(|s| (s - o.start).max(0.)).map(|s| o.duration.map_or(s, |d| d.min(s))).or(o.duration);
    let total = left.map(|s| (s * v.fps()).round() as usize);
    let mut unfinished = Unfinished(Some(partial.clone()));

    // the file is read twice: once ahead, to learn how the light behaves, and once behind, to correct the frames
    let mut ahead = Reader::new(&ffmpeg, input, &v, o)?;
    let mut behind = Reader::new(&ffmpeg, input, &v, o)?;
    let mut writer = Writer::new(&ffmpeg, input, &partial, &v, o, None)?;
    let (frames, changed, cuts) = pollster::block_on(async {
        let mut l = Long::new(v.w, v.h).await?;
        l.protect = o.protect_motion;
        let (mut seen, mut done, mut changed, mut ended) = (0, 0, 0, false);
        let mut held: VecDeque<Vec<u8>> = VecDeque::new(); // frames from `first` on
        let mut first = 0;
        while !ended {
            match ahead.next() {
                Some(f) => {
                    l.look(&pack(&f)).await;
                    seen += 1;
                }
                None => {
                    l.end().await;
                    ended = true;
                }
            }
            loop {
                while done < l.ready().min(seen) {
                    let mut short = false;
                    let made = l
                        .make(done, |i| {
                            while first + held.len() <= i {
                                let Some(f) = behind.next() else {
                                    short = true;
                                    break;
                                };
                                held.push_back(f);
                            }
                            held.get(i - first).or(held.back()).map(|f| pack(f)).unwrap_or_default()
                        })
                        .await;
                    if short {
                        return Err("the video could not be read a second time".to_string());
                    }
                    let mut f = Vec::with_capacity(3 * made.len());
                    unpack(&made, &mut f);
                    let was = &held[done - first];
                    changed += (f != *was) as usize;
                    let both = o.compare.then(|| beside(was, &f, v.w, true));
                    if !writer.write(both.as_ref().unwrap_or(&f)) {
                        return Ok((done, changed, vec![])); // ffmpeg says why when it is asked to finish
                    }
                    done += 1;
                    if !progress(Step { done, total: total.map(|t| t.max(done)), was, is: &f }) {
                        return Err("stopped".into());
                    }
                    while first + 9 < done {
                        held.pop_front();
                        first += 1;
                    }
                }
                if !l.step().await {
                    break;
                }
            }
        }
        Ok((done, changed, l.cuts().to_vec()))
    })?;
    writer.finish()?;
    if frames == 0 {
        return Err("there are no frames in that part of the video".into());
    }
    std::fs::rename(&partial, &output).map_err(|e| format!("{} could not be written ({e})", output.display()))?;
    unfinished.0 = None;
    Ok(Done { output, frames, changed, cuts })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(default_output(Path::new("a/clip.mp4"), Codec::H264), Path::new("a/clip-deflickered.mp4"));
        assert_eq!(default_output(Path::new("clip.MOV"), Codec::H264), Path::new("clip-deflickered.mov"));
        assert_eq!(default_output(Path::new("clip.webm"), Codec::ProRes), Path::new("clip-deflickered.mov"));
    }

    #[test]
    fn side_by_side() {
        let (a, b) = (vec![1; 4 * 2 * 3], vec![2; 4 * 2 * 3]);
        let o = beside(&a, &b, 4, true);
        assert_eq!(o.len(), 48);
        assert_eq!(o[..24], [vec![1; 6], vec![255; 6], vec![2; 12]].concat());
    }

    #[test]
    fn parts() {
        assert!(part(&Options::default()).is_empty());
        assert_eq!(part(&Options { start: 1.5, duration: Some(2.), ..Default::default() }), ["-ss", "1.500000", "-t", "2.000000"]);
    }
}
