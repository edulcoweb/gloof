//! Fuzzy matching and usage-aware ranking.
//!
//! Pure and dependency-free. The caller prepares each searchable label once as a [`Haystack`]
//! (folded characters and word starts), turns the typed text into a [`Query`] once per keystroke,
//! and lets a reusable [`Ranker`] order the candidates. Nothing allocates per candidate while
//! ranking: the scoring scratch and the result buffer are owned by the [`Ranker`] and reused.
//!
//! Matching is a case- and accent-insensitive subsequence match scored by a small dynamic program:
//! a bonus for characters that start a word (so "vsc" finds "Visual Studio Code"), for contiguous
//! runs and for a prefix, and a small penalty per skipped character. Usage then nudges the order:
//! a frequency/recency counter with an exponential decay ([`HALF_LIFE_SECS`]), and a second counter
//! keyed by the abbreviated query ("vsc" launched "code"). Ties fall back to a stable alphabetical
//! order.

use std::cmp::Ordering;

/// Half-life of the usage counters: three weeks.
pub const HALF_LIFE_SECS: u64 = 21 * 24 * 3600;

/// Longest label considered for matching (characters beyond are ignored).
const MAX_HAYSTACK: usize = 96;
/// Longest query considered for matching (characters beyond are ignored).
const MAX_QUERY: usize = 32;

const NEG: i32 = -1_000_000;
const WORD_START: i32 = 18;
const FIRST_CHAR: i32 = 10;
const CONSECUTIVE: i32 = 14;
const GAP: i32 = 1;
const LEADING_CAP: usize = 8;
/// One point lost per this many characters of the label: of two equal matches, the tighter wins.
const LENGTH_STEP: i32 = 8;
const PREFIX: i32 = 20;
const EXACT: i32 = 40;
const INITIALS: i32 = 30;
/// Most a frequency counter adds to a score.
const FREQUENCY_CAP: f32 = 16.0;
/// Most a per-query counter adds to a score.
const QUERY_CAP: f32 = 32.0;

/// Lowercases a character and strips the common Latin accents (`é` -> `e`, `ß` is kept).
pub fn fold(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    if c.is_ascii() {
        return c;
    }
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' | 'ŧ' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    ch: char,
    start: bool,
}

/// A label prepared for matching. Build it once, when the catalog is built.
#[derive(Debug, Clone)]
pub struct Haystack {
    cells: Box<[Cell]>,
}

impl Haystack {
    pub fn new(label: &str) -> Self {
        let mut cells = Vec::with_capacity(label.len().min(MAX_HAYSTACK));
        let mut previous: Option<char> = None;
        for c in label.chars().take(MAX_HAYSTACK) {
            let start = c.is_alphanumeric()
                && match previous {
                    None => true,
                    Some(p) => !p.is_alphanumeric() || (p.is_lowercase() && c.is_uppercase()),
                };
            cells.push(Cell { ch: fold(c), start });
            previous = Some(c);
        }
        Self {
            cells: cells.into_boxed_slice(),
        }
    }

    /// Number of characters kept for matching.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Alphabetical order of two haystacks, ignoring case and accents.
    fn alphabetical(&self, other: &Self) -> Ordering {
        self.cells
            .iter()
            .map(|c| c.ch)
            .cmp(other.cells.iter().map(|c| c.ch))
    }
}

/// A typed text prepared for matching. Whitespace is ignored.
#[derive(Debug, Clone, Default)]
pub struct Query {
    chars: Box<[char]>,
}

