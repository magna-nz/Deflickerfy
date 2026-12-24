//! `deflickerfy web`, asked the way the page asks.  Needs ffmpeg and a graphics chip.
use deflickerfy::{find_ffmpeg, probe};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Site {
    program: Child,
    port: u16,
    folder: PathBuf, // for the files of this test
}

impl Site {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("deflickerfy-{}-web-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut program =
            Command::new(env!("CARGO_BIN_EXE_deflickerfy")).args(["web", "--no-open"]).stdout(Stdio::piped()).spawn().unwrap();
        let mut said = String::new();
        BufReader::new(program.stdout.as_mut().unwrap()).read_line(&mut said).unwrap();
        let port = said.trim().trim_end_matches('/').rsplit(':').next().unwrap().parse().unwrap_or_else(|_| panic!("{said}"));
        Self { program, port, folder }
    }
    /// where the program keeps the videos
    fn kept(&self) -> Vec<PathBuf> {
        let start = format!("deflickerfy-web-{}-", self.port);
        let all = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
        all.filter(|e| e.file_name().to_string_lossy().starts_with(&start)).map(|e| e.path()).collect()
    }
    /// status line and headers, then the body
    fn ask(&self, head: &str, body: &[u8]) -> (String, Vec<u8>) {
        let mut c = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let host = if head.contains("Host:") { String::new() } else { format!("Host: localhost:{}\r\n", self.port) };
        write!(c, "{head}\r\n{host}Content-Length: {}\r\n\r\n", body.len()).unwrap();
        let _ = c.write_all(body); // a refusal may come before all of it is sent
        let mut all = vec![];
        let _ = c.read_to_end(&mut all);
        let end = all.windows(4).position(|w| w == b"\r\n\r\n").expect("no answer");
        (String::from_utf8_lossy(&all[..end]).into_owned(), all[end + 4..].to_vec())
    }
    #[track_caller]
    fn get(&self, path: &str) -> Vec<u8> {
        let (head, body) = self.ask(&format!("GET {path} HTTP/1.1"), &[]);
        assert!(head.starts_with("HTTP/1.1 200"), "{path}: {head}\n{}", String::from_utf8_lossy(&body));
        body
    }
    #[track_caller]
    fn post(&self, path: &str, body: &[u8]) -> String {
        let (head, body) = self.ask(&format!("POST {path} HTTP/1.1\r\nX-Deflickerfy: 1"), body);
        let body = String::from_utf8(body).unwrap();
        assert!(head.starts_with("HTTP/1.1 200"), "{path}: {head}\n{body}");
        body
    }
    /// the bytes of a small video under rolling bands
    fn film(&self) -> Vec<u8> {
        let to = self.folder.join("film.mp4");
        let picture =
            "color=gray:s=320x180:r=25:d=0.96,geq=lum='(90+20*sin(X/9)+20*cos(Y/7))*(1+0.3*sin(2*PI*(0.37*N+2.2*Y/H)))':cb=128:cr=128";
        let done = Command::new(find_ffmpeg(None).unwrap())
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", picture, "-pix_fmt", "yuv420p"])
            .arg(&to)
            .status();
        assert!(done.unwrap().success());
        std::fs::read(to).unwrap()
    }
    /// waits long: a machine without a graphics card needs minutes, more so with two tests at once
    fn until(&self, id: &str, word: &str) -> String {
        let start = Instant::now();
        loop {
            let s = String::from_utf8(self.get(&format!("/api/videos/{id}"))).unwrap();
            if s.contains(&format!("\"state\":\"{word}\"")) {
                return s;
            }
            assert!(!s.contains("\"failed\"") && start.elapsed() < Duration::from_secs(900), "{s}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
        for p in self.kept().into_iter().chain([self.folder.clone()]) {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

fn id(of: &str) -> String {
    of.split("\"id\":\"").nth(1).unwrap().split('"').next().unwrap().into()
}

#[test]
fn a_video_goes_in_and_comes_out_corrected() {
    let site = Site::new("whole");
    let said = site.post("/api/videos?name=my%20film.mp4", &site.film());
    assert!(said.contains("\"name\":\"my film.mp4\"") && said.contains("\"width\":320") && said.contains("\"state\":\"idle\""), "{said}");
    let id = id(&said);
    assert!(site.get(&format!("/api/videos/{id}/poster")).starts_with(&[0xff, 0xd8]), "the poster is a JPEG");
    site.post(&format!("/api/videos/{id}/clean?codec=hevc&quality=20"), &[]);
    let said = site.until(&id, "done");
    assert!(said.contains("\"changed\":24") && said.contains("\"both\":true"), "{said}");

    let (head, result) = site.ask(&format!("GET /api/videos/{id}/result HTTP/1.1"), &[]);
    assert!(head.contains("my%20film-deflickered.mp4"), "{head}");
    let size = |bytes: &[u8], name: &str| {
        let p = site.folder.join(name);
        std::fs::write(&p, bytes).unwrap();
        let v = probe(&find_ffmpeg(None).unwrap(), &p).unwrap();
        (v.w, v.h)
    };
    assert_eq!(size(&result, "result.mp4"), (320, 180));
    assert_eq!(size(&site.get(&format!("/api/videos/{id}/both")), "both.mp4"), (640, 180), "before and after next to each other");

    let (head, part) = site.ask(&format!("GET /api/videos/{id}/result HTTP/1.1\r\nRange: bytes=4-7"), &[]);
    assert!(head.starts_with("HTTP/1.1 206") && part == result[4..8], "{head}");

    site.post(&format!("/api/videos/{id}/remove"), &[]);
    assert!(site.ask(&format!("GET /api/videos/{id} HTTP/1.1"), &[]).0.starts_with("HTTP/1.1 404"));
}

#[test]
fn only_the_chosen_parts() {
    let site = Site::new("parts");
    let id = id(&site.post("/api/videos?name=a.mp4", &site.film()));
    for wrong in ["5", "9-3", "a-b", "[]"] {
        let (h, b) = site.ask(&format!("POST /api/videos/{id}/clean?only={wrong} HTTP/1.1\r\nX-Deflickerfy: 1"), &[]);
        assert!(h.starts_with("HTTP/1.1 400") && String::from_utf8_lossy(&b).contains("is not a part of a video"), "{wrong}: {h}");
    }
    site.post(&format!("/api/videos/{id}/clean?only=0.000-0.200,0.720-"), &[]);
    let said = site.until(&id, "done");
    assert!(said.contains("\"done\":24") && said.contains("\"changed\":11"), "{said}");
    assert!(said.contains("\"only\":[[0.000,0.200],[0.720,null]]"), "the page shows them again after a reload: {said}");
}

#[test]
fn only_the_page_itself_may_ask() {
    let site = Site::new("closed");
    let no = |head: &str| {
        let (h, b) = site.ask(head, b"x");
        assert!(h.starts_with("HTTP/1.1 4"), "{head}: {h}\n{}", String::from_utf8_lossy(&b));
    };
    no("GET / HTTP/1.1\r\nHost: example.com");
    no("GET / HTTP/1.1\r\nOrigin: http://example.com");
    no("POST /api/videos?name=a.mp4 HTTP/1.1"); // a form on another page cannot send our header
    no("POST /api/videos?name=a.mp4 HTTP/1.1\r\nX-Deflickerfy: 1\r\nOrigin: http://example.com");
    no("GET /../Cargo.toml HTTP/1.1");
    no("GET /api/videos/../../result HTTP/1.1");
    let (h, b) = site.ask("POST /api/videos?name=letter.mp4 HTTP/1.1\r\nX-Deflickerfy: 1", b"not a video");
    assert!(h.starts_with("HTTP/1.1 4") && String::from_utf8_lossy(&b).contains("no video could be read from letter.mp4"), "{h}");
}

#[test]
fn the_page_brings_everything_with_it() {
    let site = Site::new("page");
    let page = String::from_utf8(site.get("/")).unwrap();
    for word in ["app.css", "app.js", "mark.svg"] {
        assert!(page.contains(word) && !site.get(&format!("/{word}")).is_empty());
    }
    let all = page + &String::from_utf8(site.get("/app.css")).unwrap() + &String::from_utf8(site.get("/app.js")).unwrap();
    assert!(!all.contains("https://") && !all.contains("http://"), "it has to work without the internet");
}

#[cfg(unix)]
#[test]
fn stopping_it_leaves_nothing_behind() {
    let mut site = Site::new("stop");
    site.post("/api/videos?name=a.mp4", &site.film());
    assert_eq!(site.kept().len(), 1);
    assert!(Command::new("kill").args(["-INT", &site.program.id().to_string()]).status().unwrap().success());
    site.program.wait().unwrap();
    assert!(site.kept().is_empty());
}
