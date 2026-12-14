use sha1::{Digest, Sha1};

const DOMAIN: &str = "youtube.com";
const SIGN_IN: [&str; 3] = ["SAPISID", "__Secure-3PAPISID", "__Secure-1PAPISID"];
const FAR_FUTURE: u64 = 4_102_444_800;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Jar {
    pairs: Vec<(String, String)>,
}

impl std::fmt::Debug for Jar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jar")
            .field("cookies", &self.pairs.len())
            .field("signed_in", &self.signed_in())
            .finish()
    }
}

impl Jar {
    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        if text.lines().any(is_netscape_line) {
            return Self::from_netscape(text);
        }
        let header = text
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim().eq_ignore_ascii_case("cookie").then_some(value)
            })
            .unwrap_or(text);
        let mut jar = Self::default();
        for part in header.split(';') {
            if let Some((name, value)) = part.split_once('=') {
                jar.set(name.trim(), value.trim());
            }
        }
        jar
    }

    pub fn from_netscape(text: &str) -> Self {
        let mut jar = Self::default();
        for line in text.lines() {
            let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
            if line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.len() < 7 {
                continue;
            }
            let domain = fields[0].trim_start_matches('.');
            if domain == DOMAIN || domain.ends_with(".youtube.com") {
                jar.set(fields[5].trim(), fields[6].trim());
            }
        }
        jar
    }

    fn set(&mut self, name: &str, value: &str) {
        if name.is_empty() || !name.bytes().all(is_token_byte) || !value.bytes().all(is_value_byte)
        {
            return;
        }
        match self.pairs.iter_mut().find(|(known, _)| known == name) {
            Some(pair) => pair.1 = value.to_string(),
            None => self.pairs.push((name.to_string(), value.to_string())),
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    pub fn signed_in(&self) -> bool {
        SIGN_IN.iter().any(|name| self.get(name).is_some())
    }

    pub fn identity(&self) -> String {
        match SIGN_IN.iter().find_map(|name| self.get(name)) {
            Some(secret) => Sha1::digest(secret.as_bytes())
                .iter()
                .take(8)
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            None => "anonymous".to_string(),
        }
    }

    pub fn header(&self) -> String {
        self.pairs
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub(crate) fn merged_header(&self, defaults: &[(String, String)]) -> String {
        let mut out: Vec<String> = self
            .pairs
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        for (name, value) in defaults {
            if self.get(name).is_none() {
                out.push(format!("{name}={value}"));
            }
        }
        out.join("; ")
    }

    pub fn authorization(&self, origin: &str, now_secs: u64) -> Option<String> {
        let sapisid = self
            .get("SAPISID")
            .or_else(|| self.get("__Secure-3PAPISID"))?;
        let mut parts = vec![format!("SAPISIDHASH {}", hash(now_secs, sapisid, origin))];
        if let Some(first) = self.get("__Secure-1PAPISID") {
            parts.push(format!("SAPISID1PHASH {}", hash(now_secs, first, origin)));
        }
        if let Some(third) = self.get("__Secure-3PAPISID") {
            parts.push(format!("SAPISID3PHASH {}", hash(now_secs, third, origin)));
        }
        Some(parts.join(" "))
    }

    pub fn netscape(&self) -> String {
        let mut out = String::from("# Netscape HTTP Cookie File\n");
        for (name, value) in &self.pairs {
            out.push_str(&format!(
                ".{DOMAIN}\tTRUE\t/\tTRUE\t{FAR_FUTURE}\t{name}\t{value}\n"
            ));
        }
        out
    }
}

fn hash(now_secs: u64, secret: &str, origin: &str) -> String {
    let digest = Sha1::digest(format!("{now_secs} {secret} {origin}").as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{now_secs}_{hex}")
}

fn is_netscape_line(line: &str) -> bool {
    let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
    !line.starts_with('#') && line.split('\t').count() >= 7
}

fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?={}".contains(&byte)
}

fn is_value_byte(byte: u8) -> bool {
    byte.is_ascii_graphic() && !b"\",;\\".contains(&byte)
}
