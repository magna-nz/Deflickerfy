//! What kind of video is it?  Asked of ffmpeg itself, so that ffprobe is not needed.
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
};

/// How brightness is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    Standard,
    /// the kind iPhones record
    Hlg,
    Pq,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    pub w: usize,
    pub h: usize,
    /// frames per second, as a fraction
    pub rate: (u64, u64),
    /// shape of one pixel, as a fraction
    pub pixel: (u64, u64),
    pub seconds: Option<f64>,
    /// ffmpeg's name for the way colours are stored
    pub matrix: String,
    pub light: Light,
    /// name of the sound format, when there is sound
    pub sound: Option<String>,
}

impl Video {
    pub fn fps(&self) -> f64 {
        self.rate.0 as f64 / self.rate.1 as f64
    }
}

pub fn probe(ffmpeg: &Path, input: &Path) -> Result<Video, String> {
    if !input.is_file() {
        return Err(format!("there is no file called {}", input.display()));
    }
    let mut run = Command::new(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(input)
        .args(["-map", "0:v:0", "-frames:v", "1", "-pix_fmt", "yuv444p", "-f", "yuv4mpegpipe", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ffmpeg could not be started ({e})"))?;
    let mut err = run.stderr.take().unwrap();
    let words = std::thread::spawn(move || {
        let mut v = vec![];
        let _ = err.read_to_end(&mut v);
        String::from_utf8_lossy(&v).into_owned()
    });
    let mut picture = vec![];
    let _ = run.stdout.take().unwrap().read_to_end(&mut picture);
    let _ = run.wait();
    let words = words.join().unwrap_or_default();
    let head = picture.split(|&b| b == b'\n').next().unwrap_or_default();
    understand(&String::from_utf8_lossy(head), &words).ok_or_else(|| format!("no video could be read from {}", input.display()))
}

fn fraction(s: &str) -> Option<(u64, u64)> {
    let (a, b) = s.split_once(':')?;
    let f = (a.parse().ok()?, b.parse().ok()?);
    (f.0 > 0 && f.1 > 0).then_some(f)
}

/// head: first line of the picture, such as "YUV4MPEG2 W1280 H720 F30:1 Ip A1:1 C444".  words: what ffmpeg said about the file
fn understand(head: &str, words: &str) -> Option<Video> {
    let part = |c: char| head.split(' ').skip(1).find_map(|p| p.strip_prefix(c));
    let (w, h): (usize, usize) = (part('W')?.parse().ok()?, part('H')?.parse().ok()?);
    let about = words.split("Output #").next()?;
    let line = about.lines().find(|l| l.contains("Stream #") && l.contains("Video:"))?;
    let mut rate = fraction(part('F')?)?;
    // files with uneven frame times can claim a thousand frames a second; the average is right then
    if let Some(fps) = line.split(", ").find_map(|p| p.trim().strip_suffix(" fps")?.parse::<f64>().ok()) {
        let told = rate.0 as f64 / rate.1 as f64;
        if fps > 0. && !(0.67..1.5).contains(&(told / fps)) {
            rate = ((fps * 1000.).round() as u64, 1000);
        }
    }
    let matrix = if line.contains("bt2020") {
        "bt2020"
    } else if line.contains("bt709") {
        "bt709"
    } else if ["smpte170m", "bt470bg", "bt601", "smpte240m"].iter().any(|n| line.contains(n)) || h.min(w) < 720 {
        "bt601"
    } else {
        "bt709"
    };
    let light = if line.contains("arib-std-b67") {
        Light::Hlg
    } else if line.contains("smpte2084") {
        Light::Pq
    } else {
        Light::Standard
    };
    let seconds = about.split("Duration: ").nth(1).and_then(|s| clock(s.split(',').next()?));
    let sound = about
        .lines()
        .find(|l| l.contains("Stream #") && l.contains("Audio:"))
        .and_then(|l| Some(l.split("Audio: ").nth(1)?.split([' ', ',']).next()?.to_string()));
    let pixel = part('A').and_then(fraction).unwrap_or((1, 1));
    Some(Video { w, h, rate, pixel, seconds, matrix: matrix.into(), light, sound })
}

/// "12.5", "1:30" or "01:02:03.5" in seconds
pub fn clock(s: &str) -> Option<f64> {
    let v = s.trim().split(':').map(|p| p.parse::<f64>().ok().filter(|v| *v >= 0. && v.is_finite())).collect::<Option<Vec<_>>>()?;
    (1..=3).contains(&v.len()).then(|| v.iter().fold(0., |a, b| a * 60. + b))
}

/// "0:05-0:12, 1:30-1:45" in seconds.  Square brackets around it are fine; "1:30-" goes on to the end, which is infinity here.
pub fn times(s: &str) -> Result<Vec<(f64, f64)>, String> {
    let one = |p: &str| {
        let (a, b) = p.split_once('-')?;
        let (a, b) = (clock(a)?, if b.trim().is_empty() { f64::INFINITY } else { clock(b)? });
        (a < b).then_some((a, b))
    };
    let s = s.trim();
    let s = s.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(s);
    s.split(',')
        .map(|p| p.trim().trim_matches(['"', '\'']))
        .map(|p| one(p).ok_or(format!("{p:?} is not a part of a video: write from-to, for example 0:05-0:12")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "YUV4MPEG2 W1080 H1920 F30000:1001 Ip A1:1 C444 XYSCSS=444";

    #[test]
    fn iphone_hdr() {
        let words = "  Duration: 00:01:02.50, start: 0.000000, bitrate: 8000 kb/s\n  Stream #0:0[0x1](und): Video: hevc (Main 10) (hvc1 / 0x31637668), yuv420p10le(tv, bt2020nc/bt2020/arib-std-b67), 1920x1080, 7000 kb/s, 29.97 fps, 29.97 tbr, 600 tbn (default)\n  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 44100 Hz, mono\nOutput #0, yuv4mpegpipe\n  Stream #0:0: Video: wrapped_avframe, yuv444p";
        let v = understand(HEAD, words).unwrap();
        assert_eq!((v.w, v.h, v.rate, v.light, v.matrix.as_str()), (1080, 1920, (30000, 1001), Light::Hlg, "bt2020"));
        assert_eq!((v.seconds, v.sound.as_deref()), (Some(62.5), Some("aac")));
    }

    #[test]
    fn uneven_frame_times_use_the_average() {
        let v = understand(
            "YUV4MPEG2 W768 H1024 F1000:1 Ip A0:0",
            "Duration: N/A\n Stream #0:0: Video: vp9, yuv420p(tv), 768x1024, 29.97 fps, 1k tbr",
        )
        .unwrap();
        assert_eq!((v.rate, v.pixel, v.seconds, v.sound), ((29970, 1000), (1, 1), None, None));
        assert_eq!(v.matrix, "bt709");
    }

    #[test]
    fn small_untagged_video_is_bt601() {
        let v = understand("YUV4MPEG2 W640 H360 F25:1 Ip A1:1", "Stream #0:0: Video: h264, yuv420p, 640x360, 25 fps").unwrap();
        assert_eq!(v.matrix, "bt601");
    }

    #[test]
    fn not_a_video() {
        assert!(understand("", "song.mp3: Audio only").is_none());
    }

    #[test]
    fn a_time() {
        assert_eq!((clock("12.5"), clock("1:30"), clock("01:02:03.5")), (Some(12.5), Some(90.), Some(3723.5)));
        assert_eq!((clock("soon"), clock("-3"), clock("1:2:3:4"), clock("")), (None, None, None, None));
    }

    #[test]
    fn parts_of_a_video() {
        let to_the_end = f64::INFINITY;
        assert_eq!(times("0:05-0:12,1:30-1:45"), Ok(vec![(5., 12.), (90., 105.)]));
        assert_eq!(times("[0:05-0:12, 90-]"), Ok(vec![(5., 12.), (90., to_the_end)]));
        assert_eq!(times("[\"0-2.5\", '01:00:00-01:00:01']"), Ok(vec![(0., 2.5), (3600., 3601.)]));
        for s in ["", "[]", "5", "5-5", "12-5", "-5", "a-b", "1-2,", "1-2-3", "[1-2"] {
            assert!(times(s).is_err(), "{s:?}");
        }
        assert!(times("1-2, 9-8").unwrap_err().contains("\"9-8\""));
    }
}
