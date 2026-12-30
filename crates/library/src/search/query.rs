//! The same Tantivy query and ranking span the disk catalog and live playlists.
//! Quick search only ranks the top suggestions. A full search keeps ordered keys.
use super::{
    LIMIT, MAX_BYTES,
    index::{ALBUM, Fields, PARENT, PLAYLIST, ROW, SONG},
    text,
};
use anyhow::Result;
use std::{cmp::Reverse, sync::Arc};
use tantivy::{
    DocId, Score, Searcher, SegmentReader, Term,
    collector::{Collector, TopDocs},
    query::{
        BooleanQuery, ConstScoreQuery, DisjunctionMaxQuery, EnableScoring, FuzzyTermQuery, Query,
        RegexQuery, TermQuery, Weight,
    },
    schema::IndexRecordOption,
};

type Clause = Box<dyn Query>;
const EXACT: Score = 4.;
const START: Score = 1.05;
const PREFIX: Score = 1.;
const INFIX: Score = 0.85;
const ALTERNATIVE: Score = 0.75;
const TYPO: Score = 0.6;
// Initials sit between metadata and the weakest possible title match
// (one transliterated typo among 32 words).
const INITIALS: Score = 0.01;
const CREDIT: Score = 0.005;

fn scored(query: impl Query + 'static, score: Score) -> Clause {
    Box::new(ConstScoreQuery::new(Box::new(query), score))
}

fn exact(term: Term, weight: Score) -> Clause {
    scored(TermQuery::new(term, IndexRecordOption::Basic), weight)
}

fn prefix(term: Term, weight: Score) -> Clause {
    scored(FuzzyTermQuery::new_prefix(term, 0, false), weight)
}

fn word(f: &Fields, token: &str, weight: Score) -> Clause {
    // Share one automaton across fields. Long words can exceed the regex
    // state limit, but still support exact and prefix lookup.
    let infix = if weight == PREFIX
        && (2..=64).contains(&token.len())
        && token.chars().all(char::is_alphanumeric)
    {
        tantivy_fst::Regex::new(&format!(".*{token}.*"))
            .ok()
            .map(Arc::new)
    } else {
        None
    };
    let mut matches = Vec::new();
    let correct = text::can_correct(token);
    for (field, boost) in [(f.title, 1.), (f.credits, CREDIT), (f.extra, CREDIT * 0.3)] {
        let term = Term::from_field_text(field, token);
        let value = weight * boost;
        matches.push(prefix(term.clone(), value));
        if correct {
            matches.push(scored(FuzzyTermQuery::new(term, 1, true), value * TYPO));
        }
        if let Some(regex) = &infix {
            matches.push(scored(
                RegexQuery::from_regex(regex.clone(), field),
                value * INFIX,
            ));
        }
    }
    Box::new(DisjunctionMaxQuery::new(matches))
}

// A punctuation key can be a Cyrillic letter. Normalize the contribution
// of each spelling even when switching layouts changes the number of words.
fn spelling(f: &Fields, s: &str, total: Score) -> Clause {
    let parts = s.split_whitespace();
    let value = total / parts.clone().count() as Score;
    let words = parts.map(|part| word(f, part, value)).collect();
    Box::new(BooleanQuery::intersection(words))
}

fn words(f: &Fields, input: &str) -> Clause {
    // All parts must match. Choosing the best spelling independently for
    // each part keeps the query linear for mixed input such as "kino live".
    let mut parts = Vec::<Clause>::new();
    for raw in input.split_whitespace() {
        let literal = text::phrase(raw);
        if !literal.chars().any(char::is_alphanumeric) {
            continue;
        }
        // Punctuation can separate words ("kino.live") or be a layout key
        // ("," is Б). Split only the normalized spelling, once.
        let direct = if literal.contains(' ') {
            words(f, &literal)
        } else {
            word(f, &literal, PREFIX)
        };
        let mut variants = vec![direct];
        let count = literal.split_whitespace().count() as Score;
        for alt in text::alternatives(raw, &literal) {
            variants.push(spelling(f, &alt, count * ALTERNATIVE));
        }
        parts.push(Box::new(DisjunctionMaxQuery::new(variants)));
    }
    Box::new(BooleanQuery::intersection(parts))
}

