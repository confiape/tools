//! New names for many files at once. The only work that changes the files of
//! the user, so everything is checked before, and it all goes back if it fails.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use super::{disk, names};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Case {
    #[default]
    Keep,
    Lower,
    Upper,
    /// The First Letter Of Each Word.
    Words,
    /// Only the first letter.
    Sentence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Position {
    #[default]
    After,
    Before,
    /// Only the number, with the prefix and the suffix.
    Instead,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Numbering {
    pub start: u64,
    pub digits: usize,
    pub position: Position,
    pub separator: String,
}

/// Applied in this order. The extension only changes with its own rule.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rules {
    pub find: String,
    pub replace: String,
    pub matches_case: bool,
    pub case: Case,
    pub numbering: Option<Numbering>,
    pub prefix: String,
    pub suffix: String,
    /// Without its point. Empty to keep each one.
    pub extension: String,
}

fn replace(text: &str, find: &str, with: &str, matches_case: bool) -> String {
    if find.is_empty() {
        return text.to_owned();
    }
    if matches_case {
        return text.replace(find, with);
    }
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let mut out = String::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let mut after = rest.chars();
        if find.chars().all(|wanted| after.next().is_some_and(|found| same(found, wanted))) {
            out.push_str(with);
            rest = after.as_str();
        } else {
            out.push(first);
            rest = &rest[first.len_utf8()..];
        }
    }
    out
}

fn change_case(text: &str, case: Case) -> String {
    let capital = |first: bool, letter: char| if first { letter.to_uppercase().collect::<String>() } else { letter.to_lowercase().collect() };
    match case {
        Case::Keep => text.to_owned(),
        Case::Lower => text.to_lowercase(),
        Case::Upper => text.to_uppercase(),
        Case::Words | Case::Sentence => {
            let mut is_first = true;
            text.chars()
                .map(|letter| {
                    let out = capital(is_first, letter);
                    is_first = if letter.is_alphanumeric() || letter == '\'' { false } else { is_first || case == Case::Words };
                    out
                })
                .collect()
        }
    }
}

/// Name of the file number `at` with these rules.
pub fn new_name(rules: &Rules, name: &str, at: usize) -> String {
    let (stem, extension) = names::split(name);
    let mut stem = change_case(&replace(stem, &rules.find, &rules.replace, rules.matches_case), rules.case);
    if let Some(numbering) = &rules.numbering {
        let number = format!("{:0width$}", numbering.start.saturating_add(at as u64), width = numbering.digits);
        stem = match numbering.position {
            Position::After => format!("{stem}{}{number}", numbering.separator),
            Position::Before => format!("{number}{}{stem}", numbering.separator),
            Position::Instead => number,
        };
    }
    let stem = format!("{}{stem}{}", rules.prefix, rules.suffix);
    if stem.is_empty() {
        return stem;
    }
    let extension = match rules.extension.trim().trim_start_matches('.') {
        "" => extension,
        extension => extension,
    };
    let point = if extension.is_empty() { "" } else { "." };
    format!("{stem}{point}{extension}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub from: PathBuf,
    pub to: PathBuf,
    /// Why it cannot be done.
    pub problem: Option<&'static str>,
    /// Something to know that does not stop it.
    pub warning: Option<&'static str>,
}

impl Change {
    pub fn is_needed(&self) -> bool {
        self.from != self.to
    }
}

/// Windows takes "a" and "A" as the same name.
fn key(path: &Path) -> PathBuf {
    if cfg!(windows) { path.to_string_lossy().to_lowercase().into() } else { path.to_owned() }
}

/// Whether two names are of the same file, as in disks that do not tell "a" from "A".
fn is_same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |path: &Path| std::fs::symlink_metadata(path).map(|info| (info.dev(), info.ino())).ok();
        id(a).is_some() && id(a) == id(b)
    }
    #[cfg(not(unix))]
    {
        key(a) == key(b)
    }
}

