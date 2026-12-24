//! The command on real files.  Needs ffmpeg and a graphics chip.
use deflickerfy::{clean_until, find_ffmpeg, probe, Light, Options};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

const W: usize = 320;
const H: usize = 180;
const N: usize = 24;

/// a folder that goes away again
struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("deflickerfy-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn names(&self) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// blocks of grey under rolling bands
fn banded() -> Vec<u8> {
    let mut o = vec![];
    for f in 0..N {
        for y in 0..H {
            for x in 0..W {
                let block = ((x / 20) * 7919 + (y / 15) * 104729) % 97;
                let wave = 1. + 0.3 * (std::f64::consts::TAU * (0.37 * f as f64 + 2.2 * y as f64 / H as f64)).sin();
                o.extend([((70. + block as f64) * wave) as u8; 3]);
            }
        }
    }
    o
}

/// a test video with sound; more: extra words for ffmpeg
fn film(to: &Path, more: &[&str]) {
    shoot(to, &banded(), more)
}

fn shoot(to: &Path, picture: &[u8], more: &[&str]) {
    let mut run = Command::new(find_ffmpeg(None).unwrap())
        .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "320x180", "-r", "25", "-i", "-"])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=0.96", "-map", "0:v", "-map", "1:a", "-c:a", "aac", "-pix_fmt", "yuv420p"])
        .args(more)
        .arg(to)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    run.stdin.take().unwrap().write_all(picture).unwrap();
    assert!(run.wait().unwrap().success());
}

