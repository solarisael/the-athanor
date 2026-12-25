use sha2::{Digest, Sha256};

pub fn payload_digest(payload: &[u8]) -> String {
    format!("{:x}", Sha256::digest(payload))
}

/// Preserve part boundaries even when names contain separators.
pub fn idempotency_digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

pub fn subject_owns(subject: &str, filter: &str) -> bool {
    match filter.strip_suffix('>') {
        Some(prefix) => {
            prefix.ends_with('.') && subject.starts_with(prefix) && subject.len() > prefix.len()
        }
        None => subject == filter,
    }
}