/// Every change, with its problems. It looks at the disk but does not write.
pub fn plan(files: &[PathBuf], rules: &Rules) -> Vec<Change> {
    let mut changes: Vec<Change> = files
        .iter()
        .enumerate()
        .map(|(at, from)| {
            let (problem, to) = match from.file_name().and_then(|name| name.to_str()) {
                Some(old) => {
                    let name = new_name(rules, old, at);
                    let problem = if name == old { None } else { wrong(&name) };
                    // A name with separators would be in another folder.
                    (problem, if problem.is_some() && name.contains(['/', '\\', '\0']) || name.is_empty() { from.clone() } else { from.with_file_name(name) })
                }
                None => (Some("El nombre actual tiene letras que no se pueden leer"), from.clone()),
            };
            Change { from: from.clone(), to, problem, warning: None }
        })
        .collect();

    let mut targets: HashMap<PathBuf, usize> = HashMap::new();
    for change in &changes {
        *targets.entry(key(&change.to)).or_default() += 1;
    }
    let moving: HashMap<PathBuf, bool> = changes.iter().map(|change| (key(&change.from), change.is_needed())).collect();
    for change in &mut changes {
        if change.problem.is_some() {
            continue;
        }
        let exists = |path: &Path| std::fs::symlink_metadata(path).is_ok();
        change.problem = if !exists(&change.from) {
            Some("El archivo ya no está")
        } else if targets[&key(&change.to)] > 1 {
            Some("Otro de la lista queda con el mismo nombre")
        } else if change.is_needed() && !moving.get(&key(&change.to)).copied().unwrap_or(false) && exists(&change.to) && !is_same_file(&change.from, &change.to) {
            Some("Ya hay un archivo con ese nombre")
        } else {
            None
        };
        if !cfg!(windows) && change.problem.is_none() && change.is_needed() {
            change.warning = change.to.file_name().and_then(|name| names::windows_problem(name.to_str()?));
        }
    }
    changes
}

/// Why the system does not accept a name.
fn wrong(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("El nombre queda vacío");
    }
    if name == "." || name == ".." || name.contains(['/', '\0']) || (cfg!(windows) && name.contains('\\')) {
        return Some("El nombre no puede tener «/»");
    }
    if name.len() > 255 {
        return Some("El nombre es demasiado largo");
    }
    if cfg!(windows) { names::windows_problem(name) } else { None }
}

/// Renames in the order to do them, one after the other.
pub type Moves = Vec<(PathBuf, PathBuf)>;

/// Orders the changes so that no name is taken when it is needed: "a" to "b"
/// waits for "b" to leave, and a circle starts with a temporary name.
pub fn order(changes: &[Change]) -> Moves {
    let changes: Vec<&Change> = changes.iter().filter(|change| change.is_needed()).collect();
    let by_source: HashMap<PathBuf, usize> = changes.iter().enumerate().map(|(at, change)| (key(&change.from), at)).collect();
    let temporary = |path: &Path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name: String = name.chars().take(60).collect();
        let free = (0..).map(|copy: u32| path.with_file_name(format!("{name}.tools-slint-{}-{copy}.tmp", std::process::id()))).find(|path| std::fs::symlink_metadata(path).is_err());
        free.expect("there is always another number")
    };
    let mut done = vec![false; changes.len()];
    let mut moves = Vec::new();
    for start in 0..changes.len() {
        if done[start] {
            continue;
        }
        let mut chain = vec![start];
        let mut first = changes[start].from.clone();
        while let Some(&next) = by_source.get(&key(&changes[chain[chain.len() - 1]].to)).filter(|&&next| !done[next]) {
            // Only the first one can come back, since no two have the same target.
            if next == start {
                let hidden = temporary(&first);
                moves.push((std::mem::replace(&mut first, hidden.clone()), hidden));
                break;
            }
            chain.push(next);
        }
        // Only its capital letters change. Some disks would say that the name is taken.
        let change = changes[start];
        if chain.len() == 1 && first == change.from && change.from.to_string_lossy().to_lowercase() == change.to.to_string_lossy().to_lowercase() {
            let hidden = temporary(&first);
            moves.push((std::mem::replace(&mut first, hidden.clone()), hidden));
        }
        for at in chain.into_iter().rev() {
            let from = if at == start { first.clone() } else { changes[at].from.clone() };
            moves.push((from, changes[at].to.clone()));
            done[at] = true;
        }
    }
    moves
}

/// The way back.
pub fn reversed(moves: &Moves) -> Moves {
    moves.iter().rev().map(|(from, to)| (to.clone(), from.clone())).collect()
}

/// Does the renames. If one fails, undoes the ones before it. The error tells
/// exactly how everything was left.
pub fn apply(moves: &Moves, step: &dyn Fn(usize)) -> Result<(), String> {
    apply_with(moves, step, &disk::rename_new)
}