fn frames(of: &Path) -> Vec<Vec<u8>> {
    let v = probe(&find_ffmpeg(None).unwrap(), of).unwrap();
    let o = Command::new(find_ffmpeg(None).unwrap())
        .args(["-v", "error", "-i"])
        .arg(of)
        .args(["-map", "0:v", "-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .unwrap();
    assert!(o.status.success());
    o.stdout.chunks_exact(v.w * v.h).map(|f| f.to_vec()).collect()
}

/// how much the brightness of a row changes from frame to frame, in percent
fn unsteady(v: &[Vec<u8>], w: usize) -> f64 {
    let rows: Vec<Vec<f64>> =
        v.iter().map(|f| f.chunks_exact(w).map(|r| r.iter().map(|&p| p as f64).sum::<f64>() / w as f64).collect()).collect();
    let mut s = 0.;
    for p in rows.windows(2) {
        s += p[0].iter().zip(&p[1]).map(|(a, b)| (a - b).abs() / a.max(1.)).sum::<f64>() / p[0].len() as f64;
    }
    100. * s / (rows.len() - 1) as f64
}

fn run(words: &[&dyn AsRef<std::ffi::OsStr>]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_deflickerfy"));
    for w in words {
        c.arg(w.as_ref());
    }
    c.output().unwrap()
}

#[track_caller]
fn fine(o: Output) -> String {
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn corrects_a_file_and_keeps_its_sound() {
    let d = Folder::new("plain");
    film(&d.at("clip.mp4"), &[]);
    let said = fine(run(&[&d.at("clip.mp4")]));
    assert!(said.contains("24 of 24 frames corrected"), "{said}");
    assert_eq!(d.names(), ["clip-deflickered.mp4", "clip.mp4"]);
    let (a, b) = (frames(&d.at("clip.mp4")), frames(&d.at("clip-deflickered.mp4")));
    let (was, is) = (unsteady(&a, W), unsteady(&b, W));
    println!("{was:.1} before, {is:.2} after");
    assert!(b.len() == N && is < was / 5., "{was:.1} before, {is:.2} after");
    let v = probe(&find_ffmpeg(None).unwrap(), &d.at("clip-deflickered.mp4")).unwrap();
    assert_eq!((v.w, v.h, v.rate, v.sound.as_deref()), (W, H, (25, 1), Some("aac")));
}

#[test]
fn stopping_halfway_leaves_nothing_behind() {
    let d = Folder::new("halfway");
    film(&d.at("clip.mp4"), &[]);
    for n in 1..=4 {
        let e = clean_until(&d.at("clip.mp4"), &Options::default(), |done, _| done < 5 * n).err();
        assert_eq!((e.as_deref(), d.names()), (Some("stopped"), vec!["clip.mp4".to_string()]));
    }
}

#[test]
fn compares_side_by_side_and_does_a_part() {
    let d = Folder::new("compare");
    film(&d.at("clip.mp4"), &[]);
    fine(run(&[&d.at("clip.mp4"), &"-o", &d.at("both.mov"), &"--compare", &"--start", &"0.2", &"--duration=0.4", &"--codec", &"prores"]));
    let v = probe(&find_ffmpeg(None).unwrap(), &d.at("both.mov")).unwrap();
    assert_eq!((v.w, v.h, frames(&d.at("both.mov")).len()), (2 * W, H, 10));
}

/// the largest difference between two frames at the same place, as the mean over the picture
fn apart(a: &[Vec<u8>], b: &[Vec<u8>]) -> f64 {
    assert_eq!(a.len(), b.len());
    let one = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64;
    a.iter().zip(b).map(|(a, b)| one(a, b)).fold(0., f64::max)
}

#[test]
fn a_strobe_outside_the_chosen_part_stays_and_does_no_harm() {
    let d = Folder::new("strobe");
    // bands all the way through; before frame 24 and from frame 48 on, a strobe that belongs there
    let one = 3 * W * H;
    let mut picture = banded().repeat(3);
    for (i, f) in picture.chunks_exact_mut(one).enumerate() {
        if !(24..48).contains(&i) && i % 4 < 2 {
            f.iter_mut().for_each(|p| *p /= 4);
        }
    }
    shoot(&d.at("clip.mp4"), &picture, &["-crf", "12"]);
    let said = fine(run(&[&d.at("clip.mp4"), &"--only", &"[0.96-1.92]", &"--quality", &"12"]));
    assert!(said.contains("24 of 72 frames corrected"), "{said}");
    let (was, is) = (frames(&d.at("clip.mp4")), frames(&d.at("clip-deflickered.mp4")));
    let kept = apart(&was[..24], &is[..24]).max(apart(&was[48..], &is[48..]));
    assert!(kept < 2., "the strobe changed by {kept:.2}");
    let (a, b) = (unsteady(&was[24..48], W), unsteady(&is[24..48], W));
    assert!(b < a / 5., "{a:.1} before, {b:.2} after");
    // the same as when the strobe is not there at all
    fine(run(&[&d.at("clip.mp4"), &"-o", &d.at("alone.mp4"), &"--start", &"0.96", &"--duration", &"0.96", &"--quality", &"12"]));
    let same = apart(&is[24..48], &frames(&d.at("alone.mp4")));
    println!("strobe changed by {kept:.2}; {a:.1} before, {b:.2} after; {same:.2} from the part alone");
    assert!(same < 2., "{same:.2} from the part alone");
}

#[test]
fn times_are_those_of_the_whole_video() {
    let d = Folder::new("times");
    film(&d.at("clip.mp4"), &[]);
    // frames 5 to 20 are asked for; of these, 10 to 15 and from 16 on are to be corrected
    let said =
        fine(run(&[&d.at("clip.mp4"), &"--json", &"--start=0.2", &"--duration=0.6", &"--only=0.64-", &"--only=0.4-0.6", &"--compare"]));
    assert!(said.contains("\"frames\":15,\"changed\":9"), "{said}");
}

#[test]
fn protecting_moving_things_still_removes_the_bands() {
    let d = Folder::new("protect");
    film(&d.at("clip.mp4"), &[]);
    fine(run(&[&d.at("clip.mp4"), &"--protect-motion"]));
    let (was, is) = (unsteady(&frames(&d.at("clip.mp4")), W), unsteady(&frames(&d.at("clip-deflickered.mp4")), W));
    assert!(is < was / 5., "{was:.1} before, {is:.2} after");
}

#[test]
fn a_turned_phone_video_stays_upright() {
    let d = Folder::new("turned");
    film(&d.at("flat.mp4"), &[]);
    let turned = Command::new(find_ffmpeg(None).unwrap())
        .args(["-v", "error", "-display_rotation", "90", "-i"])
        .arg(d.at("flat.mp4"))
        .args(["-c", "copy"])
        .arg(d.at("clip.mov"))
        .status()
        .unwrap();
    assert!(turned.success());
    fine(run(&[&d.at("clip.mov")]));
    let v = probe(&find_ffmpeg(None).unwrap(), &d.at("clip-deflickered.mov")).unwrap();
    assert_eq!((v.w, v.h), (H, W));
}

#[test]
fn hdr_video_becomes_ordinary_video() {
    let d = Folder::new("hdr");
    film(
        &d.at("clip.mov"),
        &[
            "-c:v",
            "libx265",
            "-x265-params",
            "log-level=error",
            "-vf",
            "setparams=colorspace=bt2020nc:color_primaries=bt2020:color_trc=arib-std-b67,format=yuv420p10le",
            "-pix_fmt",
            "yuv420p10le",
        ],
    );
    let ffmpeg = find_ffmpeg(None).unwrap();
    assert_eq!(probe(&ffmpeg, &d.at("clip.mov")).unwrap().light, Light::Hlg);
    fine(run(&[&d.at("clip.mov")]));
    let v = probe(&ffmpeg, &d.at("clip-deflickered.mov")).unwrap();
    assert_eq!((v.light, v.matrix.as_str()), (Light::Standard, "bt709"));
}

#[test]
fn never_overwrites_without_being_told() {
    let d = Folder::new("keep");
    film(&d.at("clip.mp4"), &[]);
    std::fs::write(d.at("out.mp4"), "mine").unwrap();
    let o = run(&[&d.at("clip.mp4"), &"-o", &d.at("out.mp4")]);
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("already exists"));
    assert_eq!(std::fs::read(d.at("out.mp4")).unwrap(), b"mine");
    let o = run(&[&d.at("clip.mp4"), &"-o", &d.at("clip.mp4"), &"--overwrite"]);
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("cannot replace"));
    fine(run(&[&d.at("clip.mp4"), &"-o", &d.at("out.mp4"), &"--overwrite"]));
    assert_eq!(frames(&d.at("out.mp4")).len(), N);
}

#[test]
fn says_what_is_wrong_and_leaves_nothing_behind() {
    let d = Folder::new("wrong");
    std::fs::write(d.at("notes.mp4"), "not a video").unwrap();
    film(&d.at("clip.mp4"), &[]);
    for (words, told) in [
        (vec![d.at("missing.mp4").into_os_string()], "no file called"),
        (vec![d.at("notes.mp4").into_os_string()], "no video could be read"),
        (vec![d.at("clip.mp4").into_os_string(), "--start".into(), "60".into()], "no frames"),
        (vec![d.at("clip.mp4").into_os_string(), "--only".into(), "1:00-1:10".into()], "none of the times"),
        (vec![d.at("clip.mp4").into_os_string(), "--only".into(), "0.2-0.3".into()], "at least 4 frames"),
        (vec![d.at("clip.mp4").into_os_string(), "--start=0.5".into(), "--only=0-0.4".into()], "none of the times"),
        (vec![d.at("clip.mp4").into_os_string(), "-o".into(), d.at("clip.gif").into_os_string()], "should end in"),
        (vec![d.at("clip.mp4").into_os_string(), "--ffmpeg".into(), d.at("nothing").into_os_string()], "does not work as ffmpeg"),
    ] {
        let o = Command::new(env!("CARGO_BIN_EXE_deflickerfy")).args(&words).output().unwrap();
        let said = String::from_utf8_lossy(&o.stderr).into_owned();
        assert!(o.status.code() == Some(1) && said.contains(told), "{words:?}: {said}");
    }
    assert_eq!(d.names(), ["clip.mp4", "notes.mp4"]);
}

#[test]
fn json_for_other_programs() {
    let d = Folder::new("json");
    film(&d.at("clip.mp4"), &[]);
    let said = fine(run(&[&d.at("clip.mp4"), &"--json"]));
    let last = said.lines().last().unwrap();
    assert!(said.contains("{\"event\":\"progress\",\"frame\":24,\"frames\":24}"), "{said}");
    assert!(last.starts_with("{\"event\":\"done\"") && last.contains("\"frames\":24,\"changed\":24,\"cuts\":[]"), "{last}");
}
