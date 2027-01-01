//! Suggestions for diagnostics: the name the author probably meant, and the exact edit that applies it.
//! Editors and coding agents read the edit from `--json`, so it is only offered when its place is certain.

/// A replacement for a word the checker did not recognize.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub place: Place,
    pub old: String,
    pub new: String,
}

/// Where the word is, relative to the position of the diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The diagnostic points at the word itself.
    Here,
    /// The word follows the first matching `.` after the diagnostic.
    Member,
    /// The word is a field name, before `:`.
    FieldName,
}

/// A fix placed in the source. Lines and columns start at 1 and the end is exclusive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub replacement: String,
}

/// Names other languages use for something Ostrin calls differently.
const OTHER_LANGUAGES: &[(&str, &[&str])] = &[
    ("println", &["print"]),
    ("printf", &["print"]),
    ("echo", &["print"]),
    ("puts", &["print"]),
    ("null", &["None"]),
    ("nil", &["None"]),
    ("len", &["length", "count"]),
    ("size", &["length", "count"]),
    ("length", &["count"]),
    ("append", &["push"]),
    ("push_back", &["push"]),
    ("add", &["push"]),
    ("push", &["add"]),
    ("insert", &["add", "set"]),
    ("put", &["set"]),
    ("has", &["contains", "contains_key"]),
    ("includes", &["contains"]),
    ("contains", &["contains_key"]),
    ("has_key", &["contains_key"]),
    ("reduce", &["fold"]),
    ("strip", &["trim"]),
    ("upper", &["to_upper"]),
    ("lower", &["to_lower"]),
    ("toUpperCase", &["to_upper"]),
    ("toLowerCase", &["to_lower"]),
    ("toString", &["to_string"]),
    ("str", &["to_string"]),
    ("startswith", &["starts_with"]),
    ("endswith", &["ends_with"]),
    ("substring", &["slice"]),
    ("unwrapOr", &["unwrap_or"]),
    ("sort", &["sorted"]),
    ("sort_by", &["sorted_by"]),
    ("sort_by_key", &["sorted_by"]),
    ("reverse", &["reversed"]),
    ("extend", &["concat"]),
    ("sublist", &["slice"]),
    ("indexOf", &["index_of"]),
    ("position", &["index_of"]),
    ("head", &["first"]),
    ("maximum", &["max"]),
    ("minimum", &["min"]),
    ("isEmpty", &["is_empty"]),
    ("find", &["index_of"]),
    ("rfind", &["last_index_of"]),
    ("lastIndexOf", &["last_index_of"]),
    ("lstrip", &["trim_start"]),
    ("rstrip", &["trim_end"]),
    ("padStart", &["pad_left"]),
    ("padEnd", &["pad_right"]),
    ("drop", &["skip"]),
    ("distinct", &["unique"]),
    ("dedup", &["unique"]),
    ("groupBy", &["group_by"]),
    ("flatMap", &["flat_map"]),
    ("andThen", &["and_then"]),
    ("orElse", &["or_else"]),
    ("getOrDefault", &["get_or"]),
    ("getOrElse", &["get_or"]),
    ("update", &["merge", "set"]),
    ("is_letter", &["is_ascii_letter"]),
    ("is_alpha", &["is_ascii_letter"]),
    ("is_alphabetic", &["is_ascii_letter"]),
    ("is_numeric", &["is_digit"]),
    ("is_space", &["is_whitespace"]),
    ("ord", &["codepoint"]),
    ("zip", &["zip_with"]),
    ("zipWith", &["zip_with"]),
    ("enumerate", &["map_indexed"]),
    ("mapIndexed", &["map_indexed"]),
    ("toFixed", &["to_fixed"]),
    ("takeWhile", &["take_while"]),
    ("takewhile", &["take_while"]),
    ("dropWhile", &["skip_while"]),
    ("dropwhile", &["skip_while"]),
    ("drop_while", &["skip_while"]),
    ("split_once", &["before"]),
    ("partition", &["filter", "before"]),
    ("entry", &["update"]),
];

/// What to say of a trait that other languages have with another name.
pub fn standard_trait(name: &str) -> String {
    let known = match name {
        "Display" | "Debug" | "Show" | "ToString" | "Stringable" => "Printable",
        "PartialEq" | "Equatable" | "Equals" => "Eq",
        "PartialOrd" | "Comparable" | "Compare" => "Ord",
        "Hashable" => "Hash",
        "Iterable" | "IntoIterator" => "Iterator",
        _ => return String::new(),
    };
    format!(" The standard one is '{known}'.")
}

