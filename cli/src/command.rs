//! The command itself, shared by the program and the Python package.
use crate::{args, clean};
use std::{ffi::OsString, io::IsTerminal, process::ExitCode, time::Instant};

pub(crate) fn quoted(s: &str) -> String {
    let mut o = String::from('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => o.extend(['\\', c]),
            c if (c as u32) < 32 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o + "\""
}

pub fn run(words: impl IntoIterator<Item = OsString>) -> ExitCode {
    ExitCode::from(code(words))
}

/// 0 when all went well, 1 when a video failed, 2 when the command made no sense
pub fn code(words: impl IntoIterator<Item = OsString>) -> u8 {
    let a = match args::read(words) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("deflickerfy: {e}");
            return 2;
        }
    };
    if a.help {
        print!("{}", args::HELP);
        return 0;
    }
    if a.version {
        println!("deflickerfy {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    if let Some(w) = &a.web {
        return match crate::web::serve(&a.inputs, w, a.options.ffmpeg.as_deref()) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("deflickerfy: {e}");
                1
            }
        };
    }
    let live = std::io::stderr().is_terminal() && !a.quiet && !a.json;
    let mut failed = 0;
    for input in &a.inputs {
        let (begin, mut last) = (Instant::now(), None::<Instant>);
        let name = input.file_name().unwrap_or(input.as_os_str()).to_string_lossy().into_owned();
        let done = clean(input, &a.options, |n, total| {
            let last_one = total == Some(n);
            if !(live || a.json) || last.is_some_and(|t| t.elapsed().as_millis() < 200) && !last_one {
                return;
            }
            last = Some(Instant::now());
            if a.json {
                println!("{{\"event\":\"progress\",\"frame\":{n},\"frames\":{}}}", total.map_or("null".into(), |t| t.to_string()));
            } else {
                let how = total.map_or(format!("{n} frames"), |t| format!("{:3}%", 100 * n / t.max(1)));
                eprint!("\r\x1b[K{name}: {how}");
            }
        });
        if live {
            eprint!("\r\x1b[K");
        }
        match done {
            Ok(d) if a.json => println!(
                "{{\"event\":\"done\",\"input\":{},\"output\":{},\"frames\":{},\"changed\":{},\"cuts\":{:?}}}",
                quoted(&input.to_string_lossy()),
                quoted(&d.output.to_string_lossy()),
                d.frames,
                d.changed,
                d.cuts
            ),
            Ok(_) if a.quiet => {}
            Ok(d) if d.changed == 0 => {
                println!("{name}: no flicker found, so the picture was left as it is. Saved to {}", d.output.display())
            }
            Ok(d) => println!(
                "{name}: {} of {} frames corrected in {:.0} s. Saved to {}",
                d.changed,
                d.frames,
                begin.elapsed().as_secs_f64(),
                d.output.display()
            ),
            Err(e) => {
                failed = 1;
                if a.json {
                    println!("{{\"event\":\"error\",\"input\":{},\"message\":{}}}", quoted(&input.to_string_lossy()), quoted(&e));
                } else {
                    eprintln!("deflickerfy: {name}: {e}");
                }
            }
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    #[test]
    fn json_strings() {
        assert_eq!(super::quoted("a \"b\"\\c\n"), "\"a \\\"b\\\"\\\\c\\u000a\"");
    }
}
