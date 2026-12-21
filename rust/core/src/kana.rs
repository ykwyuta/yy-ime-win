use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::io::{Error, ErrorKind, Result};
use std::sync::LazyLock;

static ROMAN: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let mut table = BTreeMap::new();
    let mut row = |stem: &str, kana: &str| {
        for (vowel, syllable) in "aiueo".chars().zip(kana.split_whitespace()) {
            table.insert(format!("{stem}{vowel}"), syllable.to_owned());
        }
    };
    for (stem, kana) in [
        ("", "あ い う え お"),
        ("k", "か き く け こ"),
        ("c", "か し く せ こ"),
        ("s", "さ し す せ そ"),
        ("t", "た ち つ て と"),
        ("n", "な に ぬ ね の"),
        ("h", "は ひ ふ へ ほ"),
        ("m", "ま み む め も"),
        ("y", "や い ゆ いぇ よ"),
        ("r", "ら り る れ ろ"),
        ("w", "わ うぃ う うぇ を"),
        ("g", "が ぎ ぐ げ ご"),
        ("z", "ざ じ ず ぜ ぞ"),
        ("j", "じゃ じ じゅ じぇ じょ"),
        ("d", "だ ぢ づ で ど"),
        ("b", "ば び ぶ べ ぼ"),
        ("p", "ぱ ぴ ぷ ぺ ぽ"),
        ("f", "ふぁ ふぃ ふ ふぇ ふぉ"),
        ("v", "ゔぁ ゔぃ ゔ ゔぇ ゔぉ"),
        ("q", "くぁ くぃ く くぇ くぉ"),
        ("sh", "しゃ し しゅ しぇ しょ"),
        ("ch", "ちゃ ち ちゅ ちぇ ちょ"),
        ("ts", "つぁ つぃ つ つぇ つぉ"),
        ("th", "てゃ てぃ てゅ てぇ てょ"),
        ("dh", "でゃ でぃ でゅ でぇ でょ"),
        ("fy", "ふゃ ふぃ ふゅ ふぇ ふょ"),
        ("tw", "とぁ とぃ とぅ とぇ とぉ"),
        ("dw", "どぁ どぃ どぅ どぇ どぉ"),
        ("wh", "うぁ うぃ う うぇ うぉ"),
        ("vy", "ゔゃ ゔぃ ゔゅ ゔぇ ゔょ"),
    ] {
        row(stem, kana);
    }
    for (stem, kana) in [
        ("ky", "き"),
        ("gy", "ぎ"),
        ("sy", "し"),
        ("zy", "じ"),
        ("jy", "じ"),
        ("ty", "ち"),
        ("cy", "ち"),
        ("dy", "ぢ"),
        ("ny", "に"),
        ("hy", "ひ"),
        ("by", "び"),
        ("py", "ぴ"),
        ("my", "み"),
        ("ry", "り"),
    ] {
        row(
            stem,
            &format!("{kana}ゃ {kana}ぃ {kana}ゅ {kana}ぇ {kana}ょ"),
        );
    }
    for stem in ["x", "l"] {
        row(stem, "ぁ ぃ ぅ ぇ ぉ");
        row(&format!("{stem}y"), "ゃ ぃ ゅ ぇ ょ");
    }
    for stem in ["x", "l"] {
        for (ending, kana) in [
            ("tu", "っ"),
            ("tsu", "っ"),
            ("wa", "ゎ"),
            ("ka", "ゕ"),
            ("ke", "ゖ"),
        ] {
            table.insert(format!("{stem}{ending}"), kana.to_owned());
        }
    }
    for (key, kana) in [
        ("nn", "ん"),
        ("xn", "ん"),
        ("n'", "ん"),
        ("-", "ー"),
        (",", "、"),
        (".", "。"),
        ("[", "「"),
        ("]", "」"),
        ("/", "・"),
        ("~", "〜"),
        ("!", "！"),
        ("?", "？"),
    ] {
        table.insert(key.to_owned(), kana.to_owned());
    }
    table
});

