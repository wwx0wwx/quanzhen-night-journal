use sha2::{Digest, Sha256};

const PATTERNS: &[&str] = &[" /\\ ", " || ", " <> ", " ~~ ", " [] "];

pub fn generate_digital_stamp(content: &str, persona_name: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{persona_name}:{content}").as_bytes());
    let digest = hex::encode(hasher.finalize());
    let chars: Vec<char> = digest.chars().collect();
    let mut rows = Vec::with_capacity(4);
    for chunk in chars.chunks(3).take(4) {
        let mut row = String::new();
        for ch in chunk {
            let v = ch.to_digit(16).unwrap_or(0) as usize;
            row.push_str(PATTERNS[v % PATTERNS.len()]);
        }
        rows.push(row);
    }
    rows.join("\n")
}
