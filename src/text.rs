//! Turns raw transcripts into what you meant to type.

const FILLERS: &[&str] = &["um", "umm", "uh", "uhh", "uhm", "erm", "hmm"];
/// Words nobody doubles on purpose (unlike "that that" or "had had").
const STUTTERS: &[&str] = &["i", "a", "the", "to", "and", "we", "it", "of", "my", "but", "so", "i'm", "it's"];

/// Splits a token into (leading punctuation, word, trailing punctuation).
fn split(w: &str) -> (&str, &str, &str) {
    let Some(start) = w.find(char::is_alphanumeric) else { return ("", "", w) };
    let end = w.rfind(char::is_alphanumeric).unwrap();
    let end = end + w[end..].chars().next().unwrap().len_utf8();
    (&w[..start], &w[start..end], &w[end..])
}

fn ends_sentence(w: &str) -> bool {
    w.trim_end_matches(['"', '\'', ')']).ends_with(['.', '?', '!'])
}

fn capitalize(w: &str) -> String {
    let mut c = w.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

pub fn clean(raw: &str, replace: &[(String, String)]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut cap_next = false;
    for word in raw.split_whitespace() {
        let (_, core, tail) = split(word);
        let lower = core.to_lowercase();
        if FILLERS.contains(&lower.as_str()) {
            match out.last_mut() {
                // "It was, uh." -> "It was."
                Some(prev) if !ends_sentence(prev) => {
                    if ends_sentence(tail) {
                        prev.truncate(prev.trim_end_matches(',').len());
                        prev.push_str(tail);
                    }
                }
                _ => cap_next = true,
            }
            continue;
        }
        if STUTTERS.contains(&lower.as_str())
            && let Some(prev) = out.last_mut()
        {
            let (_, prev_core, prev_tail) = split(prev);
            if prev_core.to_lowercase() == lower && matches!(prev_tail, "" | ",") {
                prev.truncate(prev.len() - prev_tail.len());
                prev.push_str(tail);
                continue;
            }
        }
        out.push(if cap_next { capitalize(word) } else { word.into() });
        cap_next = false;
    }
    for (from, to) in replace {
        apply(&mut out, from, to);
    }
    out.join(" ")
}

fn apply(words: &mut Vec<String>, from: &str, to: &str) {
    let from: Vec<String> = from.split_whitespace().map(|w| split(w).1.to_lowercase()).collect();
    let n = from.len();
    if n == 0 {
        return;
    }
    let mut i = 0;
    while i + n <= words.len() {
        let hit = (0..n).all(|j| {
            let (lead, core, tail) = split(&words[i + j]);
            core.to_lowercase() == from[j] && (j == 0 || lead.is_empty()) && (j == n - 1 || tail.is_empty())
        });
        if hit {
            let new = format!("{}{to}{}", split(&words[i]).0, split(&words[i + n - 1]).2);
            words.splice(i..i + n, [new]);
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> String {
        clean(s, &[])
    }

    #[test]
    fn drops_fillers() {
        assert_eq!(c("Um, so I think, uh, we should go."), "So I think, we should go.");
        assert_eq!(c("It was, uh."), "It was.");
        assert_eq!(c("Done. Uh, next one."), "Done. Next one.");
        assert_eq!(c("Um."), "");
        assert_eq!(c("Uh-huh, the umbrella."), "Uh-huh, the umbrella.");
    }

    #[test]
    fn collapses_stutters_only() {
        assert_eq!(c("I, I want the the thing"), "I want the thing");
        assert_eq!(c("The the end."), "The end.");
        assert_eq!(c("I know that that had had an effect"), "I know that that had had an effect");
        assert_eq!(c("Give it to me. Me too. It is what I am. I know."), "Give it to me. Me too. It is what I am. I know.");
        assert_eq!(c("So am I. I agree."), "So am I. I agree.");
    }

    #[test]
    fn applies_replacements() {
        let r = [("jet boost".into(), "Jetboost".into()), ("dictate".into(), "dict8".into())];
        assert_eq!(clean("Open \"Jet boost\", then dictate.", &r), "Open \"Jetboost\", then dict8.");
        assert_eq!(clean("A jet. Boost it, dictated", &r), "A jet. Boost it, dictated");
    }

    #[test]
    fn survives_odd_input() {
        assert_eq!(c("  "), "");
        assert_eq!(c("— ... é ਪੰਜਾਬੀ!"), "— ... é ਪੰਜਾਬੀ!");
    }
}