pub fn romanize(keys: &str, flush: bool) -> String {
    let mut kana = String::new();
    let mut pending = String::new();
    for c in keys.chars() {
        pending.push(c.to_ascii_lowercase());
        while !pending.is_empty() {
            if let Some(value) = ROMAN.get(&pending) {
                kana.push_str(value);
                pending.clear();
                break;
            }
            if ROMAN
                .range(pending.clone()..)
                .next()
                .is_some_and(|(key, _)| key.starts_with(&pending))
            {
                break;
            }
            let first = pending.remove(0);
            if first == 'n' {
                kana.push('ん');
            } else if (first.is_ascii_lowercase() && pending.starts_with(first))
                || (first == 't' && pending.starts_with('c'))
            {
                kana.push('っ');
            } else {
                kana.push(first);
            }
        }
    }
    kana.push_str(if flush && pending == "n" {
        "ん"
    } else {
        &pending
    });
    kana
}

pub fn katakana(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ぁ'..='ゖ' | 'ゝ'..='ゞ' => char::from_u32(c as u32 + 0x60).unwrap_or(c),
            _ => c,
        })
        .collect()
}

fn encode(c: char) -> Option<u8> {
    match c {
        'ー' => Some(0xa0),
        'ぁ'..='ゞ' => Some((c as u32 - 0x3040) as u8),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub text: String,
    pub reading: String,
    pub consumed: usize,
}

#[derive(Clone, Copy)]
struct Token {
    index: usize,
    left: usize,
    right: usize,
    cost: u32,
}

// Offsets and connection table from the shared YYD1 dictionary.
pub struct Dictionary<T> {
    data: T,
    keys: usize,
    token_offsets: usize,
    surface_offsets: usize,
    token_data: usize,
    rows: usize,
    cols: usize,
    matrix: usize,
    key_blob: usize,
    surface_blob: usize,
    columns: usize,
}

const KEY_OFFSETS: usize = 40;

impl<T: AsRef<[u8]>> Dictionary<T> {
    pub fn new(data: T) -> Result<Self> {
        let bytes = data.as_ref();
        let invalid = || Error::new(ErrorKind::InvalidData, "Invalid YYD1 dictionary");
        if bytes.len() < KEY_OFFSETS || &bytes[..4] != b"YYD1" {
            return Err(invalid());
        }
        let field = |pos| u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as u64;
        let (keys, tokens, key_bytes, surface_bytes, ids, rows, columns) = (
            field(4),
            field(8),
            field(12),
            field(16),
            field(20),
            field(24),
            field(28),
        );
        let token_offsets = KEY_OFFSETS as u64 + 4 * (keys + 1);
        let surface_offsets = token_offsets + 4 * (keys + 1);
        let token_data = surface_offsets + 4 * (tokens + 1);
        let row_map = token_data + 6 * tokens;
        let col_map = row_map + 2 * ids;
        let matrix = col_map + 2 * ids;
        let matrix_size = rows
            .checked_mul(columns)
            .and_then(|n| n.checked_mul(2))
            .ok_or_else(invalid)?;
        let key_blob = matrix.checked_add(matrix_size).ok_or_else(invalid)?;
        let surface_blob = key_blob.checked_add(key_bytes).ok_or_else(invalid)?;
        if surface_blob.checked_add(surface_bytes) != Some(bytes.len() as u64) || ids <= 2043 {
            return Err(invalid());
        }
        Ok(Self {
            data,
            keys: keys as usize,
            token_offsets: token_offsets as usize,
            surface_offsets: surface_offsets as usize,
            token_data: token_data as usize,
            rows: row_map as usize,
            cols: col_map as usize,
            matrix: matrix as usize,
            key_blob: key_blob as usize,
            surface_blob: surface_blob as usize,
            columns: columns as usize,
        })
    }

    fn word(&self, offset: usize) -> usize {
        self.data
            .as_ref()
            .get(offset..offset + 2)
            .map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])))
    }

    fn offset(&self, table: usize, index: usize) -> usize {
        let at = table + 4 * index;
        self.data
            .as_ref()
            .get(at..at + 4)
            .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
    }

    fn bytes(&self, table: usize, blob: usize, index: usize) -> &[u8] {
        let start = self.offset(table, index);
        let end = self.offset(table, index + 1);
        self.data
            .as_ref()
            .get(blob.saturating_add(start)..blob.saturating_add(end))
            .unwrap_or(&[])
    }

    fn key(&self, i: usize) -> &[u8] {
        self.bytes(KEY_OFFSETS, self.key_blob, i)
    }

    fn connection(&self, right: usize, left: usize) -> u32 {
        let row = self.word(self.rows + 2 * right);
        let col = self.word(self.cols + 2 * left);
        self.word(self.matrix.saturating_add(
            2usize.saturating_mul(row.saturating_mul(self.columns).saturating_add(col)),
        )) as u32
    }

    fn prefixes(&self, chars: &[char]) -> (Vec<(usize, usize)>, std::ops::Range<usize>) {
        let mut matching = 0..self.keys;
        let mut exact = Vec::new();
        for (depth, &c) in chars.iter().enumerate() {
            let Some(byte) = encode(c) else {
                return (exact, 0..0);
            };
            let lower = |mut lo: usize, mut hi: usize, value: u8| {
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    if self.key(mid).get(depth).is_none_or(|&b| b < value) {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                lo
            };
            let lo = lower(matching.start, matching.end, byte);
            let hi = lower(lo, matching.end, byte + 1);
            matching = lo..hi;
            if matching.is_empty() {
                break;
            }
            if self.key(lo).len() == depth + 1 {
                exact.push((lo, depth + 1));
            }
        }
        (exact, matching)
    }

    fn tokens(&self, key: usize, count: usize) -> impl Iterator<Item = Token> + '_ {
        let first = self.offset(self.token_offsets, key);
        let end = self
            .offset(self.token_offsets, key + 1)
            .min(first.saturating_add(count));
        (first..end).map(|index| {
            let at = self.token_data + 6 * index;
            Token {
                index,
                left: self.word(at),
                right: self.word(at + 2),
                cost: self.word(at + 4) as u32,
            }
        })
    }

    fn reading(&self, key: usize) -> String {
        self.key(key)
            .iter()
            .filter_map(|&v| match v {
                0xa0 => Some('ー'),
                other => char::from_u32(0x3040 + u32::from(other)),
            })
            .collect()
    }

    fn surface(&self, token: usize, fallback: &str) -> String {
        let bytes = self.bytes(self.surface_offsets, self.surface_blob, token);
        if bytes.is_empty() {
            fallback.to_owned()
        } else {
            std::str::from_utf8(bytes).unwrap_or(fallback).to_owned()
        }
    }

    pub fn convert(&self, reading: &str, predict: bool, learned: Option<&str>) -> Vec<Candidate> {
        let chars: Vec<_> = reading.chars().collect();
        if chars.is_empty() {
            return Vec::new();
        }
        let mut result = Vec::new();
        let mut seen = HashSet::new();
        let mut add = |text: String, source: &str, consumed: usize| {
            if !text.is_empty() && seen.insert(text.clone()) {
                result.push(Candidate {
                    text,
                    reading: source.to_owned(),
                    consumed,
                });
            }
        };
        if let Some(text) = learned {
            add(text.to_owned(), reading, chars.len());
        }
        let best = self.best(&chars);
        for text in best.iter().take(2) {
            add(text.clone(), reading, chars.len());
        }
        let (prefixes, matching) = self.prefixes(&chars);
        if predict && chars.len() >= 2 {
            let mut top = BinaryHeap::new();
            for key in matching.take(6000) {
                if let Some(token) = self.tokens(key, 1).next() {
                    top.push((token.cost, key, token.index));
                    if top.len() > 6 {
                        top.pop();
                    }
                }
            }
            for (_, key, id) in top.into_sorted_vec() {
                let source = self.reading(key);
                add(self.surface(id, &source), &source, chars.len());
            }
        }
        for text in best {
            add(text, reading, chars.len());
        }
        if let Some(&(key, _)) = prefixes.last().filter(|(_, len)| *len == chars.len()) {
            for token in self.tokens(key, 60) {
                add(self.surface(token.index, reading), reading, chars.len());
            }
        }
        add(reading.to_owned(), reading, chars.len());
        add(katakana(reading), reading, chars.len());
        for (key, len) in prefixes
            .into_iter()
            .rev()
            .filter(|&(_, len)| len < chars.len())
        {
            let part: String = chars[..len].iter().collect();
            for token in self.tokens(key, if len == 1 { 5 } else { 12 }) {
                add(self.surface(token.index, &part), &part, len);
            }
        }
        result
    }

    fn best(&self, chars: &[char]) -> Vec<String> {
        #[derive(Clone, Copy, Default)]
        struct Node {
            start: usize,
            end: usize,
            left: usize,
            right: usize,
            cost: u32,
            token: Option<usize>,
            best: u32,
        }
        let n = chars.len();
        let mut ending = vec![Vec::<usize>::new(); n + 1];
        let mut nodes = vec![Node::default()];
        ending[0].push(0);
        for start in 0..n {
            if ending[start].is_empty() {
                continue;
            }
            let mut incoming = HashMap::<usize, u32>::new();
            for &id in &ending[start] {
                let node = nodes[id];
                let cost = incoming.entry(node.right).or_insert(node.best);
                *cost = (*cost).min(node.best);
            }
            let mut left_costs = HashMap::new();
            let mut push = |end, left, right, cost, token| {
                let previous = *left_costs.entry(left).or_insert_with(|| {
                    incoming
                        .iter()
                        .map(|(&id, &best)| best + self.connection(id, left))
                        .min()
                        .unwrap()
                });
                let ids: &mut Vec<usize> = &mut ending[end];
                ids.push(nodes.len());
                nodes.push(Node {
                    start,
                    end,
                    left,
                    right,
                    cost,
                    token,
                    best: previous + cost,
                });
            };
            for (key, length) in self.prefixes(&chars[start..]).0 {
                for token in self.tokens(key, 40) {
                    push(
                        start + length,
                        token.left,
                        token.right,
                        token.cost,
                        Some(token.index),
                    );
                }
            }
            let is_kana = encode(chars[start]).is_some();
            let unknown_len = if is_kana {
                1
            } else {
                chars[start..]
                    .iter()
                    .take_while(|&&c| encode(c).is_none())
                    .count()
            };
            let unknown_id = if chars[start].is_ascii_digit() {
                2043
            } else {
                1851
            };
            push(
                start + unknown_len,
                unknown_id,
                unknown_id,
                if is_kana { 12000 } else { 3000 },
                None,
            );
        }

        // A* traverses the lattice backwards using the exact forward costs.
        let eos = nodes.len();
        nodes.push(Node {
            start: n,
            end: n,
            ..Node::default()
        });
        let mut paths = vec![(eos, 0, 0)];
        let mut queue = BinaryHeap::from([Reverse((0, 0))]);
        let mut results = Vec::new();
        for _ in 0..600 {
            let Some(Reverse((_, path))) = queue.pop() else {
                break;
            };
            let (node_id, next, accumulated) = paths[path];
            if node_id == 0 {
                let mut text = String::new();
                let mut at = next;
                while at != 0 {
                    let node = nodes[paths[at].0];
                    let raw: String = chars[node.start..node.end].iter().collect();
                    match node.token {
                        Some(token) => text.push_str(&self.surface(token, &raw)),
                        None => text.push_str(&raw),
                    }
                    at = paths[at].1;
                }
                if !results.contains(&text) {
                    results.push(text);
                }
                if results.len() == 6 {
                    break;
                }
                continue;
            }
            let node = nodes[node_id];
            for &id in &ending[node.start] {
                let prev = nodes[id];
                let cost = accumulated + node.cost + self.connection(prev.right, node.left);
                queue.push(Reverse((prev.best + cost, paths.len())));
                paths.push((id, path, cost));
            }
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use std::io::Read;

    #[test]
    fn shared_dictionary_converts_sentences_and_predicts() {
        assert_eq!(romanize("konnnichiha", true), "こんにちは");
        assert_eq!(romanize("matcha", true), "まっちゃ");
        assert_eq!(romanize("hon", true), "ほん");
        assert_eq!(katakana(&romanize("fairu", true)), "ファイル");
        let mut decoded = Vec::new();
        let bytes = include_bytes!("../../../assets/dictionary.dat");
        GzDecoder::new(bytes.as_slice())
            .read_to_end(&mut decoded)
            .unwrap();
        let dictionary = Dictionary::new(decoded).unwrap();
        for (reading, expected) in [
            ("きょうはいいてんきですね", "今日はいい天気ですね"),
            ("わたしはがくせいです", "私は学生です"),
            ("にほんごをにゅうりょくする", "日本語を入力する"),
            ("あしたのかいぎにしゅっせきします", "明日の会議に出席します"),
            ("とうきょうとっきょきょかきょく", "東京特許許可局"),
            ("だい3かい", "第3回"),
        ] {
            let actual = dictionary.convert(reading, false, None);
            assert!(
                actual.iter().take(3).any(|entry| entry.text == expected),
                "{actual:?}"
            );
        }
        assert!(
            dictionary
                .convert("ありがとうご", true, None)
                .iter()
                .any(|x| x.text.starts_with("ありがとうござ"))
        );
        assert!(
            dictionary
                .convert("きょうはあめ", false, None)
                .iter()
                .any(|x| x.text == "今日" && x.consumed == 3)
        );
    }
}