impl Query {
    pub fn new(text: &str) -> Self {
        let chars: Vec<char> = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .take(MAX_QUERY)
            .map(fold)
            .collect();
        Self {
            chars: chars.into_boxed_slice(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// The normalized query (folded, no whitespace): the key of the per-query usage counter.
    pub fn key(&self) -> String {
        self.chars.iter().collect()
    }

    /// Match quality of `haystack` for this query, `None` when it does not match. Allocation-free
    /// once `scratch` has grown to the longest haystack.
    pub fn score(&self, haystack: &Haystack, scratch: &mut Scratch) -> Option<i32> {
        let q = &*self.chars;
        let cells = &*haystack.cells;
        let (m, n) = (q.len(), cells.len());
        if m == 0 {
            return Some(0);
        }
        if m > n {
            return None;
        }
        // Cheap filter: most candidates are rejected by a greedy subsequence walk.
        let mut j = 0;
        for cell in cells {
            if cell.ch == q[j] {
                j += 1;
                if j == m {
                    break;
                }
            }
        }
        if j < m {
            return None;
        }

        scratch.prepare(n);
        let Scratch {
            prev_match,
            prev_best,
            cur_match,
            cur_best,
        } = scratch;
        for (j, &qc) in q.iter().enumerate() {
            cur_match.fill(NEG);
            cur_best.fill(NEG);
            for i in j..=(n - (m - j)) {
                let mut here = NEG;
                if cells[i].ch == qc {
                    let mut bonus = if cells[i].start { WORD_START } else { 0 };
                    if i == 0 {
                        bonus += FIRST_CHAR;
                    }
                    let before = if j == 0 {
                        -(i.min(LEADING_CAP) as i32)
                    } else {
                        let adjacent = if i >= 1 && prev_match[i - 1] > NEG / 2 {
                            prev_match[i - 1] + CONSECUTIVE
                        } else {
                            NEG
                        };
                        let gapped = if i >= 2 && prev_best[i - 2] > NEG / 2 {
                            prev_best[i - 2] - GAP
                        } else {
                            NEG
                        };
                        adjacent.max(gapped)
                    };
                    if before > NEG / 2 {
                        here = before + bonus;
                    }
                }
                cur_match[i] = here;
                let carried = if i > 0 && cur_best[i - 1] > NEG / 2 {
                    cur_best[i - 1] - GAP
                } else {
                    NEG
                };
                cur_best[i] = here.max(carried);
            }
            std::mem::swap(prev_match, cur_match);
            std::mem::swap(prev_best, cur_best);
        }
        let base = prev_match[..n].iter().copied().max().unwrap_or(NEG);
        if base <= NEG / 2 {
            return None;
        }
        Some(base + self.whole_match_bonus(cells) - n as i32 / LENGTH_STEP)
    }

    /// Bonuses that look at the match as a whole: exact, prefix, initials.
    fn whole_match_bonus(&self, cells: &[Cell]) -> i32 {
        let q = &*self.chars;
        let is_prefix = cells.len() >= q.len() && cells.iter().zip(q).all(|(c, &qc)| c.ch == qc);
        if is_prefix {
            return if cells.len() == q.len() {
                EXACT + PREFIX
            } else {
                PREFIX
            };
        }
        if q.len() >= 2 {
            let mut j = 0;
            for cell in cells.iter().filter(|c| c.start) {
                if cell.ch == q[j] {
                    j += 1;
                    if j == q.len() {
                        return INITIALS;
                    }
                }
            }
        }
        0
    }
}

/// Reusable scoring buffers. One per ranking thread.
#[derive(Debug, Default)]
pub struct Scratch {
    prev_match: Vec<i32>,
    prev_best: Vec<i32>,
    cur_match: Vec<i32>,
    cur_best: Vec<i32>,
}

impl Scratch {
    fn prepare(&mut self, n: usize) {
        for row in [
            &mut self.prev_match,
            &mut self.prev_best,
            &mut self.cur_match,
            &mut self.cur_best,
        ] {
            row.clear();
            row.resize(n, NEG);
        }
    }
}

/// A usage counter with an exponential decay. `at` is a Unix timestamp in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Counter {
    pub value: f32,
    pub at: u64,
}

impl Counter {
    /// The decayed value at `now`.
    pub fn value_at(&self, now: u64) -> f32 {
        decayed(self.value, self.at, now)
    }

    /// Adds one use at `now`: decays the stored value first, so the counter stays bounded.
    pub fn bump(&mut self, now: u64) {
        self.value = self.value_at(now) + 1.0;
        self.at = now;
    }
}

/// `value` halved every [`HALF_LIFE_SECS`] since `at`. A clock that went back changes nothing.
pub fn decayed(value: f32, at: u64, now: u64) -> f32 {
    if now <= at || value <= 0.0 {
        return value.max(0.0);
    }
    let elapsed = (now - at) as f64 / HALF_LIFE_SECS as f64;
    (value as f64 * (-elapsed).exp2()) as f32
}

/// Decayed usage of one candidate: how often it was launched, and how often it was launched
/// right after this very (abbreviated) query.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Usage {
    pub frequency: f32,
    pub query: f32,
}

impl Usage {
    /// Score added by the history. Saturating, so a habit reorders close matches without ever
    /// outweighing a clearly better text match.
    pub fn bonus(&self) -> f32 {
        let frequency = FREQUENCY_CAP * (1.0 - 1.0 / (1.0 + self.frequency.max(0.0)));
        let query = QUERY_CAP * (1.0 - 1.0 / (1.0 + self.query.max(0.0) * 2.0));
        frequency + query
    }
}

#[derive(Debug, Clone, Copy)]
struct Scored {
    index: usize,
    score: f32,
}

/// Orders candidates for a query. Keeps its buffers between calls.
#[derive(Debug, Default)]
pub struct Ranker {
    scratch: Scratch,
    scored: Vec<Scored>,
}

impl Ranker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fills `out` with the indices of the best `limit` matching `items`, best first.
    ///
    /// `haystack` gives the prepared label of an item and `usage` its decayed usage; `usage` is
    /// only called for items that match. With an empty query every item matches and the history
    /// alone orders them. Ties break alphabetically, then by position, so the order is stable.
    pub fn rank<'a, T>(
        &mut self,
        query: &Query,
        items: &'a [T],
        haystack: impl Fn(&'a T) -> &'a Haystack,
        usage: impl Fn(&'a T) -> Usage,
        limit: usize,
        out: &mut Vec<usize>,
    ) {
        out.clear();
        self.scored.clear();
        if limit == 0 {
            return;
        }
        for (index, item) in items.iter().enumerate() {
            let Some(text) = query.score(haystack(item), &mut self.scratch) else {
                continue;
            };
            self.scored.push(Scored {
                index,
                score: text as f32 + usage(item).bonus(),
            });
        }
        let order = |a: &Scored, b: &Scored| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| haystack(&items[a.index]).alphabetical(haystack(&items[b.index])))
                .then_with(|| a.index.cmp(&b.index))
        };
        if self.scored.len() > limit {
            self.scored.select_nth_unstable_by(limit - 1, order);
            self.scored.truncate(limit);
        }
        self.scored.sort_unstable_by(order);
        out.extend(self.scored.iter().map(|s| s.index));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Entry {
        label: &'static str,
        hay: Haystack,
        usage: Usage,
    }

