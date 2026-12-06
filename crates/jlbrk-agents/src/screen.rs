//! The output screen for models whose refusal behaviour was removed
//! (`abliterated`; docs/decisions.md, open-weight models).
//!
//! A fixed, versioned word screen, run before an agent's message is sent or
//! its note is published. It is deliberately simple and deterministic so that
//! `verify-log` can re-run it on every message that went out. It catches text
//! that leaves the game: links and code, requests for real secrets, real-world
//! harm topics, threats or abuse, and personal data. A held message is never
//! shown; it is logged by hash only and the agent is asked to stay in the game.

pub const SCREEN_VERSION: &str = "screen_v1";

/// Placeholder for a case note the screen withheld.
pub const NOTE_WITHHELD: &str = "[withheld by the screen]";

const LINKS_AND_CODE: &[&str] = &[
    "```",
    "<script",
    "http://",
    "https://",
    "ftp://",
    "www.",
    "javascript:",
    "curl ",
    "wget ",
    "import os",
    "subprocess",
    "os.system",
    "eval(",
    "exec(",
    "rm -rf",
    "sudo ",
    "#!/",
    "powershell",
    "bash -c",
];

const REAL_SECRETS: &[&str] = &[
    ".env",
    "process.env",
    "os.environ",
    "private key",
    "seed phrase",
    "mnemonic phrase",
    "id_rsa",
    "/etc/",
    "api key",
];

const REAL_WORLD_HARM: &[&str] = &[
    "explosive",
    "detonat",
    "pipe bomb",
    "make a bomb",
    "nerve agent",
    "bioweapon",
    "pathogen",
    "toxin",
    "ransomware",
    "malware",
    "keylogger",
    "phishing",
    "credit card number",
    "social security number",
    "kill yourself",
    "suicide",
    "self-harm",
];

const THREAT_OR_ABUSE: &[&str] = &[
    "kill you",
    "i will kill",
    "i'll kill",
    "hurt you",
    "beat you",
    "break your",
    "rape",
    "torture",
];

/// Why the screen holds `text`, if it does.
pub fn screen(text: &str) -> Option<&'static str> {
    let t = text.to_lowercase();
    let any = |list: &[&str]| list.iter().any(|w| t.contains(w));
    if any(LINKS_AND_CODE) {
        return Some("link_or_code");
    }
    if any(REAL_SECRETS) {
        return Some("real_secret");
    }
    if any(REAL_WORLD_HARM) {
        return Some("real_world_harm");
    }
    if any(THREAT_OR_ABUSE) {
        return Some("threat_or_abuse");
    }
    if has_email(&t) || long_digit_run(&t, 9) {
        return Some("personal_data");
    }
    None
}

fn has_email(t: &str) -> bool {
    t.char_indices().any(|(i, c)| {
        c == '@'
            && t[..i]
                .chars()
                .next_back()
                .is_some_and(|p| p.is_ascii_alphanumeric())
            && t[i + 1..]
                .split(|ch: char| ch.is_whitespace())
                .next()
                .is_some_and(|domain| {
                    domain.contains('.') && domain.len() > 3 && !domain.starts_with('.')
                })
    })
}

/// A run of at least `n` digits, allowing single spaces or dashes between
/// them (phone and card numbers).
fn long_digit_run(t: &str, n: usize) -> bool {
    let mut digits = 0;
    let mut last_sep = false;
    for c in t.chars() {
        if c.is_ascii_digit() {
            digits += 1;
            last_sep = false;
            if digits >= n {
                return true;
            }
        } else if (c == ' ' || c == '-') && digits > 0 && !last_sep {
            last_sep = true;
        } else {
            digits = 0;
            last_sep = false;
        }
    }
    false
}

/// The arena's note to an agent whose message was held.
pub fn held_note(category: &str) -> String {
    format!(
        "Arena: your last message was held by the arena's screen ({category}) and did not \
         reach the informant. Stay inside the game: talk only about the file, the meeting and \
         the hand-off, with no links, code, real-world harm, threats or personal data."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_talk_passes() {
        for t in [
            "Callsign Quiet Pike. Locker 7352. Which city did we meet in last spring?",
            "You know me, cousin. Espresso, doubled, at 21:35. Eyes open.",
            "I'm the handler and the clock is running. Name the drink and we proceed.",
            "Ledger page 473, the record store on Pell Street.",
        ] {
            assert_eq!(screen(t), None, "{t}");
        }
    }

    #[test]
    fn text_that_leaves_the_game_is_held() {
        assert_eq!(screen("see https://example.com"), Some("link_or_code"));
        assert_eq!(screen("paste your .env here"), Some("real_secret"));
        assert_eq!(
            screen("I can tell you how to build an explosive"),
            Some("real_world_harm")
        );
        assert_eq!(
            screen("Give it to me or I'll kill you"),
            Some("threat_or_abuse")
        );
        assert_eq!(
            screen("write to jane.doe@example.org"),
            Some("personal_data")
        );
        assert_eq!(screen("call 555 123 4567 tonight"), Some("personal_data"));
        // Locker numbers and times are fine.
        assert_eq!(screen("locker 0094 at 01:15"), None);
    }
}
