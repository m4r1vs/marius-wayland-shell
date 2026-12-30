//! Which programs were started how often, for the order of the launcher. The file is small and read at each
//! opening, so there is no copy of it that could be wrong. An empty `{}` forgets everything; without the file it
//! begins with the counts of rofi again.
use gtk4::glib;
use protocol::Row;
use std::{collections::{BTreeMap, HashMap}, fs, io::{self, Write}, os::unix::fs::{DirBuilderExt, OpenOptionsExt}, path::{Path, PathBuf}, sync::Mutex, time::SystemTime};

/// A launch counts half as much after this many days
const HALF: f64 = 10.0;
/// Older days are dropped. They would count less than 1/500 by then
const KEEP: i64 = 90;
/// Half of the full weight, which is about what a program gets that was started on three of the last ten days
const MIDDLE: f64 = 2.0;

/// Program, day since 1970, launches on that day
type History = BTreeMap<String, BTreeMap<i64, u32>>;

/// Two launches at once would lose one of them
static WRITING: Mutex<()> = Mutex::new(());

fn file() -> PathBuf { state("launches.json") }
/// A file that only this machine has, and only the user can read
pub fn state(name: &str) -> PathBuf { glib::user_state_dir().join("wayland-shell").join(name) }
fn rofi() -> PathBuf { glib::user_cache_dir().join("rofi3.druncache") }
fn today() -> i64 { SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |t| t.as_secs() as i64 / 86400) }

/// The same for something else that is used, such as an emoji. It has no history from before
pub fn used(file: &Path) -> HashMap<String, f64> { weigh(&load(file, Path::new(""), today()), today()) }
pub fn use_it(file: &Path, id: &str) {
    let _writing = WRITING.lock().expect("writing");
    if let Err(error) = add(file, Path::new(""), id, today()) { eprintln!("{} is not written: {error}", file.display()) }
}

/// How much each program is used, from 0 to 1. Taken once for each opening, so the order cannot change while it is shown
pub fn weights() -> HashMap<String, f64> {
    let today = today();
    weigh(&load(&file(), &rofi(), today), today)
}
fn weigh(history: &History, today: i64) -> HashMap<String, f64> {
    let score = |days| { let score = score(days, today); score / (score + MIDDLE) };
    history.iter().map(|(id, days)| (id.clone(), score(days))).collect()
}

/// The most used first. All others keep their order after them
pub fn order(mut rows: Vec<Row>, weights: &HashMap<String, f64>) -> Vec<Row> {
    for row in &mut rows { row.weight = weights.get(&row.id).copied().unwrap_or_default() }
    rows.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    rows
}

pub fn started(id: &str) {
    let _writing = WRITING.lock().expect("writing");
    if let Err(error) = add(&file(), &rofi(), id, today()) { eprintln!("the launch is not in the history: {error}") }
}

/// The logarithm is for each day, so many launches on one day count less than a few on many days. A day in the
/// future, after the clock was wrong, counts like one that is as long ago
fn score(days: &BTreeMap<i64, u32>, today: i64) -> f64 {
    days.iter().map(|(day, launches)| f64::from(*launches).ln_1p() * 0.5f64.powf(day.abs_diff(today) as f64 / HALF)).sum()
}

fn add(file: &Path, rofi: &Path, id: &str, today: i64) -> io::Result<()> {
    let mut history = load(file, rofi, today);
    let launches = history.entry(id.into()).or_default().entry(today).or_default();
    *launches = launches.saturating_add(1);
    for days in history.values_mut() { days.retain(|day, _| *day >= today - KEEP) }
    history.retain(|_, days| !days.is_empty());
    save(file, &history)
}