fn apply_with(moves: &Moves, step: &dyn Fn(usize), rename: &dyn Fn(&Path, &Path) -> io::Result<()>) -> Result<(), String> {
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    for (at, (from, to)) in moves.iter().enumerate() {
        step(at);
        let Err(error) = rename(from, to) else { continue };
        let mut stuck = Vec::new();
        for (from, to) in moves[..at].iter().rev() {
            if let Err(error) = rename(to, from) {
                stuck.push(format!("«{}» quedó como «{}» ({})", name(from), name(to), disk::explain(&error)));
            }
        }
        let reason = format!("No se pudo renombrar «{}» a «{}»: {}.", name(from), name(to), disk::explain(&error));
        return Err(if stuck.is_empty() {
            format!("{reason} Todos los archivos conservan el nombre que tenían.")
        } else {
            format!("{reason} El resto volvió a su nombre, menos estos: {}.", stuck.join("; "))
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::disk::tests::{Scratch, list};
    use super::*;
    use std::cell::Cell;

    fn rules() -> Rules {
        Rules::default()
    }

    #[test]
    fn makes_names() {
        let numbering = |position, separator: &str| Some(Numbering { start: 8, digits: 3, position, separator: separator.into() });
        for (rules, name, expected) in [
            (Rules { find: "img".into(), replace: "Foto".into(), ..rules() }, "IMG_img.IMG", "Foto_Foto.IMG"),
            (Rules { find: "img".into(), matches_case: true, ..rules() }, "IMG_img.jpg", "IMG_.jpg"),
            (Rules { find: "ñ".into(), replace: "n".into(), ..rules() }, "AÑO ñu.txt", "AnO nu.txt"),
            (Rules { prefix: "a-".into(), suffix: "-z".into(), ..rules() }, "x.tar.gz", "a-x.tar-z.gz"),
            (Rules { case: Case::Words, ..rules() }, "MI viaje_a perú's.JPG", "Mi Viaje_A Perú's.JPG"),
            (Rules { case: Case::Sentence, ..rules() }, "1. MI viaje.JPG", "1. mi viaje.JPG"),
            (Rules { case: Case::Upper, ..rules() }, "straße.txt", "STRASSE.txt"),
            (Rules { numbering: numbering(Position::After, " - "), ..rules() }, "a.b", "a - 010.b"),
            (Rules { numbering: numbering(Position::Before, "_"), ..rules() }, "a", "010_a"),
            (Rules { numbering: numbering(Position::Instead, "_"), prefix: "Foto ".into(), ..rules() }, "a.b", "Foto 010.b"),
            (Rules { extension: ".txt".into(), ..rules() }, "a.b", "a.txt"),
            (Rules { extension: "txt".into(), ..rules() }, "a", "a.txt"),
            (rules(), ".hidden", ".hidden"),
        ] {
            assert_eq!(new_name(&rules, name, 2), expected);
        }
    }

    fn files(scratch: &Scratch, names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|name| scratch.file(name, *name)).collect()
    }

    fn change(scratch: &Scratch, from: &str, to: &str) -> Change {
        Change { from: scratch.0.join(from), to: scratch.0.join(to), problem: None, warning: None }
    }

    #[test]
    fn finds_every_conflict_before_starting() {
        let scratch = Scratch::new();
        let list = files(&scratch, &["a1.txt", "a2.txt", "b.txt"]);
        scratch.file("ab.txt", "de otro");
        let problem = |rules: Rules| plan(&list, &rules).into_iter().map(|change| change.problem.unwrap_or("")).collect::<Vec<_>>();
        assert_eq!(problem(rules()), ["", "", ""]);
        let same = "Otro de la lista queda con el mismo nombre";
        let find = |find: &str, replace: &str| Rules { find: find.into(), replace: replace.into(), ..Rules::default() };
        assert_eq!(problem(find("a1", "a2")), [same, same, ""]);
        assert_eq!(problem(find("a1", "ab")), ["Ya hay un archivo con ese nombre", "", ""]);
        // Its name is taken by one that does not move, even if it is in the list.
        assert_eq!(problem(find("a1", "b")), [same, "", same]);
        assert_eq!(problem(find("b", "")), ["", "", "El nombre queda vacío"]);
        assert_eq!(problem(find("b", "../x")), ["", "", "El nombre no puede tener «/»"]);
        assert_eq!(problem(find("b", &"x".repeat(300))), ["", "", "El nombre es demasiado largo"]);
        std::fs::remove_file(&list[1]).unwrap();
        assert_eq!(problem(Rules { prefix: "x".into(), ..rules() }), ["", "El archivo ya no está", ""]);
        let warned = plan(&list, &find("b", "con"));
        if cfg!(windows) { assert!(warned[2].problem.is_some()) } else { assert!(warned[2].problem.is_none() && warned[2].warning.is_some()) }
    }

    #[test]
    fn swaps_chains_and_circles_keep_every_file() {
        let scratch = Scratch::new();
        files(&scratch, &["a", "b", "c", "d", "e", "f", "Case"]);
        let changes: Vec<Change> = [("a", "b"), ("b", "a"), ("c", "d"), ("d", "e"), ("e", "c"), ("f", "g"), ("Case", "CASE")].iter().map(|(from, to)| change(&scratch, from, to)).collect();
        let moves = order(&changes);
        apply(&moves, &|_| ()).unwrap();
        assert_eq!(list(&scratch.0), ["CASE", "a", "b", "c", "d", "e", "g"]);
        for (name, content) in [("a", "b"), ("b", "a"), ("d", "c"), ("e", "d"), ("c", "e"), ("g", "f"), ("CASE", "Case")] {
            assert_eq!(std::fs::read_to_string(scratch.0.join(name)).unwrap(), content, "{name}");
        }
        apply(&reversed(&moves), &|_| ()).unwrap();
        for name in ["a", "b", "c", "d", "e", "f", "Case"] {
            assert_eq!(std::fs::read_to_string(scratch.0.join(name)).unwrap(), name);
        }
        assert_eq!(list(&scratch.0).len(), 7);
    }

    #[test]
    fn a_chain_moves_the_last_one_first() {
        let scratch = Scratch::new();
        let list = files(&scratch, &["1.txt", "2.txt", "3.txt"]);
        let next = Rules { numbering: Some(Numbering { start: 2, digits: 1, position: Position::Instead, separator: String::new() }), ..rules() };
        let changes = plan(&list, &next);
        assert!(changes.iter().all(|change| change.problem.is_none()), "{changes:?}");
        let moves = order(&changes);
        assert_eq!(moves.len(), 3);
        apply(&moves, &|_| ()).unwrap();
        assert_eq!(std::fs::read_to_string(scratch.0.join("4.txt")).unwrap(), "3.txt");
    }

    #[test]
    fn goes_back_if_one_fails() {
        let scratch = Scratch::new();
        files(&scratch, &["a", "b", "c"]);
        let changes = [change(&scratch, "a", "b"), change(&scratch, "b", "a"), change(&scratch, "c", "x")];
        let moves = order(&changes);
        // Someone creates it after the check.
        scratch.file("x", "de otro");
        let error = apply(&moves, &|_| ()).unwrap_err();
        assert!(error.contains("«c» a «x»") && error.contains("conservan el nombre"), "{error}");
        assert_eq!(list(&scratch.0), ["a", "b", "c", "x"]);
        for (name, content) in [("a", "a"), ("b", "b"), ("c", "c"), ("x", "de otro")] {
            assert_eq!(std::fs::read_to_string(scratch.0.join(name)).unwrap(), content);
        }
    }

    #[test]
    fn tells_what_could_not_go_back() {
        let scratch = Scratch::new();
        files(&scratch, &["a", "b", "c"]);
        let moves: Moves = [("a", "x"), ("b", "y"), ("c", "z")].iter().map(|(from, to)| (scratch.0.join(from), scratch.0.join(to))).collect();
        let calls = Cell::new(0);
        let rename = |from: &Path, to: &Path| {
            calls.set(calls.get() + 1);
            // The third one, and the first one on the way back.
            if matches!(calls.get(), 3 | 4) { Err(io::ErrorKind::PermissionDenied.into()) } else { disk::rename_new(from, to) }
        };
        let error = apply_with(&moves, &|_| (), &rename).unwrap_err();
        assert!(error.contains("menos estos: «b» quedó como «y»"), "{error}");
        assert_eq!(list(&scratch.0), ["a", "c", "y"]);
    }
}