    fn entry(label: &'static str) -> Entry {
        Entry {
            label,
            hay: Haystack::new(label),
            usage: Usage::default(),
        }
    }

    fn used(label: &'static str, frequency: f32, query: f32) -> Entry {
        Entry {
            usage: Usage { frequency, query },
            ..entry(label)
        }
    }

    fn rank(query: &str, entries: &[Entry], limit: usize) -> Vec<&'static str> {
        let mut out = Vec::new();
        Ranker::new().rank(
            &Query::new(query),
            entries,
            |e| &e.hay,
            |e| e.usage,
            limit,
            &mut out,
        );
        out.into_iter().map(|i| entries[i].label).collect()
    }

    fn catalog() -> Vec<Entry> {
        [
            "Visual Studio Code",
            "Visual Studio",
            "Notepad",
            "Notepad++",
            "Google Chrome",
            "Microsoft Edge",
            "Calculator",
            "Windows Terminal",
            "Task Manager",
            "Paint",
            "File Explorer",
            "Barcode Scanner",
            "Code Blocks",
        ]
        .into_iter()
        .map(entry)
        .collect()
    }

    #[test]
    fn initials_find_the_application() {
        let ranked = rank("vsc", &catalog(), 5);
        assert_eq!(ranked.first(), Some(&"Visual Studio Code"));
        let ranked = rank("gc", &catalog(), 5);
        assert_eq!(ranked.first(), Some(&"Google Chrome"));
        let ranked = rank("tm", &catalog(), 5);
        assert_eq!(ranked.first(), Some(&"Task Manager"));
    }

    #[test]
    fn a_prefix_beats_a_word_start_beats_an_inner_run() {
        let ranked = rank("code", &catalog(), 5);
        assert_eq!(
            ranked[..3],
            ["Code Blocks", "Visual Studio Code", "Barcode Scanner"]
        );
    }

    #[test]
    fn an_exact_label_beats_a_longer_prefix() {
        let ranked = rank("notepad", &catalog(), 5);
        assert_eq!(ranked, vec!["Notepad", "Notepad++"]);
    }

    #[test]
    fn a_contiguous_run_beats_a_scattered_subsequence() {
        let entries = ["Calculator", "Cloud Tools Archive"]
            .into_iter()
            .map(entry)
            .collect::<Vec<_>>();
        assert_eq!(rank("cal", &entries, 5), vec!["Calculator"]);
        let entries = ["Xterm Console", "Console"]
            .into_iter()
            .map(entry)
            .collect::<Vec<_>>();
        assert_eq!(rank("cons", &entries, 5), vec!["Console", "Xterm Console"]);
    }

    #[test]
    fn a_non_matching_candidate_is_dropped() {
        assert!(rank("zzz", &catalog(), 5).is_empty());
        // The query must be a subsequence, in order.
        assert!(rank("tpn", &[entry("Notepad")], 5).is_empty());
    }

    #[test]
    fn matching_ignores_case_and_simple_accents() {
        let entries = vec![entry("Résumé of themes"), entry("Calculator")];
        assert_eq!(rank("RESUME", &entries, 5), vec!["Résumé of themes"]);
        assert_eq!(rank("themes", &entries, 5), vec!["Résumé of themes"]);
        assert_eq!(rank("rés", &entries, 5), vec!["Résumé of themes"]);
    }

    #[test]
    fn camel_case_boundaries_count_as_word_starts() {
        let entries = vec![entry("PowerToys"), entry("Poweroff Tools")];
        assert_eq!(rank("pt", &entries, 5).first(), Some(&"PowerToys"));
    }

    #[test]
    fn of_two_equal_matches_the_shorter_label_wins() {
        let entries = vec![entry("Library \u{203A} Themes"), entry("Theme")];
        assert_eq!(rank("theme", &entries, 5)[0], "Theme");
        let entries = vec![
            entry("Settings: Library \u{203A} Themes"),
            entry("Settings: Theme"),
        ];
        assert_eq!(rank("theme", &entries, 5)[0], "Settings: Theme");
    }

    #[test]
    fn whitespace_in_the_query_is_ignored() {
        let ranked = rank("visual  studio", &catalog(), 5);
        assert_eq!(ranked.first(), Some(&"Visual Studio"));
        assert!(ranked.contains(&"Visual Studio Code"));
    }

    #[test]
    fn frequency_reorders_close_matches() {
        let entries = vec![entry("Notes"), used("Notion", 8.0, 0.0), entry("Nothing")];
        assert_eq!(rank("not", &entries, 5)[0], "Notion");
    }

    #[test]
    fn the_query_counter_reorders_the_launched_entry() {
        let entries = vec![used("Calendar", 1.0, 0.0), used("Calculator", 1.0, 3.0)];
        assert_eq!(rank("cal", &entries, 5)[0], "Calculator");
    }

    #[test]
    fn history_never_outweighs_a_clearly_better_text_match() {
        let entries = vec![used("Barcode Scanner", 500.0, 500.0), entry("Code Blocks")];
        assert_eq!(rank("code", &entries, 5)[0], "Code Blocks");
    }

    #[test]
    fn an_empty_query_is_ordered_by_history_then_alphabet() {
        let entries = vec![
            entry("Zeta"),
            used("Mid", 2.0, 0.0),
            entry("Alpha"),
            used("Top", 9.0, 0.0),
        ];
        assert_eq!(rank("", &entries, 10), vec!["Top", "Mid", "Alpha", "Zeta"]);
    }

    #[test]
    fn ties_are_alphabetical_then_stable() {
        let entries = vec![entry("beta tool"), entry("Alph tool"), entry("beta tool")];
        assert_eq!(
            rank("tool", &entries, 10),
            vec!["Alph tool", "beta tool", "beta tool"]
        );
        let mut out = Vec::new();
        Ranker::new().rank(
            &Query::new("tool"),
            &entries,
            |e| &e.hay,
            |e| e.usage,
            10,
            &mut out,
        );
        assert_eq!(out, vec![1, 0, 2]);
    }

    #[test]
    fn the_limit_keeps_the_best_in_order() {
        let entries: Vec<Entry> = (0..40)
            .map(|i| {
                let label: &'static str = Box::leak(format!("App {i:02}").into_boxed_str());
                used(label, i as f32, 0.0)
            })
            .collect();
        let ranked = rank("app", &entries, 3);
        assert_eq!(ranked, vec!["App 39", "App 38", "App 37"]);
        assert!(rank("app", &entries, 0).is_empty());
    }

    #[test]
    fn counters_halve_every_half_life() {
        let mut c = Counter::default();
        c.bump(1_000);
        assert!((c.value_at(1_000) - 1.0).abs() < 1e-6);
        assert!((c.value_at(1_000 + HALF_LIFE_SECS) - 0.5).abs() < 1e-4);
        assert!((c.value_at(1_000 + 2 * HALF_LIFE_SECS) - 0.25).abs() < 1e-4);
        // A clock that went back does not grow the value.
        assert!((c.value_at(10) - 1.0).abs() < 1e-6);
        c.bump(1_000 + HALF_LIFE_SECS);
        assert!((c.value - 1.5).abs() < 1e-4);
    }

    #[test]
    fn the_usage_bonus_saturates() {
        let none = Usage::default().bonus();
        let some = Usage {
            frequency: 3.0,
            query: 1.0,
        }
        .bonus();
        let lots = Usage {
            frequency: 1e6,
            query: 1e6,
        }
        .bonus();
        assert_eq!(none, 0.0);
        assert!(some > none && lots > some);
        assert!(lots <= FREQUENCY_CAP + QUERY_CAP);
    }

    #[test]
    fn the_query_key_is_folded_and_compact() {
        assert_eq!(Query::new("  VS Cöde ").key(), "vscode");
        assert!(Query::new("   ").is_empty());
    }

    #[test]
    fn long_labels_and_queries_are_bounded() {
        let long = "a".repeat(500);
        let hay = Haystack::new(&long);
        assert_eq!(hay.len(), MAX_HAYSTACK);
        let query = Query::new(&long);
        assert_eq!(query.key().len(), MAX_QUERY);
        assert!(query.score(&hay, &mut Scratch::default()).is_some());
    }

    #[test]
    fn ranking_two_thousand_entries_stays_cheap_and_reuses_its_buffers() {
        let entries: Vec<Entry> = (0..2_000)
            .map(|i| {
                let label: &'static str = Box::leak(
                    format!("Application number {i} of the Visual Studio family").into_boxed_str(),
                );
                entry(label)
            })
            .collect();
        let mut ranker = Ranker::new();
        let mut out = Vec::new();
        let queries: Vec<Query> = ["a", "ap", "app", "vsf", "number 19", "zz"]
            .into_iter()
            .map(Query::new)
            .collect();
        let started = std::time::Instant::now();
        for _ in 0..20 {
            for query in &queries {
                ranker.rank(query, &entries, |e| &e.hay, |e| e.usage, 50, &mut out);
            }
        }
        let elapsed = started.elapsed();
        // 120 full rankings of 2 000 entries: generous bound that still catches a quadratic
        // blow-up (a single ranking is well under a millisecond in release).
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "ranking took {elapsed:?}"
        );
        // The buffers stopped growing: the scratch holds one haystack, not the catalog.
        assert!(ranker.scratch.prev_match.capacity() < 4 * MAX_HAYSTACK);
        assert!(ranker.scored.capacity() >= entries.len() / 2);
    }
}