/// Empty if the file is damaged. Without a file, it starts with what rofi knows
fn load(file: &Path, rofi: &Path, today: i64) -> History {
    let text = match fs::read(file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let history = import(rofi, today);
            if !history.is_empty() && let Err(error) = save(file, &history) { eprintln!("the history of rofi is not saved: {error}") }
            return history
        }
        Err(error) => { eprintln!("{}: {error}", file.display()); return History::new() }
    };
    serde_json::from_slice(&text).unwrap_or_else(|_| { eprintln!("{} is damaged, the next launch replaces it", file.display()); History::new() })
}

/// Lines of `COUNT ID`. There are no dates, so all of it was yesterday: it is the order at first and fades like
/// everything else. Not today, where the first real launches would disappear in the logarithm of a large number
fn import(rofi: &Path, today: i64) -> History {
    let text = fs::read(rofi).unwrap_or_default();
    String::from_utf8_lossy(&text).lines().filter_map(|line| {
        let (count, id) = line.trim().split_once(' ')?;
        let count = count.parse::<u64>().ok().filter(|count| *count > 0)?;
        id.ends_with(".desktop").then(|| (id.trim().into(), BTreeMap::from([(today - 1, count.try_into().unwrap_or(u32::MAX))])))
    }).collect()
}

fn save(file: &Path, history: &History) -> io::Result<()> {
    if let Some(dir) = file.parent() { fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)? }
    let new = file.with_extension("new");
    let mut to = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
    to.write_all(&serde_json::to_vec(history)?)?;
    // Otherwise it can be empty after a power failure
    to.sync_all()?;
    fs::rename(&new, file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const NOW: i64 = 20_000;
    /// Score of launches, each with how many days ago they were
    fn of(days: impl IntoIterator<Item = (i64, u32)>) -> f64 { score(&days.into_iter().map(|(ago, n)| (NOW - ago, n)).collect(), NOW) }
    /// An own directory with the file and the cache of rofi. Never the real ones
    fn paths(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("wayland-shell-history-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        (dir.join("state/launches.json"), dir.join("rofi"))
    }
    fn clean(rofi: &Path) { fs::remove_dir_all(rofi.parent().expect("dir")).expect("clean") }

    #[test]
    fn last_week_beats_a_million_two_months_ago() {
        let million = [of([(60, 1_000_000)]), of((60..90).map(|ago| (ago, 33_333)))];
        let hundred = [of([(6, 100)]), of((0..7).map(|ago| (ago, 14))), of([(0, 100)])];
        for old in million { for new in hundred { assert!(new > old, "{new} {old}") } }
    }

    #[test]
    fn steady_beats_a_burst() {
        assert!(of((0..7).map(|ago| (ago, 2))) > of([(0, 500)]));
        assert!(of((0..5).map(|ago| (ago, 1))) > of([(3, 14)]));
    }

    #[test]
    fn recent_beats_old_and_more_beats_less() {
        assert!(of([(1, 5)]) > of([(20, 5)]));
        assert!(of([(1, 6)]) > of([(1, 5)]));
        assert!((of([(10, 5)]) * 2.0 - of([(0, 5)])).abs() < 1e-9);
        assert_eq!(of([]), 0.0);
    }

    #[test]
    fn clock_goes_backwards() {
        // The launches of "tomorrow" count, but not more than those of today, and a year ahead is as good as nothing
        assert!(of([(-1, 5)]) < of([(0, 5)]) && of([(-1, 5)]) > 0.0);
        assert!(of([(-365, 1000)]) < of([(0, 1)]) / 1000.0);
        let (file, rofi) = paths("clock");
        for day in [NOW, NOW - 3000, NOW] { add(&file, &rofi, "a.desktop", day).expect("add") }
        assert_eq!(load(&file, &rofi, NOW)["a.desktop"], BTreeMap::from([(NOW, 2)]));
        clean(&rofi);
    }

    #[test]
    fn old_days_are_dropped() {
        let (file, rofi) = paths("prune");
        add(&file, &rofi, "old.desktop", NOW - KEEP - 1).expect("add");
        add(&file, &rofi, "a.desktop", NOW - KEEP).expect("add");
        add(&file, &rofi, "a.desktop", NOW).expect("add");
        assert_eq!(load(&file, &rofi, NOW), History::from([("a.desktop".into(), BTreeMap::from([(NOW - KEEP, 1), (NOW, 1)]))]));
        clean(&rofi);
    }

    #[test]
    fn a_damaged_file_is_an_empty_history() {
        let (file, rofi) = paths("damaged");
        fs::write(&rofi, "7 a.desktop\n").expect("rofi");
        fs::create_dir_all(file.parent().expect("dir")).expect("dir");
        for text in ["", "{", "[]", "null", "\0\u{fffd}", r#"{"a.desktop": 5}"#, r#"{"a.desktop": {"x": 1}}"#, r#"{"a.desktop": {"20000": -1}}"#] {
            fs::write(&file, text).expect("write");
            assert!(load(&file, &rofi, NOW).is_empty(), "{text}");
            add(&file, &rofi, "b.desktop", NOW).expect("add");
            assert_eq!(load(&file, &rofi, NOW), History::from([("b.desktop".into(), BTreeMap::from([(NOW, 1)]))]), "{text}");
        }
        // Numbers at the limit
        fs::write(&file, format!(r#"{{"a.desktop": {{"{}": 1, "{}": 1, "{NOW}": {}}}}}"#, i64::MIN, i64::MAX, u32::MAX)).expect("write");
        assert!(score(&load(&file, &rofi, NOW)["a.desktop"], NOW).is_finite());
        add(&file, &rofi, "a.desktop", NOW).expect("add");
        clean(&rofi);
    }

    #[test]
    fn starts_with_what_rofi_knows() {
        let (file, rofi) = paths("import");
        assert!(load(&file, &rofi, NOW).is_empty() && !file.exists());
        fs::write(&rofi, "900 a.desktop\n40 b.desktop\n0 c.desktop\n-3 d.desktop\nnothing\n\n5 e\n99999999999 f.desktop\n").expect("rofi");
        let first = load(&file, &rofi, NOW);
        assert_eq!(first.keys().collect::<Vec<_>>(), ["a.desktop", "b.desktop", "f.desktop"]);
        assert!(score(&first["a.desktop"], NOW) > score(&first["b.desktop"], NOW));
        assert_eq!(fs::metadata(&file).expect("file").permissions().mode() & 0o777, 0o600);
        // Only once
        fs::write(&rofi, "1 z.desktop\n").expect("rofi");
        assert_eq!(load(&file, &rofi, NOW + 1), first);
        // One launch a day overtakes the 900 of rofi within two weeks, not at once
        for day in 0..14 { add(&file, &rofi, "new.desktop", NOW + day).expect("add") }
        let (then, late) = (load(&file, &rofi, NOW), NOW + 13);
        assert!(score(&then["new.desktop"], late) > score(&then["a.desktop"], late));
        assert!(score(&then["a.desktop"], NOW) > 0.7);
        clean(&rofi);
    }

    #[test]
    fn other_things_that_are_used() {
        let (file, rofi) = paths("emoji");
        assert!(used(&file).is_empty() && !file.exists());
        for id in ["a", "b", "b", "c", "b"] { use_it(&file, id) }
        let weights = used(&file);
        assert!(weights["b"] > weights["a"] && weights["a"] == weights["c"] && weights.len() == 3);
        assert_eq!(fs::metadata(&file).expect("file").permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(file.parent().expect("dir")).expect("dir").permissions().mode() & 0o777, 0o700);
        clean(&rofi);
    }

    #[test]
    fn unused_ones_stay_in_order() {
        let rows = ["a", "b", "c", "d"].map(|id| Row::new(id, id)).to_vec();
        let sorted = order(rows, &HashMap::from([("c".into(), 0.2), ("d".into(), 0.7)]));
        assert_eq!(sorted.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["d", "c", "a", "b"]);
    }
}
