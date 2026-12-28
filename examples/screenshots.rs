//! Render the CLI in a clean virtual terminal. No desktop or screen capture.
#[path = "../tests/sample.rs"]
mod sample;
use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use anyhow::{Context, Result, ensure};
use gif::{Encoder, Frame, Repeat};
use std::{
    fs::{self, File, Permissions},
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::tempdir;
const W: usize = 1152;
const H: usize = 528;
const COLORS: [[u8; 3]; 10] = [
    [18, 22, 32],
    [215, 224, 242],
    [149, 166, 193],
    [120, 231, 184],
    [255, 197, 107],
    [149, 161, 255],
    [102, 216, 224],
    [247, 248, 255],
    [33, 40, 56],
    [57, 66, 89],
];
fn palette() -> Vec<u8> {
    let mut list = vec![];
    for rgb in COLORS {
        for n in 0..16 {
            for (i, c) in rgb.iter().enumerate() {
                list.push(((COLORS[0][i] as u16 * (15 - n) + *c as u16 * n) / 15) as u8)
            }
        }
    }
    list
}
struct Screen<'a> {
    font: &'a FontArc,
    pixels: Vec<u8>,
}
impl Screen<'_> {
    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, c: u8) {
        for row in y..y + h {
            self.pixels[row * W + x..row * W + x + w].fill(c * 16 + 15)
        }
    }
    fn text(&mut self, x: usize, y: usize, s: &str, size: f32, mut color: u8) {
        let font = self.font.as_scaled(PxScale::from(size));
        let mut x = x as f32;
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\x1b' {
                let ansi = it.by_ref().take_while(|v| *v != 'm').collect::<String>();
                color = match ansi.as_str() {
                    "[90" => 2,
                    "[92" => 3,
                    "[93" => 4,
                    "[94" => 5,
                    "[96" => 6,
                    "[97" => 7,
                    _ => 1,
                };
                continue;
            }
            if c == '◆' {
                for i in 0..13 {
                    let n = 6 - i32::abs(6 - i) as usize;
                    self.rect(x as usize + 6 - n, y - 13 + i as usize, 1 + n * 2, 1, color)
                }
            } else if c == '✓' {
                for n in 0..10 {
                    self.rect(
                        x as usize + n + 1,
                        if n < 4 {
                            y - 7 + n
                        } else {
                            y - 3 - (n - 4) * 2
                        },
                        2,
                        3,
                        color,
                    )
                }
            } else {
                let glyph = font
                    .glyph_id(c)
                    .with_scale_and_position(font.scale(), point(x, y as f32));
                if let Some(g) = font.outline_glyph(glyph) {
                    let b = g.px_bounds();
                    g.draw(|cx, cy, alpha| {
                        let px = b.min.x as usize + cx as usize;
                        let py = b.min.y as usize + cy as usize;
                        if alpha > 0.01 && px < W && py < H {
                            self.pixels[py * W + px] = color * 16 + (alpha * 15.).round() as u8
                        }
                    });
                }
            }
            x += font.h_advance(font.glyph_id('M'));
        }
    }
}
fn render(font: &FontArc, body: &str, cursor: bool) -> Vec<u8> {
    let mut s = Screen {
        font,
        pixels: vec![0; W * H],
    };
    s.rect(0, 0, W, 62, 8);
    s.rect(0, 62, W, 1, 9);
    s.text(34, 39, ">_", 26., 6);
    s.text(82, 39, "Terminal", 23., 7);
    s.rect(197, 21, 1, 22, 9);
    s.text(220, 39, "discord-backup", 22., 2);
    s.text(W - 197, 38, "DEMO", 20., 6);
    s.rect(W - 110, 31, 13, 2, 2);
    for n in 0..12 {
        s.rect(W - 60 + n, 26 + n, 2, 2, 2);
        s.rect(W - 60 + n, 37 - n, 2, 2, 2)
    }
    let lines = body.trim_matches('\n').lines().collect::<Vec<_>>();
    for (i, line) in lines.iter().enumerate() {
        let y = 111 + i * 33;
        let text = if cursor && i + 1 == lines.len() {
            format!("{line}\x1b[96m█")
        } else {
            line.to_string()
        };
        s.text(24, y, &text, 27., 1);
    }
    s.pixels
}
fn png(dir: &Path, name: &str, buf: &[u8]) -> Result<()> {
    let mut enc = png::Encoder::new(File::create(dir.join(name))?, W as u32, H as u32);
    enc.set_color(png::ColorType::Indexed);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_palette(palette());
    enc.write_header()?.write_image_data(buf)?;
    Ok(())
}
fn execute(exe: &Path, temp: &Path, cmd: &[&str], input: &[u8], status: i32) -> Result<String> {
    let mut p = Command::new(exe)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", temp)
        .env("XDG_DATA_HOME", temp.join("data"))
        .current_dir(temp)
        .args(["--color", "always", "--passphrase-file", "demo.key"])
        .args(cmd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    p.stdin.take().unwrap().write_all(input)?;
    let out = p.wait_with_output()?;
    ensure!(out.status.code() == Some(status), "Unexpected demo status");
    Ok(String::from_utf8(out.stdout)?)
}
fn main() -> Result<()> {
    let exe = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .context("Supply a built discord-backup executable")?,
    )
    .canonicalize()?;
    let font = FontArc::try_from_vec(fs::read(
        std::env::args_os()
            .nth(2)
            .unwrap_or_else(|| "/usr/share/fonts/TTF/JetBrainsMono-Regular.ttf".into()),
    )?)?;
    let dir = Path::new("docs/screenshots");
    fs::create_dir_all(dir)?;
    let tmp = tempdir()?;
    let root = tmp.path();
    let pw = root.join("demo.key");
    fs::write(&pw, "throwaway demo fixture")?;
    fs::set_permissions(&pw, Permissions::from_mode(0o600))?;
    let menu = execute(&exe, root, &[], b"0\n", 0)?;
    let header = menu.split("\n  \x1b[94m1").next().unwrap();
    let mut frames = vec![
        (render(&font, &menu, true), 110),
        (render(&font, &format!("{menu}1"), true), 35),
    ];
    png(dir, "menu.png", &frames[0].0)?;
    for partial in [false, true] {
        sample::fixture(&root.join("package.zip"), partial);
        let result = execute(
            &exe,
            root,
            &["backup", "--package", "package.zip", "--output", "backups"],
            b"",
            if partial { 2 } else { 0 },
        )?;
        let screen = format!("{header}\n\n{result}");
        let pixels = render(&font, &screen, false);
        png(
            dir,
            if partial {
                "warnings.png"
            } else {
                "backup.png"
            },
            &pixels,
        )?;
        if !partial {
            let picker = execute(
                &exe,
                root,
                &["backup", "--output", "backups"],
                b"1\npackage.zip\n",
                0,
            )?;
            let source = picker
                .split("  \x1b[96mAccount")
                .next()
                .unwrap()
                .replace("Source   ", "Source 1\n  ");
            let prompt = format!("{header}\n\n{source}");
            for (s, delay) in [
                ("", 40),
                ("pack", 15),
                ("package.", 15),
                ("package.zip", 48),
            ] {
                frames.push((render(&font, &format!("{prompt}{s}"), true), delay));
            }
            frames.push((
                render(&font, screen.split("\n\n  \x1b[92m").next().unwrap(), false),
                85,
            ));
            frames.push((pixels, 305));
        }
    }
    let mut enc = Encoder::new(
        File::create(dir.join("demo.gif"))?,
        W as u16,
        H as u16,
        &palette(),
    )?;
    enc.set_repeat(Repeat::Infinite)?;
    for (buf, delay) in frames {
        let mut frame = Frame::from_indexed_pixels(W as u16, H as u16, buf, None);
        frame.delay = delay;
        enc.write_frame(&frame)?;
    }
    Ok(())
}
