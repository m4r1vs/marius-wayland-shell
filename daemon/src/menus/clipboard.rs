//! The history of cliphist
use super::{copy, paste_it, pipe};
use crate::server::Backend;
use protocol::*;
use std::{env, fs, io, os::unix::fs::DirBuilderExt, path::{Path, PathBuf}, process::{Command, Stdio}, thread};

const SHOWN_BYTES: usize = 1200;

fn cliphist(args: &[&str]) -> io::Result<Vec<u8>> {
    let output = Command::new("cliphist").args(args).stderr(Stdio::null()).output()?;
    if output.status.success() { Ok(output.stdout) } else { Err(io::Error::other("cliphist failed")) }
}

/// `4 MiB png 800x900` as a title and what is below it
fn picture(about: &str) -> Option<(String, String)> {
    let (rest, sides) = about.rsplit_once(' ')?;
    let (size, format) = rest.rsplit_once(' ')?;
    let (width, height) = sides.split_once('x')?;
    // 12 000, but 1200
    let digits = |n: &str| if n.len() > 4 { format!("{}\u{202f}{}", &n[..n.len() - 3], &n[n.len() - 3..]) } else { n.to_string() };
    if ![width, height].iter().all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) { return None }
    Some((format!("{} Image", format.to_uppercase()), format!("{} × {} · {size}", digits(width), digits(height))))
}

/// `line` is ID, a tab and a preview without line breaks. The row has the text itself, or the picture as a file
fn entry(line: &str, dir: &Path) -> Option<Row> {
    let (id, preview) = line.split_once('\t')?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return None }
    if let Some(about) = preview.strip_prefix("[[ binary data ").and_then(|t| t.strip_suffix(" ]]")) {
        let path = dir.join(id);
        if !path.exists() {
            let data = cliphist(&["decode", id]).ok()?;
            // Text that looks like this
            if data.starts_with(b"[[ binary") { return Some(Row::new(id, preview)) }
            let new = dir.join(format!("{id}.new"));
            fs::write(&new, data).ok()?;
            fs::rename(new, &path).ok()?;
        }
        let (title, subtitle) = picture(about).unwrap_or(("Image".into(), about.into()));
        return Some(Row { image: Some(path), subtitle: Some(subtitle), keywords: Some(format!("image {about}")), ..Row::new(id, title) });
    }
    let text = cliphist(&["decode", id]).ok()?;
    let text = String::from_utf8_lossy(&text[..text.len().min(SHOWN_BYTES)]);
    let text = text.trim_end_matches('\u{fffd}').trim();
    let color = Some(text).filter(|t| matches!(t.len(), 4 | 7) && t.starts_with('#') && t[1..].bytes().all(|b| b.is_ascii_hexdigit()));
    Some(Row { icon: color.map(|c| Icon { color: Some(c.into()), ..Default::default() }), ..Row::new(id, text) })
}

pub fn clipboard(window: &Backend) {
    window.send(ToShell::View(Box::new(View {
        id: "clipboard".into(), placeholder: Some("Search your Clipboard…".into()), empty: Some("Nothing was copied yet".into()),
        icon: Icon::name("copy"), accent: Accent::Tertiary, lines: 8, sort: Sort::None,
        actions: vec![Action::new("paste", "Paste"), Action { key: Some("ctrl+c".into()), ..Action::new("copy", "Copy") },
            Action { key: Some("alt+x".into()), confirm: Some("Delete?".into()), danger: true, ..Action::new("delete", "Delete") }],
        ..Default::default()
    })));
    let fail = |text: &str| { window.send(ToShell::Error(Failure { text: text.into() })); };
    let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join("wayland-shell/clipboard");
    let _ = fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    let Ok(list) = cliphist(&["list"]) else {
        // It also fails before anything was stored. The window stays open with this until it is closed
        fail("There is no clipboard history yet");
        while window.next().is_some() {}
        return
    };
    let list = String::from_utf8_lossy(&list);
    // Browsers also store the HTML of what was copied
    let lines: Vec<&str> = list.lines().filter(|line| !line.contains("\t<meta http-equiv=")).collect();
    // Those that are visible first, then the rest. Each needs a process, so several at once
    let (first, rest) = lines.split_at(lines.len().min(12));
    for part in [first].into_iter().chain(rest.chunks(48)) {
        let rows = thread::scope(|scope| {
            let jobs: Vec<_> = part.chunks(part.len().div_ceil(6).max(1)).map(|lines| scope.spawn(|| lines.iter().filter_map(|l| entry(l, &dir)).collect::<Vec<_>>())).collect();
            jobs.into_iter().flat_map(|job| job.join().unwrap_or_default()).collect()
        });
        if !window.send(ToShell::Rows(rows)) { return }
    }
    window.send(ToShell::Done(Empty {}));
    let mut paste = false;
    while let Some(event) = window.next() {
        match event {
            FromShell::Pick(pick) if pick.action == "delete" => {
                let Some(line) = lines.iter().find(|line| line.split('\t').next() == Some(&pick.id)) else { continue };
                match pipe(Command::new("cliphist").arg("delete"), format!("{line}\n").as_bytes()) {
                    Ok(()) => { let _ = fs::remove_file(dir.join(&pick.id)); window.send(ToShell::Remove(vec![pick.id])); }
                    Err(_) => fail("It could not be deleted"),
                }
            }
            FromShell::Pick(pick) => match cliphist(&["decode", &pick.id]).and_then(|data| copy(&data)) {
                Ok(()) => { paste = pick.action == "paste" && !dir.join(&pick.id).exists(); window.send(ToShell::Close(Empty {})); }
                Err(_) => fail("It could not be copied"),
            },
            FromShell::Closed(_) if paste => paste_it(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn about_a_picture() {
        let of = |text| super::picture(text).map(|(title, more)| format!("{title}, {more}"));
        assert_eq!(of("4 MiB png 2200x900").as_deref(), Some("PNG Image, 2200 × 900 · 4 MiB"));
        assert_eq!(of("812 B jpeg 12000x24").as_deref(), Some("JPEG Image, 12\u{202f}000 × 24 · 812 B"));
        for odd in ["", "4 MiB", "4 MiB png", "4 MiB png x", "4 MiB png 1xü"] { assert_eq!(of(odd), None) }
    }
}