pub(super) fn search(
    f: &Fields,
    readers: [Option<&Searcher>; 2],
    input: &str,
    q: &str,
    all: bool,
) -> Result<Vec<i64>> {
    // Sum term scores first and average once in the collector. Adding 1/N
    // repeatedly could round an all-prefix match down into a lower band.
    let count = q.split_whitespace().count() as Score;
    // Both indexes have the same schema and our constant scores are
    // independent of corpus statistics. Compile once per query, even on refill.
    let Some(reader) = readers.iter().flatten().next() else {
        return Ok(Vec::new());
    };
    let collect = |query: &dyn Query| {
        let weight = query.weight(EnableScoring::enabled_from_searcher(reader))?;
        if all {
            ordered(readers, &*weight, count)
        } else {
            top(readers, &*weight, count, Vec::new())
        }
    };
    let expand = input.len() <= MAX_BYTES && q.chars().nth(1).is_some();
    let full = Term::from_field_text(f.full, q);
    let mut titles = vec![
        exact(full.clone(), EXACT * count),
        prefix(full, START * count),
    ];
    let mut clauses = Vec::new();
    if expand {
        for alt in text::alternatives(input, q) {
            let term = Term::from_field_text(f.full, &alt);
            titles.push(exact(term.clone(), EXACT * ALTERNATIVE * count));
            clauses.push(prefix(term, START * ALTERNATIVE * count));
        }
    }

    // Only whole titles and literal word prefixes can reach the prefix tier.
    // Once those fill the page, no typo or substring can displace a winner.
    let prefixes = q
        .split_whitespace()
        .map(|w| prefix(Term::from_field_text(f.title, w), PREFIX))
        .collect();
    titles.push(Box::new(BooleanQuery::intersection(prefixes)));
    let titles = DisjunctionMaxQuery::new(titles);
    if !all {
        let hits = collect(&titles)?;
        if hits.len() == LIMIT {
            return Ok(hits);
        }
    }

    clauses.push(Box::new(titles));
    clauses.push(if expand {
        words(f, input)
    } else {
        spelling(f, q, count)
    });
    let short = text::can_abbreviate(q);
    if short {
        clauses.push(exact(Term::from_field_text(f.initials, q), INITIALS));
    }
    let hits = collect(&DisjunctionMaxQuery::new(clauses))?;
    if hits.is_empty() && short {
        // Keep non-initial abbreviations such as "sln" for "Sail under night".
        let mut pattern = String::from(".*");
        for c in q.chars() {
            pattern.push(c);
            pattern.push_str(".*");
        }
        return collect(&RegexQuery::from_pattern(&pattern, f.full)?);
    }
    Ok(hits)
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
enum Quality {
    Hidden,
    Metadata,
    Initials,
    // Keep word quality ahead of type even when artist/year matches lower
    // the average (e.g. "studio radi" on Radio Star and Paradise).
    Partial(Score),
    Prefix,
    ExactAlternative,
    Exact,
}

impl Quality {
    fn from_score(score: Score) -> Self {
        if score >= EXACT {
            Self::Exact
        } else if score >= EXACT * ALTERNATIVE {
            Self::ExactAlternative
        } else if score >= PREFIX {
            Self::Prefix
        } else if score > INITIALS {
            Self::Partial(score)
        } else if score == INITIALS {
            Self::Initials
        } else {
            Self::Metadata
        }
    }
}

// TopDocs compares fields in declaration order. Album priority applies
// within a quality band, before the finer score and deterministic tie breaks.
#[derive(Debug, Clone, PartialEq, PartialOrd)]
struct Rank {
    quality: Quality,
    priority: u8,
    score: Score,
    playlist: bool,
    key: Reverse<i64>,
    parent: Option<i64>,
}

impl Rank {
    fn new(key: i64, score: Score) -> Self {
        let tag = key.rem_euclid(4);
        Self {
            quality: Quality::from_score(score),
            priority: match tag {
                ALBUM => 3,
                SONG => 1,
                _ => 2,
            },
            score,
            playlist: tag == PLAYLIST,
            key: Reverse(key),
            parent: None,
        }
    }
}

// Allocate in proportion to matches, not catalog size. An album shouldn't hide
// its tracks on the results page, especially when filtering down to songs.
fn ordered(readers: [Option<&Searcher>; 2], weight: &dyn Weight, count: Score) -> Result<Vec<i64>> {
    let mut ranked = Vec::new();
    for reader in readers.into_iter().flatten() {
        for segment in reader.segment_readers() {
            let keys = segment.fast_fields().i64(ROW)?;
            weight.for_each(segment, &mut |doc, score| {
                if !segment.is_deleted(doc) {
                    ranked.push(Rank::new(keys.first(doc).unwrap(), score / count));
                }
            })?;
        }
    }
    ranked.sort_unstable_by(|a, b| b.partial_cmp(a).unwrap());
    Ok(ranked.into_iter().map(|rank| rank.key.0).collect())
}

fn top(
    readers: [Option<&Searcher>; 2],
    weight: &dyn Weight,
    count: Score,
    skip: Vec<i64>,
) -> Result<Vec<i64>> {
    let refill = skip.is_empty();
    let collector = TopDocs::with_limit(LIMIT).tweak_score(move |segment: &SegmentReader| {
        // Both columns are checked once when opening either index.
        let keys = segment.fast_fields().i64(ROW).unwrap();
        let parents = segment.fast_fields().i64(PARENT).unwrap();
        let skip = skip.clone();
        move |doc: DocId, score: Score| {
            let mut rank = Rank::new(keys.first(doc).unwrap(), score / count);
            if rank.quality == Quality::Metadata {
                rank.parent = parents.first(doc);
                if rank.parent.is_some_and(|p| skip.contains(&p)) {
                    rank.quality = Quality::Hidden;
                }
            }
            rank
        }
    });
    let mut fruits = vec![];
    for reader in readers.into_iter().flatten() {
        for segment in reader.segment_readers() {
            fruits.push(collector.collect_segment(weight, fruits.len() as u32, segment)?);
        }
    }
    let docs = collector.merge_fruits(fruits)?;
    let albums: Vec<_> = docs
        .iter()
        .filter_map(|(rank, _)| {
            let Reverse(key) = rank.key;
            (key.rem_euclid(4) == ALBUM).then_some(key.div_euclid(4))
        })
        .collect();
    let mut keys = vec![];
    for (rank, _) in &docs {
        if rank.quality != Quality::Hidden && !rank.parent.is_some_and(|p| albums.contains(&p)) {
            keys.push(rank.key.0);
        }
    }
    // Metadata-only tracks sort last, so every album that could suppress
    // them is already known. Refill inside TopDocs, without a candidate cap.
    if refill && docs.len() == LIMIT && keys.len() < LIMIT {
        return top(readers, weight, count, albums);
    }
    Ok(keys)
}