/// The candidate closest to `word`, when one is clearly closer than the rest.
pub fn closest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut names: Vec<&str> = candidates
        .into_iter()
        .filter(|name| *name != word)
        .collect();
    names.sort_unstable();
    names.dedup();
    if let Some((_, known)) = OTHER_LANGUAGES.iter().find(|(name, _)| *name == word) {
        if let Some(name) = known.iter().find(|name| names.contains(name)) {
            return Some(name.to_string());
        }
    }
    let limit = match word.chars().count() {
        0..=2 => return None,
        3..=5 => 1,
        _ => 2,
    };
    let mut scored: Vec<(usize, &str)> = names
        .into_iter()
        .filter(|name| name.chars().count() > 1)
        .map(|name| (distance(word, name), name))
        .filter(|(distance, _)| *distance <= limit)
        .collect();
    scored.sort_unstable();
    match scored.as_slice() {
        [(_, name)] => Some(name.to_string()),
        [(first, name), (second, _), ..] if first < second => Some(name.to_string()),
        _ => None,
    }
}

/// Edits needed to turn one word into the other: insert, delete, replace, or swap two neighbors. Case is free.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.to_lowercase().chars().collect();
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = best;
        }
    }
    rows[a.len()][b.len()]
}

/// The only item, or None: when a word appears twice, as in `x.len.len()`, an edit could change the valid one.
fn only(mut places: impl Iterator<Item = usize>) -> Option<usize> {
    let first = places.next()?;
    places.next().is_none().then_some(first)
}

impl Fix {
    /// Finds the word in the source. Returns None when it is not exactly where the diagnostic implies.
    pub fn locate(&self, source: &str, line: usize, column: usize) -> Option<Edit> {
        let text: Vec<char> = source.lines().nth(line.checked_sub(1)?)?.chars().collect();
        let old: Vec<char> = self.old.chars().collect();
        let from = column.checked_sub(1)?;
        let is_word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || *c == '_');
        let matches_at = |at: usize| {
            text.get(at..at + old.len()) == Some(old.as_slice())
                && (at == 0 || !is_word(text.get(at - 1)))
                && !is_word(text.get(at + old.len()))
        };
        // Text inside a string is not code: `"a.len".len()` is about the second one.
        let mut quoted = false;
        let mut escaped = false;
        let code: Vec<bool> = text
            .iter()
            .enumerate()
            .map(|(at, c)| {
                if at < from {
                    return false;
                }
                let outside = !quoted;
                if *c == '"' && !escaped {
                    quoted = !quoted;
                }
                escaped = *c == '\\' && !escaped;
                outside
            })
            .collect();
        let at = match self.place {
            Place::Here => Some(from).filter(|at| matches_at(*at)),
            Place::Member => only(
                (from.max(1)..text.len())
                    .filter(|at| code[*at] && text[at - 1] == '.' && matches_at(*at)),
            ),
            Place::FieldName => only((from..text.len()).filter(|at| {
                code[*at]
                    && matches_at(*at)
                    && text[at + old.len()..].iter().find(|c| !c.is_whitespace()) == Some(&':')
            })),
        }?;
        let mut end = at + old.len();
        if self.new.is_empty() {
            while text.get(end).is_some_and(|c| c.is_whitespace()) {
                end += 1;
            }
        }
        Some(Edit {
            line,
            column: at + 1,
            end_line: line,
            end_column: end + 1,
            replacement: self.new.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_names_are_only_offered_when_clear() {
        assert_eq!(
            closest("prnt", ["print", "sqrt"]),
            Some("print".to_string())
        );
        assert_eq!(
            closest("lenght", ["length", "slice"]),
            Some("length".to_string())
        );
        assert_eq!(closest("len", ["count", "keys"]), Some("count".to_string()));
        assert_eq!(closest("totel", ["total", "motel"]), None);
        assert_eq!(closest("ab", ["ac"]), None);
        assert_eq!(closest("weight", ["print"]), None);
    }

    #[test]
    fn fixes_are_placed_on_the_exact_word() {
        let fix = |place, old: &str, new: &str| Fix {
            place,
            old: old.to_string(),
            new: new.to_string(),
        };
        let edit = fix(Place::Member, "len", "length")
            .locate("fn f() {\n    x = lens.len()\n}", 2, 9)
            .unwrap();
        assert_eq!((edit.column, edit.end_column), (14, 17));
        let removed = fix(Place::Here, "let", "")
            .locate("let x = 1", 1, 1)
            .unwrap();
        assert_eq!((removed.column, removed.end_column), (1, 5));
        let field = fix(Place::FieldName, "nam", "name")
            .locate("p = P { x: nam, nam: 2 }", 1, 5)
            .unwrap();
        assert_eq!(field.column, 17);
        assert_eq!(fix(Place::Here, "x", "y").locate("ab", 1, 1), None);
        let after_text = fix(Place::Member, "b", "c")
            .locate("f(\".b\").b", 1, 1)
            .unwrap();
        assert_eq!(after_text.column, 9);
        let member = fix(Place::Member, "len", "length");
        assert_eq!(member.locate("x.len.len()", 1, 1), None);
        let nested = fix(Place::FieldName, "nam", "name");
        assert_eq!(nested.locate("P { q: Q { nam: 1 }, nam: 2 }", 1, 1), None);
    }
}
