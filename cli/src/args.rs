//! What the command line says.
use crate::{clock, times, Options};
use std::{ffi::OsString, path::PathBuf};

pub const HELP: &str = "\
Removes LED flicker and rolling bands from video.

Usage: deflickerfy <video>... [options]
       deflickerfy web [video]...     the same in your browser, on this computer

The result goes next to the original, with \"-deflickered\" added to its name.

Options:
  -o, --output <file>      where the result goes (one video only)
      --compare            original on the left, result on the right
      --start <time>       begin here: seconds, or minutes:seconds
      --duration <time>    do only this much
      --only <times>       correct only these parts and leave the rest as it is,
                           for flicker that belongs there: 0:05-0:12,1:30-1:45
      --codec <name>       h264 (default), hevc or prores
      --quality <0-51>     lower is better and larger (default 16)
      --protect-motion     spare things that move by themselves: less smearing,
                           but some shade may stay on them
      --overwrite          replace the result when it exists
      --ffmpeg <file>      the ffmpeg program to use
      --json               report progress as lines of JSON
  -q, --quiet              say nothing unless something goes wrong
  -h, --help               show this
  -V, --version            show the version

For deflickerfy web:
      --port <number>      where the page is (default 4680, or any that is free)
      --no-open            do not open the browser
";

/// the page in the browser
#[derive(Debug, Default, PartialEq)]
pub struct Web {
    pub port: Option<u16>,
    pub quiet: bool,
}

#[derive(Debug, Default)]
pub struct Args {
    pub inputs: Vec<PathBuf>,
    pub options: Options,
    pub json: bool,
    pub quiet: bool,
    pub help: bool,
    pub version: bool,
    /// set when the page is wanted
    pub web: Option<Web>,
}

pub fn read(words: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
    let (mut a, mut words, mut plain) = (Args::default(), words.into_iter().peekable(), false);
    if words.next_if(|w| w == "web").is_some() {
        a.web = Some(Web::default());
    }
    while let Some(word) = words.next() {
        let text = word.to_string_lossy().into_owned();
        if plain || !text.starts_with('-') || text == "-" {
            a.inputs.push(word.into());
            continue;
        }
        let (name, joined) = match text.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(OsString::from(v))),
            _ => (text, None),
        };
        let mut value = || joined.clone().or_else(|| words.next()).ok_or(format!("{name} needs a value"));
        let time = |v: OsString| {
            clock(&v.to_string_lossy()).ok_or(format!("{} is not a time: use seconds, or minutes:seconds", v.to_string_lossy()))
        };
        match name.as_str() {
            "--" => plain = true,
            "-o" | "--output" => a.options.output = Some(value()?.into()),
            "--start" => a.options.start = time(value()?)?,
            "--duration" => a.options.duration = Some(time(value()?)?),
            "--only" => a.options.only.extend(times(&value()?.to_string_lossy())?),
            "--codec" => a.options.codec = value()?.to_string_lossy().parse()?,
            "--quality" => {
                let v = value()?;
                a.options.quality =
                    Some(v.to_string_lossy().parse().map_err(|_| format!("{} is not a whole number", v.to_string_lossy()))?);
            }
            "--ffmpeg" => a.options.ffmpeg = Some(value()?.into()),
            "--port" if a.web.is_some() => {
                let v = value()?;
                let v = v.to_string_lossy();
                a.web.as_mut().unwrap().port = Some(v.parse().map_err(|_| format!("{v} is not a port: use 1 to 65535"))?);
            }
            "--no-open" if a.web.is_some() => a.web.as_mut().unwrap().quiet = true,
            "--compare" => a.options.compare = true,
            "--protect-motion" => a.options.protect_motion = true,
            "--overwrite" => a.options.overwrite = true,
            "--json" => a.json = true,
            "-q" | "--quiet" => a.quiet = true,
            "-h" | "--help" => a.help = true,
            "-V" | "--version" => a.version = true,
            _ => return Err(format!("there is no option {name}; see deflickerfy --help")),
        }
    }
    if a.help || a.version {
        return Ok(a);
    }
    if a.web.is_some() {
        // everything else is chosen on the page
        let only = Options { ffmpeg: a.options.ffmpeg.clone(), ..Default::default() };
        if a.json || a.quiet || a.options != only {
            return Err("deflickerfy web takes videos, --port, --no-open and --ffmpeg; the rest is chosen on the page".into());
        }
        return Ok(a);
    }
    if a.inputs.is_empty() {
        return Err("which video? For example: deflickerfy clip.mp4".into());
    }
    if a.inputs.len() > 1 && a.options.output.is_some() {
        return Err("--output works with one video at a time".into());
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Codec;

    fn go(s: &str) -> Result<Args, String> {
        read(s.split_whitespace().map(OsString::from))
    }

    #[test]
    fn everything() {
        let a = go(
            "in.mp4 -o out.mov --compare --start 1:30 --duration=2.5 --codec prores --quality 20 --protect-motion --overwrite --json -q",
        )
        .unwrap();
        assert_eq!(a.inputs, [PathBuf::from("in.mp4")]);
        assert_eq!((a.options.start, a.options.duration, a.options.codec, a.options.quality), (90., Some(2.5), Codec::ProRes, Some(20)));
        assert!(
            a.options.protect_motion
                && a.options.compare
                && a.options.overwrite
                && a.json
                && a.quiet
                && a.options.output == Some("out.mov".into())
        );
    }

    #[test]
    fn only_some_parts() {
        assert_eq!(go("a.mp4 --only 0:05-0:12,90-").unwrap().options.only, [(5., 12.), (90., f64::INFINITY)]);
        assert_eq!(go("a.mp4 --only 5-12 --only=[90-105]").unwrap().options.only, [(5., 12.), (90., 105.)]);
        assert!(go("a.mp4").unwrap().options.only.is_empty());
    }

    #[test]
    fn several_videos() {
        assert_eq!(go("a.mp4 b.mp4").unwrap().inputs.len(), 2);
        assert!(go("a.mp4 b.mp4 -o c.mp4").is_err());
    }

    #[test]
    fn names_that_look_like_options() {
        assert_eq!(go("-- -odd.mp4").unwrap().inputs, [PathBuf::from("-odd.mp4")]);
    }

    #[test]
    fn the_page() {
        let a = go("web a.mp4 --port 5000 --no-open").unwrap();
        assert_eq!((a.inputs, a.web), (vec![PathBuf::from("a.mp4")], Some(Web { port: Some(5000), quiet: true })));
        assert!(go("web").unwrap().inputs.is_empty());
        assert_eq!(go("./web").unwrap().web, None);
        for s in ["web --port x", "web --compare", "web --only 1-2", "web --json", "a.mp4 --port 5000"] {
            assert!(go(s).is_err(), "{s:?}");
        }
    }

    #[test]
    fn mistakes() {
        for s in [
            "",
            "a.mp4 --fast",
            "a.mp4 --start",
            "a.mp4 --start soon",
            "a.mp4 --codec av1",
            "a.mp4 --only",
            "a.mp4 --only 12",
            "a.mp4 --only 12-5",
            "a.mp4 --quality good",
        ] {
            assert!(go(s).is_err(), "{s:?}");
        }
        assert!(go("--help").unwrap().help && go("-V").unwrap().version);
    }
}
